use super::{Process, Source};
use std::{fs, io::Read, os::unix::fs::MetadataExt};

impl Process {
    pub(in crate::agent::external) fn read(pid: i32) -> Option<Self> {
        if pid <= 1
            || fs::metadata(format!("/proc/{pid}")).ok()?.uid() != unsafe { libc::geteuid() }
        {
            return None;
        }
        let p = rakit_core::linux::process(pid)?;
        Some(Self {
            pid,
            parent: p.parent,
            name: p.name,
            started: p.start,
        })
    }

    pub(super) fn app_name(&self) -> Option<String> {
        Some(
            match self.name.as_str() {
                "gnome-terminal-" | "gnome-terminal" => "GNOME Terminal",
                "kgx" => "GNOME Console",
                "ptyxis" | "ptyxis-agent" => "Ptyxis",
                "konsole" => "Konsole",
                "kitty" => "kitty",
                "alacritty" => "Alacritty",
                "ghostty" => "Ghostty",
                "wezterm-gui" => "WezTerm",
                "xfce4-terminal" => "Xfce Terminal",
                "xterm" => "xterm",
                "code" | "code-insiders" => "Visual Studio Code",
                "cursor" => "Cursor",
                "zed" | "zed-editor" => "Zed",
                _ => return None,
            }
            .into(),
        )
    }
}

pub(super) fn cwd(pid: i32) -> Option<String> {
    fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()?
        .into_os_string()
        .into_string()
        .ok()
}

pub(super) fn script(pid: i32) -> Option<String> {
    let mut bytes = [0; 4096];
    let n = fs::File::open(format!("/proc/{pid}/cmdline"))
        .ok()?
        .read(&mut bytes)
        .ok()?;
    super::script_path(&bytes[..n])
}

pub(super) fn can_activate() -> bool {
    std::env::var_os("DISPLAY").is_some() && std::env::var_os("WAYLAND_DISPLAY").is_none()
}

impl Source {
    pub(in crate::agent::external) fn activate(self) -> bool {
        self.activate_x11().is_ok()
    }

    fn activate_x11(self) -> Result<(), Box<dyn std::error::Error>> {
        use x11rb::{connection::Connection, protocol::xproto::*};
        let (c, screen) = x11rb::connect(None)?;
        let root = c.setup().roots[screen].root;
        let list = c.intern_atom(true, b"_NET_CLIENT_LIST")?.reply()?.atom;
        let pid = c.intern_atom(true, b"_NET_WM_PID")?.reply()?.atom;
        let active = c.intern_atom(true, b"_NET_ACTIVE_WINDOW")?.reply()?.atom;
        let windows = c
            .get_property(false, root, list, AtomEnum::WINDOW, 0, 1024)?
            .reply()?;
        for window in windows.value32().into_iter().flatten() {
            let Ok(property) = c
                .get_property(false, window, pid, AtomEnum::CARDINAL, 0, 1)?
                .reply()
            else {
                continue;
            };
            if property.value32().and_then(|mut ids| ids.next()) != Some(self.pid as u32) {
                continue;
            }
            if Process::read(self.pid).is_none_or(|p| p.started != self.started) {
                break;
            }
            let event = ClientMessageEvent::new(32, window, active, [2, 0, 0, 0, 0]);
            c.send_event(
                false,
                root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            )?
            .check()?;
            return Ok(());
        }
        Err("No matching X11 window".into())
    }
}
