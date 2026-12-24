use crate::completion::ShellCatalog;
use portable_pty::CommandBuilder;
use std::{ffi::OsStr, fs, io, path::Path, sync::Arc};
use tempfile::TempDir;

const OSC: &str = "\x1b]777;rakit;";
const MAX_PATH: usize = 4096;
const MAX_FRAME: usize = 3 * MAX_PATH + 64;
const MAX_CATALOG: usize = 128 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellContext {
    pub cwd: Option<String>,
    pub busy: bool,
    pub prompt_revision: u64,
    /// The shell reported that a command started; `busy` is already set on submit.
    pub executing: bool,
    pub exit_status: Option<u8>,
    /// Names known to the shell, for completion.
    pub catalog: Arc<ShellCatalog>,
    /// Counts of Codex approval requests and finished turns.
    pub codex_approvals: u64,
    pub codex_turns: u64,
}

/// Terminal output, split at the shell's command boundaries.
pub(crate) enum Chunk<'a> {
    Output(&'a [u8]),
    Busy,
    Ready,
}

pub(crate) struct Integration {
    _directory: TempDir,
    pub(crate) decoder: Decoder,
}

impl Integration {
    pub(crate) fn install(
        command: &mut CommandBuilder,
        user_dotdir: Option<&OsStr>,
    ) -> io::Result<Self> {
        let directory = tempfile::Builder::new().prefix("rakit-shell-").tempdir()?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        for name in [".zshenv", ".zprofile", ".zshrc", ".zlogin"] {
            let mut script = String::new();
            if name == ".zshenv" {
                script.push_str(
                    "typeset -g _rakit_integration_dir=$ZDOTDIR\n\
                     typeset -g _rakit_user_dotdir=${RAKIT_USER_ZDOTDIR-}\n\
                     typeset -g _rakit_user_dotdir_set=${RAKIT_USER_ZDOTDIR_SET:-0}\n\
                     unset RAKIT_USER_ZDOTDIR RAKIT_USER_ZDOTDIR_SET\n",
                );
            }
            let restore = "if [[ $_rakit_user_dotdir_set == 1 ]]; then ZDOTDIR=$_rakit_user_dotdir; else unset ZDOTDIR; fi\n";
            script.push_str(restore);
            script.push_str(&format!("if [[ -r \"${{ZDOTDIR-$HOME}}/{name}\" ]]; then builtin source \"${{ZDOTDIR-$HOME}}/{name}\"; fi\n"));
            script.push_str("_rakit_user_dotdir_set=${+ZDOTDIR}\n_rakit_user_dotdir=${ZDOTDIR-}\n");
            if name == ".zlogin" {
                script.push_str("builtin source \"$_rakit_integration_dir/integration.zsh\"\n");
                script.push_str(restore);
            } else {
                script.push_str("if [[ ! -o rcs ]]; then\n builtin source \"$_rakit_integration_dir/integration.zsh\"\n");
                script.push_str(restore);
                script.push_str("else ZDOTDIR=$_rakit_integration_dir; fi\n");
            }
            fs::write(directory.path().join(name), script)?;
        }
        let mut script = include_str!("native-shell.zsh").replace("RAKIT_NATIVE_TOKEN", &token);
        let notify_token = uuid::Uuid::new_v4().simple().to_string();
        script.push('\n');
        script.push_str(
            &include_str!("codex/notify-env.sh").replace("RAKIT_NOTIFY_MARKER", &notify_token),
        );
        if let Some(launch) = crate::codex::pane_launch() {
            let relay = directory.path().join("codex-notify.sh");
            fs::write(&relay, launch.relay.as_bytes())?;
            if let Some(relay) = relay.to_str() {
                script.push_str(&launch.wrapper(relay));
            }
        }
        fs::write(directory.path().join("integration.zsh"), script)?;
        command.env("RAKIT_USER_ZDOTDIR", user_dotdir.unwrap_or(OsStr::new("")));
        command.env(
            "RAKIT_USER_ZDOTDIR_SET",
            if user_dotdir.is_some() { "1" } else { "0" },
        );
        command.env("ZDOTDIR", directory.path());
        Ok(Self {
            _directory: directory,
            decoder: Decoder::new(&token).with_codex(&notify_token),
        })
    }
}

