//! Process and source identities come from the OS, never the socket payload.
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;

pub(super) struct Process {
    pub pid: i32,
    pub started: u64,
    parent: i32,
    name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Source {
    pid: i32,
    started: u64,
}

impl Process {
    pub(super) fn agent(peer: i32, claimed: i32, expected: &str) -> Option<Self> {
        let mut pid = peer;
        let mut reached = false;
        // nc -> hook shell -> optional wrappers -> agent. Amp connects directly.
        for _ in 0..16 {
            let process = Self::read(pid)?;
            reached |= pid == claimed;
            if reached && let Some(name) = process.agent_name() {
                return (name == expected).then_some(process);
            }
            pid = process.parent;
        }
        None
    }

    fn agent_name(&self) -> Option<&'static str> {
        if !matches!(
            self.name.as_str(),
            "node" | "nodejs" | "bun" | "deno" | "python" | "python3"
        ) {
            return rakit_core::agent::named(&self.name, None);
        }
        rakit_core::agent::script_named(&platform::script(self.pid)?, None)
    }

    pub(super) fn cwd(&self) -> Option<String> {
        let path = platform::cwd(self.pid)?;
        (path.starts_with('/') && path.len() <= 8192 && !path.chars().any(char::is_control))
            .then_some(path)
    }

    pub(super) fn source(&self) -> Option<(String, Option<Source>)> {
        let mut pid = self.parent;
        let mut result = None;
        for _ in 0..24 {
            let Some(p) = Self::read(pid) else { break };
            if let Some(name) = p.app_name() {
                // Electron can have several helper processes with the same name.
                if result.as_ref().is_some_and(|(label, _)| *label != name) {
                    break;
                }
                result = Some((
                    name,
                    platform::can_activate().then_some(Source {
                        pid,
                        started: p.started,
                    }),
                ));
            }
            pid = p.parent;
        }
        result
    }
}

fn script_path(argv: &[u8]) -> Option<String> {
    let arg = argv
        .split(|b| *b == 0)
        .skip(1)
        .find(|arg| !arg.starts_with(b"-"))?;
    std::str::from_utf8(arg)
        .ok()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
