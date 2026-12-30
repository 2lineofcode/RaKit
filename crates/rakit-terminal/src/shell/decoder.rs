use super::{
    Chunk, MAX_PATH, ShellContext,
    frames::{decode, decode_remote},
};
use crate::agent::{Event, hooks::Agent};

const OSC: &str = "\x1b]777;rakit;";
const MAX_FRAME: usize = 3 * MAX_PATH + 64;
const MAX_CATALOG: usize = 128 * 1024;

#[derive(Clone, Copy)]
enum Notice {
    /// The older Codex relay.
    Relay(Event),
    Hook(Agent, Event),
}

pub(crate) struct Decoder {
    prefix: Vec<u8>,
    remote: Vec<u8>,
    /// Starts every agent frame; `notices` are the whole frames under this pane's own token.
    notify: Vec<u8>,
    notices: Vec<(Vec<u8>, Notice)>,
    pending: Vec<u8>,
}

impl Decoder {
    pub(super) fn new(token: &str) -> Self {
        Self {
            prefix: format!("{OSC}{token};").into_bytes(),
            remote: Vec::new(),
            notify: Vec::new(),
            notices: Vec::new(),
            pending: Vec::new(),
        }
    }

    pub(super) fn with_agents(mut self, token: &str) -> Self {
        self.notify = b"\x1b]777;rakit-notify;".to_vec();
        let notices = [("approval", Event::Blocked), ("turn-complete", Event::Done)]
            .into_iter()
            .map(|(name, event)| {
                let frame = format!("codex;{token};{name}\x07");
                (frame.into_bytes(), Notice::Relay(event))
            })
            .chain(Agent::ALL.into_iter().flat_map(|agent| {
                Event::ALL.map(|(name, event)| {
                    let frame = format!("agent;{token};{};{name}\x07", agent.name());
                    (frame.into_bytes(), Notice::Hook(agent, event))
                })
            }));
        self.notices.extend(notices);
        self
    }

    pub(super) fn with_remote(mut self, token: &str) -> Self {
        self.remote = format!("{OSC}{token};").into_bytes();
        self
    }

    pub(crate) fn feed(
        &mut self,
        bytes: &[u8],
        mut emit: impl FnMut(Chunk<'_>),
        context: &mut ShellContext,
    ) {
        // Every integration frame starts with ESC ], possibly split across reads.
        if self.pending.is_empty() && !bytes.contains(&b']') && !bytes.ends_with(b"\x1b") {
            emit(Chunk::Output(bytes));
            return;
        }
        self.pending.extend_from_slice(bytes);
        let mut pending = self.pending.as_slice();
        loop {
            let find = |prefix: &[u8]| {
                (!prefix.is_empty())
                    .then(|| {
                        pending
                            .windows(prefix.len())
                            .position(|part| part == prefix)
                    })
                    .flatten()
            };
            let shell = [(false, &self.prefix), (true, &self.remote)]
                .into_iter()
                .filter_map(|(remote, prefix)| find(prefix).map(|start| (start, remote, prefix)))
                .min_by_key(|&(start, _, _)| start);
            if let Some(start) =
                find(&self.notify).filter(|&at| shell.is_none_or(|(s, _, _)| at < s))
            {
                let payload = &pending[start + self.notify.len()..];
                if let Some((frame, notice)) = self
                    .notices
                    .iter()
                    .find(|(frame, _)| payload.starts_with(frame))
                {
                    emit(Chunk::Output(&pending[..start]));
                    match *notice {
                        Notice::Relay(event) => context.agent.relay(event),
                        Notice::Hook(agent, event) => {
                            context.agent.name = Some(agent.name());
                            context.agent.apply(event)
                        }
                    }
                    pending = &payload[frame.len()..];
                    continue;
                }
                if self
                    .notices
                    .iter()
                    .any(|(frame, _)| frame.starts_with(payload))
                {
                    emit(Chunk::Output(&pending[..start]));
                    let retain = pending.len() - start;
                    self.pending.drain(..self.pending.len() - retain);
                    return;
                }
                // Not a frame after all: pass the prefix through.
                let end = start + self.notify.len();
                emit(Chunk::Output(&pending[..end]));
                pending = &pending[end..];
                continue;
            }
            let Some((start, remote, prefix)) = shell else {
                break;
            };
            emit(Chunk::Output(&pending[..start]));
            pending = &pending[start..];
            let payload = &pending[prefix.len()..];
            let limit = if payload.starts_with(b"catalog;") {
                MAX_CATALOG
            } else {
                MAX_FRAME
            };
            if let Some(end) = payload.iter().position(|&byte| byte == 7) {
                let frame = &payload[..end];
                let accepted = end <= limit
                    && if remote {
                        decode_remote(frame, context)
                    } else {
                        decode(frame, context)
                    };
                if !accepted {
                    emit(Chunk::Output(&pending[..prefix.len() + end + 1]));
                } else if frame == b"busy" {
                    emit(Chunk::Busy);
                } else if !remote && matches!(frame, b"ssh-check" | b"ssh-opening") {
                    emit(Chunk::SshStart);
                } else if !remote && frame == b"ssh-enter" {
                    emit(Chunk::SshEnter(context.remote_session));
                } else if frame.starts_with(b"ready;") {
                    emit(Chunk::Ready);
                }
                pending = &payload[end + 1..];
            } else if payload.len() > limit {
                emit(Chunk::Output(&pending[..prefix.len()]));
                pending = payload;
            } else {
                let retain = pending.len();
                self.pending.drain(..self.pending.len() - retain);
                return;
            }
        }
        let tail = [&self.prefix, &self.remote, &self.notify]
            .iter()
            .filter_map(|prefix| {
                (1..prefix.len().min(pending.len() + 1))
                    .rev()
                    .find(|&len| pending.ends_with(&prefix[..len]))
            })
            .max()
            .unwrap_or(0);
        emit(Chunk::Output(&pending[..pending.len() - tail]));
        self.pending.drain(..self.pending.len() - tail);
    }

    pub(crate) fn finish(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pending)
    }
}
