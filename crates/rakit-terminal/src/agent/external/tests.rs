use super::*;
use crate::agent::{AgentStatus, hooks::local_command};
use std::{
    io::Write,
    os::unix::{fs::PermissionsExt, net::UnixStream as Client},
    process::{Command, Stdio},
};

#[test]
fn accepts_only_one_bounded_hook_frame() {
    let m = Message::parse(b"v1;codex;blocked;32\n").unwrap();
    assert_eq!((m.agent, m.event, m.pid), ("codex", Event::Blocked, 32));
    for line in [
        "v2;codex;done;32\n",
        "v1;unknown;done;32\n",
        "v1;codex;unknown;32\n",
        "v1;codex;done;32",
        "v1;codex;done;32;extra\n",
        "v1;codex;done;1\n",
        "v1;codex;done;+32\n",
        "v1;codex;done;32\nv1;codex;done;32\n",
        &format!("v1;codex;done;{:060}\n", 32),
    ] {
        assert!(Message::parse(line.as_bytes()).is_none());
    }
}

#[test]
fn replaces_only_stale_sockets_and_leaves_replacements_alone() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let dir = root.path().join("rakit");
    let path = dir.join("agent.sock");
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    fs::write(&path, "keep").unwrap();
    assert!(Listener::bind(&dir).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "keep");
    fs::remove_file(&path).unwrap();
    let stale = UnixListener::bind(&path).unwrap();
    // A parallel test may be between fork and exec with a copy of this descriptor.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::shutdown(std::os::fd::AsRawFd::as_raw_fd(&stale), libc::SHUT_RDWR);
    }
    drop(stale);
    let first = Listener::bind(&dir).unwrap();
    assert!(Listener::bind(&dir).is_err());
    let _silent_peer = Client::connect(&path).unwrap();
    fs::remove_file(&path).unwrap();
    let next = Listener::bind(&dir).unwrap();
    first.stop();
    assert!(path.exists());
    next.stop();
    assert!(!path.exists());
    Listener::bind(&dir).unwrap().stop();
    let link = root.path().join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    assert!(Listener::bind(&link).is_err());
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(Listener::bind(&dir), Err(e) if e.kind() == io::ErrorKind::PermissionDenied));
}

#[test]
fn shell_hooks_track_the_same_agent_until_exit() {
    if !Path::new("/usr/bin/nc").exists() {
        return;
    }
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let home = root.path();
    let dir = home.join(if cfg!(target_os = "macos") {
        "Library/Application Support/RaKit Native"
    } else {
        "rakit"
    });
    fs::create_dir_all(dir.parent().unwrap()).unwrap();
    let listener = Listener::bind(&dir).unwrap();
    let socket = dir.join("agent.sock");
    let executable = home.join("codex");
    fs::copy("/bin/sh", &executable).unwrap();
    let mut child = Command::new(executable)
        .args([
            "-c",
            r#"while read event; do /bin/sh "$event" </dev/null; done"#,
        ])
        .current_dir(home)
        .env_clear()
        .env("HOME", home)
        .env("XDG_RUNTIME_DIR", home)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let pid = child.id() as i32;
    let receive = || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            timeout(Duration::from_secs(7), listener.updates.recv())
                .await
                .unwrap()
                .unwrap()
        })
    };
    // The test process is not the agent's descendant, even if it knows the real PID.
    writeln!(Client::connect(&socket).unwrap(), "v1;codex;failed;{pid}").unwrap();
    let mut first = None;
    for (event, status) in [
        ("prompt", Some(AgentStatus::Working)),
        ("blocked", Some(AgentStatus::Blocked)),
        ("end", None),
        ("start", None),
        ("done", Some(AgentStatus::Done)),
    ] {
        fs::write(home.join(event), local_command(Agent::Codex, event)).unwrap();
        writeln!(input, "{event}").unwrap();
        let sessions = receive();
        assert_eq!(sessions.len(), 1);
        let s = &sessions[0];
        assert_eq!(s.id.pid, pid);
        assert_eq!(s.state.status, status);
        assert_eq!(s.state.failed, 0);
        assert_eq!(s.cwd.as_deref(), home.canonicalize().unwrap().to_str());
        assert_eq!(s.id, *first.get_or_insert(s.id));
        assert!(Process::agent(pid, pid, "Claude Code").is_none());
    }
    let mut full: Vec<_> = (1..=64)
        .map(|started| {
            Session::new(
                Id {
                    pid: 0,
                    agent: "codex",
                    started,
                },
                "Codex",
            )
        })
        .collect();
    let message = || Message {
        agent: "codex",
        pid,
        event: Event::Done,
    };
    assert!(message().apply(pid, &mut full).is_none());
    full.pop();
    message().apply(pid, &mut full).unwrap();
    message().apply(pid, &mut full).unwrap();
    assert_eq!(full.len(), 64);
    assert_eq!(full.last().unwrap().state.done, 1);
    drop(input);
    child.wait().unwrap();
    assert!(receive().is_empty());
    listener.stop();
    assert!(!socket.exists());
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "sets root window properties, only run under a disposable Xvfb display"]
fn isolated_x11_activation() {
    use std::io::{BufRead, BufReader};
    use x11rb::{
        connection::Connection,
        protocol::{Event as XEvent, xproto::*},
        wrapper::ConnectionExt as _,
    };
    assert_eq!(std::env::var("RAKIT_XVFB_TEST").as_deref(), Ok("1"));
    let home = tempfile::tempdir().unwrap();
    for name in ["kitty", "codex"] {
        fs::copy("/bin/sh", home.path().join(name)).unwrap();
    }
    let mut shell = Command::new(home.path().join("kitty"))
        .current_dir(home.path())
        .args(["-c", "./codex -c 'echo $$; read line'; exit 0"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pid = String::new();
    BufReader::new(shell.stdout.take().unwrap())
        .read_line(&mut pid)
        .unwrap();
    let pid = pid.trim().parse().unwrap();
    let mut sessions = vec![];
    Message {
        agent: "codex",
        pid,
        event: Event::Prompt,
    }
    .apply(pid, &mut sessions)
    .unwrap();
    let s = &sessions[0];
    assert_eq!(s.source.as_deref(), Some("kitty"));
    assert!(s.can_focus());

    let (c, screen) = x11rb::connect(None).unwrap();
    let root = c.setup().roots[screen].root;
    let atom = |name| c.intern_atom(false, name).unwrap().reply().unwrap().atom;
    let active = atom(b"_NET_ACTIVE_WINDOW");
    let list = atom(b"_NET_CLIENT_LIST");
    let owner = atom(b"_NET_WM_PID");
    let window = c.generate_id().unwrap();
    c.create_window(
        0,
        window,
        root,
        0,
        0,
        64,
        64,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &Default::default(),
    )
    .unwrap()
    .check()
    .unwrap();
    c.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY),
    )
    .unwrap()
    .check()
    .unwrap();
    c.change_property32(PropMode::REPLACE, root, list, AtomEnum::WINDOW, &[window])
        .unwrap()
        .check()
        .unwrap();
    for id in [0, shell.id()] {
        c.change_property32(PropMode::REPLACE, window, owner, AtomEnum::CARDINAL, &[id])
            .unwrap()
            .check()
            .unwrap();
        assert_eq!(s.focus(), id != 0);
    }
    let Some(XEvent::ClientMessage(message)) = c.poll_for_event().unwrap() else {
        panic!()
    };
    assert_eq!((message.window, message.type_), (window, active));
    shell.wait().unwrap();
    assert!(!s.focus());
}
