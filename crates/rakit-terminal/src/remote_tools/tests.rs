use super::{files::parse_directory, transport::mux_command, *};
use std::{fs, process::Command};

thread_local! {
    pub(super) static SERVER_HOME: std::cell::RefCell<Option<PathBuf>> = Default::default();
}

#[path = "tests/git.rs"]
mod git_helpers;

#[test]
fn saved_connections_use_their_own_socket_regardless_of_session_id() {
    let (mut terminal, _, _worker) =
        Terminal::disconnected_ssh(crate::Size { cols: 80, rows: 24 }).unwrap();
    let (input, _commands) = async_channel::bounded(1);
    terminal.input = input;
    let temp = tempfile::tempdir_in("/tmp").unwrap();
    let sockets = temp.path().to_owned();
    *terminal.shared.remote_sockets.lock().unwrap() = Some(sockets.clone());
    {
        let mut shell = terminal.shared.shell_context.lock().unwrap();
        shell.remote_cwd = Some("/workspace".into());
        shell.remote_session = 42;
        shell.ssh_generation = 3;
    }
    let saved = terminal.remote_target().unwrap();
    assert_eq!(saved.session, 42);
    assert_eq!(saved.socket, sockets.join("m-1"));
    let _socket = std::os::unix::net::UnixListener::bind(&saved.socket).unwrap();
    let mux = saved.sftp_command().unwrap();
    assert_eq!(mux.get_args().last().unwrap(), "sftp");

    terminal.ssh = false;
    let manual = terminal.remote_target().unwrap();
    assert_eq!(manual.socket, sockets.join("m-3"));
    assert!(manual.sftp_command().is_err());
    let _socket = std::os::unix::net::UnixListener::bind(&manual.socket).unwrap();
    terminal
        .shared
        .shell_context
        .lock()
        .unwrap()
        .prompt_revision += 1;
    assert!(!manual.is_current());
    assert!(manual.sftp_command().is_ok());
    terminal.stop();
    assert!(terminal.remote_target().is_none());
    assert!(manual.sftp_command().is_err());
}

#[test]
fn mux_has_no_network_fallback_and_directory_entries_stay_inside_root() {
    for subsystem in [false, true] {
        let command = mux_command(Path::new("/tmp/rakit/control"), subsystem);
        assert!(
            command
                .get_args()
                .any(|arg| arg == "-oProxyCommand=/usr/bin/false")
        );
        assert_eq!(command.get_args().any(|arg| arg == "-s"), subsystem);
    }
    let directory = parse_directory("/remote", b"dsrc\0fREADME\0lref\0f../outside\0!\0").unwrap();
    assert!(directory.limited);
    assert_eq!(directory.entries.len(), 3);
    assert_eq!(directory.entries[0].path, "/remote/src");
    assert!(directory.entries.iter().any(|entry| entry.symlink));
    assert!(parse_directory("/remote", b"dunfinished").is_err());
}

#[test]
fn remote_completion_lists_server_hosts_and_cdpath_folders() {
    let (mut terminal, _, _worker) =
        Terminal::disconnected_ssh(crate::Size { cols: 80, rows: 24 }).unwrap();
    let (input, _commands) = async_channel::bounded(1);
    terminal.input = input;
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let home_path = home.path().canonicalize().unwrap();
    std::fs::create_dir_all(home_path.join(".ssh")).unwrap();
    std::fs::create_dir_all(home_path.join("work/project")).unwrap();
    std::fs::write(home_path.join(".ssh/config"), "Host jump *.internal\n").unwrap();
    *terminal.shared.remote_sockets.lock().unwrap() = Some(home_path.clone());
    {
        let mut shell = terminal.shared.shell_context.lock().unwrap();
        shell.remote_cwd = Some(home_path.display().to_string());
        shell.remote_session = 7;
    }
    let target = terminal.remote_target().unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(&target.socket).unwrap();
    SERVER_HOME.with_borrow_mut(|server| *server = Some(home_path.clone()));
    let catalog = crate::completion::ShellCatalog {
        cwd: home_path.display().to_string(),
        home: home_path.display().to_string(),
        cdpath: "~/work".into(),
        ..Default::default()
    };
    let values = |draft: &str| -> Vec<String> {
        let stop = AtomicBool::new(false);
        crate::completion::complete_remote_on(draft, draft.len(), &catalog, &target, &stop)
            .unwrap()
            .items
            .into_iter()
            .map(|item| item.value)
            .collect()
    };
    assert_eq!(values("ssh "), ["jump"]);
    assert_eq!(values("cd pro"), ["project/"]);
    SERVER_HOME.with_borrow_mut(|server| *server = None);
}

#[test]
fn helper_reads_literal_paths_and_rejects_escape() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let literal = root.join("file '$(false)'.txt");
    let outside = fixture.path().join("outside");
    std::fs::write(&literal, "fixture").unwrap();
    std::fs::write(&outside, "outside").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    let run = |operation, path: &Path| {
        Command::new("/bin/sh")
            .args([
                "-c",
                include_str!("../ssh-read-only.sh"),
                "rakit",
                operation,
            ])
            .arg(&root)
            .arg(path)
            .output()
            .unwrap()
    };
    let listing = run("list", &root);
    assert!(listing.status.success());
    let entries = parse_directory(root.to_str().unwrap(), &listing.stdout)
        .unwrap()
        .entries;
    assert_eq!(entries.len(), 2);
    assert_eq!(run("preview", &literal).stdout, b"fixture");
    assert!(!run("preview", &outside).status.success());
    assert!(!run("preview", &root.join("link")).status.success());
}

#[test]
fn remote_absolute_paths_are_bounded_and_control_free() {
    assert!(valid_absolute_path(&format!("/{}", "x".repeat(8191))));
    assert!(!valid_absolute_path(&format!("/{}", "x".repeat(8192))));
    assert!(!valid_absolute_path("relative"));
    assert!(!valid_absolute_path("/a\nb"));
}

#[test]
fn attachment_delivery_rejects_a_replaced_session() {
    let (mut terminal, _, _worker) =
        Terminal::disconnected_ssh(crate::Size { cols: 80, rows: 24 }).unwrap();
    let (input, commands) = async_channel::bounded(1);
    terminal.input = input;
    let temp = tempfile::tempdir().unwrap();
    *terminal.shared.remote_sockets.lock().unwrap() = Some(temp.path().to_owned());
    {
        let mut shell = terminal.shared.shell_context.lock().unwrap();
        shell.remote_cwd = Some("/workspace".into());
        shell.remote_session = 42;
        shell.busy = true;
    }
    let before = terminal.remote_target().unwrap();
    terminal.shared.shell_context.lock().unwrap().remote_session += 1;
    let after = terminal.remote_target().unwrap();
    assert!(!after.same_connection(&before));
    assert!(!before.send_attachment(b"fixture"));
    assert!(commands.is_empty());
    assert!(after.send_attachment(b"fixture"));
    assert_eq!(commands.try_recv().unwrap(), b"fixture");
    terminal.stop();
}
