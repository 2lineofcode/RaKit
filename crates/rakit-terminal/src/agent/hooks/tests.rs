use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
};

use super::*;

const USER: &str = r#"{
  "theme": "auto",
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "Bash",
        "hooks": [
          {
            "type": "command",
            "command": "rtk hook claude"
          }
        ]
      }
    ]
  },
  "zed": true
}
"#;

#[test]
fn installs_beside_user_hooks_once_and_removes_cleanly() {
    for agent in [Agent::Claude, Agent::Codex, Agent::Gemini] {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("settings.json");
        fs::write(&path, USER).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!configured(agent, &path).unwrap());

        edit(agent, &path, true).unwrap();
        let installed = fs::read_to_string(&path).unwrap();
        assert!(configured(agent, &path).unwrap());
        assert!(installed.contains("rtk hook claude"));
        assert!(installed.find("\"theme\"") < installed.find("\"zed\""));
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o644
        );
        let backup = home.path().join("settings.json.rakit-backup");
        assert_eq!(fs::read_to_string(&backup).unwrap(), USER);

        edit(agent, &path, true).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), installed);
        assert_eq!(fs::read_to_string(&backup).unwrap(), USER);

        edit(agent, &path, false).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), USER);
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 2);
    }
}

#[test]
fn creates_a_missing_file_and_keeps_a_link() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("new/hooks.json");
    edit(Agent::Codex, &path, false).unwrap();
    assert!(!path.exists());
    edit(Agent::Codex, &path, true).unwrap();
    assert!(configured(Agent::Codex, &path).unwrap());

    let link = home.path().join("linked.json");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    edit(Agent::Codex, &link, false).unwrap();
    assert!(link.symlink_metadata().unwrap().is_symlink());
    assert_eq!(fs::read_to_string(&path).unwrap(), "{}\n");
}

#[test]
fn rejects_malformed_and_oversized_files_untouched() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("settings.json");
    let large = format!("{{\"a\":\"{}\"}}", "x".repeat(MAX_CONFIG));
    for text in [
        "{",
        "[]",
        r#"{"hooks":[]}"#,
        r#"{"hooks":{"Stop":{}}}"#,
        &large,
    ] {
        fs::write(&path, text).unwrap();
        assert!(edit(Agent::Claude, &path, true).is_err());
        assert!(edit(Agent::Claude, &path, false).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 1);
    }
}

#[test]
fn a_hook_is_silent_without_a_pane_or_listener() {
    for agent in Agent::ALL.into_iter().filter(|&agent| agent != Agent::Amp) {
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &local_command(agent, "done")])
            .env_clear()
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(output.status.success());
        let reply: &[u8] = match agent {
            Agent::Gemini | Agent::Antigravity => b"{}",
            _ => b"",
        };
        assert_eq!(output.stdout, reply);
        assert!(output.stderr.is_empty());
    }
}

#[test]
fn a_hook_in_a_pane_writes_only_its_event_to_the_terminal() {
    let pair = portable_pty::native_pty_system()
        .openpty(Default::default())
        .unwrap();
    let token = "0123456789abcdef0123456789abcdef";
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", &local_command(Agent::Claude, "blocked")])
        .env("RAKIT_AGENT_TOKEN", token)
        .env("RAKIT_AGENT_TTY", pair.master.tty_name().unwrap())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"prompt":"private"}"#)
        .unwrap();
    let expected = format!("\x1b]777;{MARK}{token};claude;blocked\x07");
    let mut frame = vec![0; expected.len()];
    pair.master
        .try_clone_reader()
        .unwrap()
        .read_exact(&mut frame)
        .unwrap();
    assert_eq!(frame, expected.as_bytes());
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success() && output.stdout.is_empty());
}

#[test]
fn files_rakit_owns_are_created_and_deleted_but_never_overwritten() {
    for agent in [Agent::Copilot, Agent::Amp] {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("rakit");
        edit(agent, &path, true).unwrap();
        assert!(configured(agent, &path).unwrap());
        edit(agent, &path, false).unwrap();
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
        fs::write(&path, "the user's own").unwrap();
        assert!(edit(agent, &path, true).is_err());
        assert!(edit(agent, &path, false).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "the user's own");
    }
}

#[test]
fn named_and_flat_configurations_keep_the_users_entries() {
    for (agent, file, user) in [
        (
            Agent::Antigravity,
            "hooks.json",
            "{\n  \"mine\": {\n    \"Stop\": []\n  }\n}\n",
        ),
        (
            Agent::Droid,
            "hooks.json",
            "{\n  \"Stop\": [\n    {\n      \"hooks\": []\n    }\n  ]\n}\n",
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(file);
        fs::write(&path, user).unwrap();
        edit(agent, &path, true).unwrap();
        assert!(configured(agent, &path).unwrap());
        edit(agent, &path, false).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), user);
    }
}

#[test]
fn every_agent_has_text_to_copy_to_a_server() {
    for agent in Agent::ALL {
        let (path, text) = remote_config(agent).unwrap();
        assert!(path.starts_with("~/."));
        assert!(text.contains(MARK));
        assert!(!text.contains("/usr/bin/nc"));
        if agent == Agent::Amp {
            assert!(text.contains("const local = false"));
        }
    }
}

#[test]
fn reinstall_upgrades_pane_only_commands_without_duplicates() {
    for agent in Agent::ALL {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("settings.json");
        let (_, old) = remote_config(agent).unwrap();
        fs::write(&path, &old).unwrap();
        assert!(!configured(agent, &path).unwrap());
        edit(agent, &path, true).unwrap();
        assert!(configured(agent, &path).unwrap());
        let new = fs::read_to_string(path).unwrap();
        assert_eq!(new.matches(MARK).count(), old.matches(MARK).count());
    }
}

#[test]
fn external_hook_reports_only_the_event_and_parent_without_a_token() {
    use std::{
        os::unix::net::UnixListener,
        process::{Command, Stdio},
    };

    let home = tempfile::tempdir_in("/tmp").unwrap();
    let directory = home.path().join(if cfg!(target_os = "macos") {
        "Library/Application Support/RaKit Native"
    } else {
        "rakit"
    });
    fs::create_dir_all(&directory).unwrap();
    let listener = UnixListener::bind(directory.join("agent.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut hook = Command::new("/bin/sh");
    hook.args(["-c", &local_command(Agent::Claude, "blocked")])
        .env_clear()
        .env("HOME", home.path())
        .env("XDG_RUNTIME_DIR", home.path())
        .env("RAKIT_AGENT_TOKEN", "invalid");
    assert!(hook.output().unwrap().status.success());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );

    if !std::path::Path::new("/usr/bin/nc").exists() {
        return;
    }
    let mut child = hook
        .env_remove("RAKIT_AGENT_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"prompt":"private"}"#)
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success() && output.stdout.is_empty() && output.stderr.is_empty());
    let (mut stream, _) = listener.accept().unwrap();
    let mut line = String::new();
    stream.read_to_string(&mut line).unwrap();
    assert_eq!(line, format!("v1;claude;blocked;{}\n", std::process::id()));
}