pub(crate) struct Decoder {
    prefix: Vec<u8>,
    /// The frame written by the Codex relay; it has its own token.
    codex: Vec<u8>,
    pending: Vec<u8>,
}

impl Decoder {
    fn new(token: &str) -> Self {
        Self {
            prefix: format!("{OSC}{token};").into_bytes(),
            codex: Vec::new(),
            pending: Vec::new(),
        }
    }

    fn with_codex(mut self, token: &str) -> Self {
        self.codex = format!("\x1b]777;rakit-notify;codex;{token};").into_bytes();
        self
    }

    pub(crate) fn feed(
        &mut self,
        bytes: &[u8],
        mut emit: impl FnMut(Chunk<'_>),
        context: &mut ShellContext,
    ) {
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
            let shell = find(&self.prefix);
            if let Some(start) = find(&self.codex).filter(|&at| shell.is_none_or(|s| at < s)) {
                let payload = &pending[start + self.codex.len()..];
                let known: [(&[u8], bool); 2] =
                    [(b"approval\x07", true), (b"turn-complete\x07", false)];
                if let Some((frame, approval)) =
                    known.iter().find(|(frame, _)| payload.starts_with(frame))
                {
                    emit(Chunk::Output(&pending[..start]));
                    if *approval {
                        context.codex_approvals += 1;
                    } else {
                        context.codex_turns += 1;
                    }
                    pending = &payload[frame.len()..];
                    continue;
                }
                if known.iter().any(|(frame, _)| frame.starts_with(payload)) {
                    emit(Chunk::Output(&pending[..start]));
                    let retain = pending.len() - start;
                    self.pending.drain(..self.pending.len() - retain);
                    return;
                }
                // Not a frame after all: pass the prefix through.
                let end = start + self.codex.len();
                emit(Chunk::Output(&pending[..end]));
                pending = &pending[end..];
                continue;
            }
            let Some(start) = shell else {
                break;
            };
            emit(Chunk::Output(&pending[..start]));
            pending = &pending[start..];
            let payload = &pending[self.prefix.len()..];
            let limit = if payload.starts_with(b"catalog;") {
                MAX_CATALOG
            } else {
                MAX_FRAME
            };
            if let Some(end) = payload.iter().position(|&byte| byte == 7) {
                let frame = &payload[..end];
                if end > limit || !decode(frame, context) {
                    emit(Chunk::Output(&pending[..self.prefix.len() + end + 1]));
                } else if frame == b"busy" {
                    emit(Chunk::Busy);
                } else if !frame.starts_with(b"catalog;") {
                    emit(Chunk::Ready);
                }
                pending = &payload[end + 1..];
            } else if payload.len() > limit {
                emit(Chunk::Output(&pending[..self.prefix.len()]));
                pending = payload;
            } else {
                let retain = pending.len();
                self.pending.drain(..self.pending.len() - retain);
                return;
            }
        }
        let tail = [&self.prefix, &self.codex]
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

fn decode(frame: &[u8], context: &mut ShellContext) -> bool {
    if frame == b"busy" {
        context.busy = true;
        context.executing = true;
        return true;
    }
    if let Some(catalog) = frame.strip_prefix(b"catalog;") {
        return decode_catalog(catalog, context);
    }
    let Some((cwd, rest)) = std::str::from_utf8(frame)
        .ok()
        .and_then(|frame| frame.strip_prefix("ready;"))
        .and_then(|frame| frame.split_once('\x1e'))
    else {
        return false;
    };
    let (home, rest) = rest.split_once('\x1e').unwrap_or((rest, ""));
    let (cdpath, exit_status) = match rest.split_once('\x1e') {
        Some((cdpath, status)) => {
            let Ok(status) = status.parse::<u8>() else {
                return false;
            };
            (cdpath, Some(status))
        }
        None => (rest, None),
    };
    let valid_text = |path: &str| path.len() <= MAX_PATH && !path.chars().any(char::is_control);
    let valid_path =
        |path: &str| valid_text(path) && (path.is_empty() || Path::new(path).is_absolute());
    if !valid_path(cwd) || !valid_path(home) || !valid_text(cdpath) {
        return false;
    }
    let catalog = &context.catalog;
    if catalog.cwd != cwd || catalog.home != home || catalog.cdpath != cdpath {
        let catalog = Arc::make_mut(&mut context.catalog);
        catalog.cwd = cwd.to_owned();
        catalog.home = home.to_owned();
        catalog.cdpath = cdpath.to_owned();
    }
    context.cwd = (!cwd.is_empty()).then(|| cwd.to_owned());
    context.busy = false;
    context.executing = false;
    context.exit_status = exit_status;
    context.prompt_revision = context.prompt_revision.saturating_add(1);
    true
}

fn decode_catalog(frame: &[u8], context: &mut ShellContext) -> bool {
    let Ok(text) = std::str::from_utf8(frame) else {
        return false;
    };
    let mut parts = text.split('\x1e');
    let mut list = || -> Vec<String> {
        parts
            .next()
            .unwrap_or_default()
            .split_terminator('\x1f')
            .filter(|item| !item.chars().any(char::is_control))
            .map(str::to_owned)
            .collect()
    };
    let (paths, commands, environment_names, aliases) = (list(), list(), list(), list());
    let catalog = Arc::make_mut(&mut context.catalog);
    catalog.private_functions = commands
        .iter()
        .filter(|name| name.starts_with('_'))
        .cloned()
        .collect();
    catalog.commands = commands
        .into_iter()
        .filter(|name| !name.starts_with('_'))
        .collect();
    catalog.paths = paths;
    catalog.environment_names = environment_names;
    catalog.aliases = aliases
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| (pair[0].clone(), pair[1].clone()))
        .collect();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoder_preserves_unrelated_bytes_across_every_split() {
        let ready = b"\x1b]777;rakit;test;ready;/tmp\x1e/home\x1e\x07";
        let bad = b"\x1b]777;rakit;test;ready;relative\x1e/home\x1e\x07";
        let partial = b"\x1b]777;rakit;test;bus";
        let input = [
            b"before",
            ready.as_slice(),
            bad.as_slice(),
            b"after",
            partial.as_slice(),
        ]
        .concat();
        for split in 0..=input.len() {
            let mut decoder = Decoder::new("test");
            let mut context = ShellContext::default();
            let mut output = Vec::new();
            for part in [&input[..split], &input[split..]] {
                decoder.feed(
                    part,
                    |chunk| {
                        if let Chunk::Output(bytes) = chunk {
                            output.extend_from_slice(bytes)
                        }
                    },
                    &mut context,
                );
            }
            output.extend(decoder.finish());
            assert_eq!(context.cwd.as_deref(), Some("/tmp"));
            assert!(!context.busy);
            assert_eq!(
                output,
                [b"before", bad.as_slice(), b"after", partial.as_slice()].concat()
            );
        }
    }
}

#[cfg(test)]
#[test]
fn codex_frames_are_counted_across_every_split() {
    let input = b"a\x1b]777;rakit-notify;codex;n;approval\x07b\x1b]777;rakit;test;busy\x07c\x1b]777;rakit-notify;codex;n;turn-complete\x07d\x1b]777;rakit-notify;codex;n;nope\x07";
    for split in 0..=input.len() {
        let mut decoder = Decoder::new("test").with_codex("n");
        let mut context = ShellContext::default();
        let mut output = Vec::new();
        for part in [&input[..split], &input[split..]] {
            decoder.feed(
                part,
                |chunk| {
                    if let Chunk::Output(bytes) = chunk {
                        output.extend_from_slice(bytes)
                    }
                },
                &mut context,
            );
        }
        output.extend(decoder.finish());
        assert_eq!(
            (context.codex_approvals, context.codex_turns),
            (1, 1),
            "{split}"
        );
        assert_eq!(
            output, b"abcd\x1b]777;rakit-notify;codex;n;nope\x07",
            "{split}"
        );
    }
}
