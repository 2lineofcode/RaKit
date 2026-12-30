use super::{decoder::Decoder, frames::decode, preview::capture_prompt, *};
use crate::agent::hooks::Agent;
use portable_pty::CommandBuilder;
use std::{ffi::OsStr, fs};

#[test]
fn every_shell_turns_instant_prompt_off_before_the_user_files() {
    let (_, zshenv) = startup::zsh_startup(false).next().unwrap();
    let off = zshenv.find("__p9k_instant_prompt_disabled=1").unwrap();
    assert!(off < zshenv.find("builtin source").unwrap());
}

#[test]
fn previews_only_the_rendered_prompt_from_a_login_shell() {
    let home = tempfile::tempdir().unwrap();
    fs::write(
        home.path().join(".zshrc"),
        r#"
        print 'startup noise'
        fixture_prompt() { PROMPT=$'%F{green}RaKit%f %%\n> '; }
        precmd_functions=(fixture_prompt)
    "#,
    )
    .unwrap();
    let cancelled = std::sync::atomic::AtomicBool::new(false);
    let prompt = capture_prompt(
        home.path().as_os_str(),
        Some(home.path().as_os_str()),
        &cancelled,
    );
    assert_eq!(prompt.as_deref(), Some("RaKit %\n>"));
}

#[test]
fn local_history_honors_custom_empty_and_unset_paths() {
    let home = tempfile::tempdir().unwrap();
    let fallback = home.path().join(".zsh_history");
    let custom = home.path().join("custom_history");
    let contents = b": 1700000000:0;echo first\\\nsecond\nls fixtures\n";
    fs::write(&custom, contents).unwrap();
    fs::write(&fallback, "pwd\n").unwrap();
    let mut shell = ShellContext {
        cwd: Some(home.path().display().to_string()),
        catalog: Arc::new(ShellCatalog {
            home: home.path().display().to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(decode(b"history-default", &mut shell));
    assert_eq!(shell.local_history(), ["pwd"]);
    assert!(decode(b"history;custom_history", &mut shell));
    assert_eq!(shell.local_history(), ["echo first\nsecond", "ls fixtures"]);
    assert_eq!(fs::read(&custom).unwrap(), contents);
    assert!(decode(b"history;", &mut shell));
    assert!(shell.local_history().is_empty());
    assert!(!decode(b"history;bad\x1econtrol", &mut shell));
}

#[test]
fn ssh_startup_follows_config_connection_and_remote_shell_markers() {
    let mut decoder = Decoder::new("local").with_remote("remote");
    let mut context = ShellContext::default();
    decoder.feed(b"\x1b]777;rakit;local;ssh-check\x07", |_| {}, &mut context);
    let checking = context.ssh_startup.unwrap();
    assert_eq!(checking.stage, SshStage::CheckingConfig);
    decoder.feed(b"\x1b]777;rakit;local;ssh-enter\x07", |_| {}, &mut context);
    assert_eq!(
        context.ssh_startup.unwrap().stage,
        SshStage::OpeningConnection
    );
    decoder.feed(b"\x1b]777;rakit;remote;ssh-shell\x07", |_| {}, &mut context);
    let starting = context.ssh_startup.unwrap();
    assert_eq!(starting.stage, SshStage::StartingRemoteShell);
    assert_eq!(starting.started, checking.started);
    decoder.feed(b"\x1b]777;rakit;remote;ssh-raw\x07", |_| {}, &mut context);
    assert!(context.ssh_startup.is_none());
    assert!(context.remote);
}

#[test]
fn ssh_target_lasts_as_long_as_its_connection() {
    let mut decoder = Decoder::new("local").with_remote("remote");
    let mut context = ShellContext::default();
    decoder.feed(
        b"\x1b]777;rakit;local;ssh-enter\x07\x1b]777;rakit;local;ssh-target;ops@jump.test\x1e\x1e2222\x07",
        |_| {},
        &mut context,
    );
    let target = context.ssh_target.as_ref().unwrap();
    assert_eq!(target.name(), "ops@jump.test:2222");
    decoder.feed(b"\x1b]777;rakit;local;ssh-leave\x07", |_| {}, &mut context);
    assert!(context.ssh_target.is_none());
}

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

#[test]
fn remote_frames_cannot_restore_local_context() {
    let mut decoder = Decoder::new("local").with_remote("remote");
    let mut context = ShellContext::default();
    let frames = [
        b"\x1b]777;rakit;remote;ready;/ignored\x1e0\x07".as_slice(),
        b"\x1b]777;rakit;local;ssh-enter\x07",
        b"\x1b]777;rakit;remote;ready;/remote\x1e0\x07",
        b"\x1b]777;rakit;remote;ssh-leave\x07",
    ];
    for frame in frames {
        for part in frame.chunks(3) {
            decoder.feed(part, |_| {}, &mut context);
        }
    }
    assert!(context.remote);
    assert_eq!(context.remote_cwd.as_deref(), Some("/remote"));
    assert_eq!(context.prompt_revision, 1);
    assert!(context.cwd.is_none());
    assert_eq!(context.exit_status, None);
    decoder.feed(
        b"\x1b]777;rakit;remote;ready;/remote\x1e7\x07",
        |_| {},
        &mut context,
    );
    assert_eq!(context.exit_status, Some(7));
    assert_eq!(context.prompt_revision, 2);
    decoder.feed(
        b"\x1b]777;rakit;local;ssh-leave\x07\x1b]777;rakit;local;ready;/local\x1e/home\x1e\x1e0\x07",
        |_| {},
        &mut context,
    );
    assert!(!context.remote);
    assert_eq!(context.cwd.as_deref(), Some("/local"));
    assert_eq!(context.exit_status, Some(0));
    assert!(context.remote_cwd.is_none());
}

#[test]
fn codex_frames_are_counted_across_every_split() {
    let input = b"a\x1b]777;rakit-notify;codex;n;approval\x07b\x1b]777;rakit;test;busy\x07c\x1b]777;rakit-notify;codex;n;turn-complete\x07d\x1b]777;rakit-notify;codex;n;nope\x07";
    for split in 0..=input.len() {
        let mut decoder = Decoder::new("test").with_agents("n");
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
            (context.agent.blocked, context.agent.done),
            (1, 1),
            "{split}"
        );
        assert_eq!(
            output, b"abcd\x1b]777;rakit-notify;codex;n;nope\x07",
            "{split}"
        );
    }
}

/// The remote bootstrap runs in a local PTY, standing in for the SSH server. No SSH is used.
#[test]
fn the_remote_shell_refreshes_completion_and_lets_copied_hooks_report() {
    use std::io::{Read, Write};

    for shell in ["/bin/zsh", "/bin/bash"] {
        // macOS ships a Bash too old for the integration.
        if shell == "/bin/bash" && cfg!(target_os = "macos") {
            continue;
        }
        let home = tempfile::tempdir().unwrap();
        let setup: toml_edit::DocumentMut = crate::codex::SETUP.parse().unwrap();
        let relay = setup["notify"].as_array().unwrap().get(2).unwrap();
        fs::write(home.path().join("relay.sh"), relay.as_str().unwrap()).unwrap();
        fs::write(home.path().join(".zshrc"), "").unwrap();
        let (_, config) = crate::agent::hooks::remote_config(Agent::Claude).unwrap();
        let config: serde_json::Value = serde_json::from_str(&config).unwrap();
        let hook = &config["hooks"]["PermissionRequest"][0]["hooks"][0]["command"];
        fs::write(home.path().join("hook.sh"), hook.as_str().unwrap()).unwrap();

        let target = crate::ssh::Target::new("fixture.test", "", None).unwrap();
        let prompts = crate::ssh::askpass::Prompts::new(async_channel::bounded(1).0);
        let (command, mut integration) =
            Integration::for_ssh(target, std::sync::Arc::new(prompts)).unwrap();
        let bootstrap = command.get_argv().last().unwrap().clone();
        let mut command = CommandBuilder::new("/bin/sh");
        command.args([OsStr::new("-c"), &bootstrap]);
        command.env_clear();
        // Ubuntu compinit can ask for confirmation before the first prompt.
        command.env("skip_global_compinit", "1");
        command.env("HOME", home.path());
        command.env("SHELL", shell);
        command.env("PATH", "/usr/bin:/bin");
        command.env("TERM", "xterm-256color");
        command.cwd(home.path());

        let pair = portable_pty::native_pty_system()
            .openpty(Default::default())
            .unwrap();
        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut writer = pair.master.take_writer().unwrap();
        let process = pair.slave.spawn_command(command).unwrap();
        let pid = process.process_id().unwrap();
        let mut child = crate::child::ChildGuard::new(process, pid);
        drop(pair.slave);
        let (sender, output) = std::sync::mpsc::sync_channel(64);
        std::thread::spawn(move || {
            let mut chunk = [0; 4096];
            while let Ok(count @ 1..) = reader.read(&mut chunk) {
                if sender.send(chunk[..count].to_vec()).is_err() {
                    break;
                }
            }
        });

        let mut context = ShellContext {
            remote: true,
            ..Default::default()
        };
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        let mut sent = false;
        let mut checked_catalog = false;
        let mut done = false;
        while !done && Instant::now() < deadline {
            let Ok(bytes) = output.recv_timeout(std::time::Duration::from_millis(100)) else {
                continue;
            };
            integration.decoder.feed(&bytes, |_| {}, &mut context);
            if !sent && context.prompt_revision > 0 {
                sent = true;
                writer.write_all(b"test \"$LC_COLLATE\" = C && alias fixture_git='git checkout'; export RAKIT_FIXTURE_VAR=1; fixture_command() { :; }; CDPATH=/tmp:.; false\r").unwrap();
            }
            if !checked_catalog && context.prompt_revision > 1 {
                assert_eq!(context.exit_status, Some(1));
                let catalog = &context.remote_catalog;
                assert_eq!(
                    catalog.aliases.get("fixture_git").map(String::as_str),
                    Some("git checkout")
                );
                assert!(
                    catalog
                        .commands
                        .iter()
                        .any(|name| name == "fixture_command")
                );
                assert!(
                    catalog
                        .environment_names
                        .iter()
                        .any(|name| name == "RAKIT_FIXTURE_VAR")
                );
                assert_eq!(catalog.cdpath, "/tmp:.");
                assert!(!catalog.truncated);
                checked_catalog = true;
                writer
                    .write_all(b"sh ~/hook.sh </dev/null; sh ~/relay.sh '{\"type\":\"agent-turn-complete\",}'; sleep 5\r")
                    .unwrap();
            }
            done = context.agent.blocked > 0 && context.agent.done > 0;
        }
        let _ = child.finish();
        assert!(sent, "{shell}: no remote prompt");
        assert!(checked_catalog, "{shell}: no refreshed catalog");
        assert!(done, "{shell}: the hook or relay reported nothing");
    }
}

#[test]
fn quoted_arguments_round_trip_as_one_literal_word() {
    for value in ["", "a 'quoted' path", "$HOME * ;\nsecond line"] {
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("printf '%s' {}", quote(value))])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, value.as_bytes());
    }
}
