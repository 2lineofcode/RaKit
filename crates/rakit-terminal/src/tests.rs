use super::input::guard_ssh_escapes;
use super::*;
use alacritty_terminal::vte::ansi::Color;
use portable_pty::CommandBuilder;
use std::time::Duration;
use std::{os::unix::fs::PermissionsExt, time::Instant};

#[test]
fn shell_input_reports_command_duration_without_command_blocks() {
    let (terminal, _, worker) =
        Terminal::start(Size { cols: 80, rows: 24 }, None, || Ok(())).unwrap();
    terminal.set_shell_mode(true);
    let deadline = Instant::now() + Duration::from_secs(5);
    while terminal.shell_context().prompt_revision == 0 {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    assert!(terminal.send(b"sleep 0.05\r"));
    loop {
        let shell = terminal.shell_context();
        if let Some(duration) = shell.command_duration {
            assert!(duration >= Duration::from_millis(30));
            assert_eq!(shell.exit_status, Some(0));
            assert!(terminal.blocks().is_empty());
            break;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    worker.join();
}

#[test]
fn replaces_an_exited_local_shell_and_keeps_its_blocks() {
    let size = Size { cols: 80, rows: 24 };
    let (terminal, changes, worker) = Terminal::start(size, None, || Ok(())).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let wait_for = |test: &dyn Fn() -> bool| {
        while !test() {
            assert!(Instant::now() < deadline);
            let _ = changes.try_recv();
            thread::sleep(Duration::from_millis(10));
        }
    };
    wait_for(&|| terminal.shell_context().prompt_revision > 0);
    terminal.submit("printf 'before exit'; exit").unwrap();
    wait_for(&|| terminal.local_restart_needed());
    worker.join();
    let (replacement, _, worker) = terminal.restart_local(size, || Ok(())).unwrap();
    assert!(!replacement.local_restart_needed());
    assert!(replacement.blocks().iter().any(|block| {
        block.exit_status.is_none() && block.command == "printf 'before exit'; exit"
    }));
    worker.join();
}

#[test]
fn resolves_http_osc8_labels_only() {
    let (terminal, _, worker) = Terminal::disconnected_ssh(Size { cols: 50, rows: 5 }).unwrap();
    {
        let mut grid = terminal.shared.grid.lock().unwrap();
        let mut parser: Processor = Processor::new();
        parser.advance(
                &mut *grid,
                b"\x1b]8;;https://example.com\x07label\x1b]8;;\x07 \x1b]8;;file:///tmp/x\x07local\x1b]8;;\x07",
            );
    }
    assert_eq!(
        terminal.url_at(0, 2).as_deref(),
        Some("https://example.com")
    );
    assert_eq!(terminal.url_at(0, 7), None);
    worker.join();
}

#[test]
fn a_typed_ssh_reads_the_saved_password_of_its_own_target() {
    ssh::use_saved_passwords(|target, port| {
        (target.name() == "ops@vault-fixture" && port == 22)
            .then(|| zeroize::Zeroizing::new(b"fixture-secret".to_vec()))
    });
    let fixture = tempfile::tempdir().unwrap();
    let client = fixture.path().join("ssh");
    // Stands in for OpenSSH: its askpass helper is this test binary.
    std::fs::write(
            &client,
            r#"#!/bin/sh
[ "$1" = -G ] && { printf 'sessiontype default\nrequesttty auto\nport 22\n'; exit; }
[ -n "$SSH_ASKPASS" ] || { printf 'NO-ASKPASS\n'; exit 0; }
case "$*" in
  *root@*) answers=typed-root,- ;;
  *) answers=fixture-secret,typed-again ;;
esac
if RAKIT_TEST_AUTH_ANSWERS=$answers RAKIT_TEST_AUTH_MODE=peer RAKIT_TEST_AUTH_PATH="$RAKIT_NATIVE_SSH_ASKPASS_SOCKET" \
  "$SSH_ASKPASS" --exact ssh::askpass::tests::socket_peer_fixture --test-threads=1 >/dev/null 2>&1
then printf "SERVED[$answers]\n"; else printf 'REFUSED\n'; fi
"#,
        )
        .unwrap();
    std::fs::set_permissions(client, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (terminal, _, _worker) = Terminal::start(
        Size {
            cols: 100,
            rows: 24,
        },
        None,
        || Ok(()),
    )
    .unwrap();
    // What the dialog would do, one entry per question; `None` cancels.
    let answers = std::cell::RefCell::new(std::collections::VecDeque::from([
        Some("typed-again"),
        Some("typed-root"),
        None,
    ]));
    let rejected = std::cell::RefCell::new(Vec::new());
    let wait = |after: u64| {
        let deadline = Instant::now() + Duration::from_secs(7);
        loop {
            let context = terminal.shell_context();
            if !context.busy && context.prompt_revision > after {
                break context.prompt_revision;
            }
            if let Some(prompt) = terminal.ssh_prompt() {
                assert_eq!(prompt.kind, ssh::askpass::PromptKind::Password);
                rejected.borrow_mut().push(prompt.rejected);
                let answer = answers
                    .borrow_mut()
                    .pop_front()
                    .expect("unexpected question");
                terminal.answer_ssh_prompt(
                    prompt.id,
                    answer.map(|text| zeroize::Zeroizing::new(text.to_owned())),
                );
            }
            assert!(Instant::now() < deadline, "the shell did not return");
            thread::sleep(Duration::from_millis(10));
        }
    };
    let printed = |marker: &str| {
        terminal
            .blocks()
            .iter()
            .any(|block| block.output().contains(marker))
    };
    let ready = wait(0);
    terminal
        .submit(&format!(
            "export PATH='{}':\"$PATH\"",
            fixture.path().display()
        ))
        .unwrap();
    let ready = wait(ready);
    terminal.submit("ssh ops@vault-fixture").unwrap();
    let ready = wait(ready);
    assert!(printed("SERVED[fixture-secret,typed-again]"));
    // The connection ended, so what was typed into it is gone.
    assert!(terminal.take_ssh_password().is_none());
    // Another user: nothing saved, so the dialog is asked, then cancelled.
    terminal.submit("ssh root@vault-fixture").unwrap();
    let ready = wait(ready);
    assert!(printed("SERVED[typed-root,-]"));
    assert_eq!(*rejected.borrow(), [true, false, true]);
    assert!(terminal.ssh_prompt().is_none());
    terminal
        .submit("print -r -- \"LEFT[${SSH_ASKPASS-}]\"")
        .unwrap();
    wait(ready);
    assert!(printed("LEFT[]"));
}

#[test]
fn manual_ssh_restores_the_local_prompt_after_remote_commands() {
    let fixture = tempfile::tempdir().unwrap();
    let client = fixture.path().join("ssh");
    std::fs::write(
        &client,
        r#"#!/bin/sh
case "$1" in
  -G) printf 'sessiontype default\nrequesttty auto\n'; exit ;;
  -tt) ;;
  *) printf 'RAW-SSH-FIXTURE\n'; exit ;;
esac
for arg do
  if [ "$arg" = rejected ]; then
    printf 'FAILED-SSH-FIXTURE\n'
    exit 255
  fi
  remote=$arg
done
export HOME=$RAKIT_FIXTURE_HOME ZDOTDIR=$RAKIT_FIXTURE_HOME SHELL=/bin/zsh
cd "$HOME" || exit
stty -echo
printf 'AUTH-FIXTURE\n'
IFS= read -r auth || exit
stty echo
[ "$auth" = PTY-INPUT-FIXTURE ] || exit 255
printf 'REMOTE-LOGIN-FIXTURE\n'
exec /bin/sh -c "$remote"
"#,
    )
    .unwrap();
    std::fs::set_permissions(client, std::fs::Permissions::from_mode(0o700)).unwrap();
    let remote_home = fixture.path().join("remote");
    std::fs::create_dir(&remote_home).unwrap();
    std::fs::write(remote_home.join(".zshrc"), "PROMPT='fixture> '\n").unwrap();
    let (terminal, _, worker) = Terminal::start(
        Size {
            cols: 100,
            rows: 24,
        },
        None,
        || Ok(()),
    )
    .unwrap();
    let wait = |predicate: &dyn Fn(&ShellContext) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(7);
        loop {
            let context = terminal.shell_context();
            if predicate(&context) {
                break context;
            }
            assert!(terminal.status().is_none(), "PTY terminated unexpectedly");
            assert!(
                Instant::now() < deadline,
                "SSH fixture did not reach its next prompt"
            );
            thread::sleep(Duration::from_millis(10));
        }
    };
    let local = wait(&|shell| shell.cwd.is_some());
    terminal
        .submit(&format!(
            "export RAKIT_FIXTURE_HOME='{}' PATH='{}':\"$PATH\"",
            remote_home.display(),
            fixture.path().display(),
        ))
        .unwrap();
    wait(&|shell| !shell.busy && shell.prompt_revision > local.prompt_revision);
    terminal.submit("ssh -p 2222 fixture").unwrap();
    let authenticating = wait(&|shell| {
        shell.remote
            && shell.busy
            && shell.ssh_startup.is_some_and(|startup| startup.has_output)
            && terminal
                .frame()
                .runs
                .iter()
                .any(|run| run.text.contains("AUTH-FIXTURE"))
    });
    assert_eq!(authenticating.remote_cwd, None);
    let progress = authenticating.ssh_startup.unwrap();
    assert_eq!(progress.stage, SshStage::OpeningConnection);
    assert!(
        progress.has_output,
        "authentication output must reveal the PTY"
    );
    assert!(terminal.submit("unexpected composer input").is_err());
    assert!(terminal.send(b"PTY-INPUT-FIXTURE\r"));
    let connected = wait(&|shell| shell.remote && !shell.busy);
    assert!(connected.ssh_startup.is_none());
    assert!(!terminal.cancel_ssh_startup(progress.started));
    assert_eq!(connected.remote_cwd.as_deref(), remote_home.to_str());
    assert_eq!(connected.cwd, None);
    let (shell, user, hostname) = connected.remote_history_host.as_ref().unwrap();
    assert_eq!(shell, "zsh");
    assert!(!user.is_empty() && !hostname.is_empty());
    assert_eq!(connected.exit_status, None);
    assert_eq!(
        connected.ssh_target.as_ref().map(|target| target.name()),
        Some("fixture:2222".to_owned())
    );
    assert!(
        terminal
            .blocks()
            .iter()
            .any(|block| block.command == "ssh -p 2222 fixture" && block.remote_session == 0)
    );

    terminal
        .submit("printf 'REMOTE-COMMAND-FIXTURE\\n'")
        .unwrap();
    let remote_prompt =
        wait(&|shell| !shell.busy && shell.prompt_revision > connected.prompt_revision);
    assert!(remote_prompt.remote);
    assert_eq!(remote_prompt.exit_status, Some(0));
    let payload = format!("é{}\tend\n~.\\nsecond line", "x".repeat(2048));
    let draft = format!("printf '%s' '{payload}' > receipt-fixture");
    let id = terminal.submit_with_receipt(&draft).unwrap().unwrap();
    wait(&|shell| shell.ssh_submission == Some((id, true)) && !shell.busy);
    assert_eq!(
        std::fs::read_to_string(remote_home.join("receipt-fixture")).unwrap(),
        payload
    );
    let accepted = terminal.shell_context().prompt_revision;
    terminal.submit("zle -D _rakit_ssh_submit").unwrap();
    wait(&|shell| !shell.busy && shell.prompt_revision > accepted);
    let id = terminal
        .submit_with_receipt("touch rejected-fixture\n:")
        .unwrap()
        .unwrap();
    wait(&|shell| shell.ssh_submission == Some((id, false)));
    assert!(!remote_home.join("rejected-fixture").exists());
    let rejected = terminal.shell_context().prompt_revision;
    assert!(terminal.send(b"\x03"));
    wait(&|shell| !shell.busy && shell.prompt_revision > rejected);
    terminal.submit("exit").unwrap();
    let restored = wait(&|shell| {
        !shell.busy && !shell.remote && shell.prompt_revision > remote_prompt.prompt_revision
    });
    assert_eq!(restored.cwd, local.cwd);
    assert_eq!(restored.remote_cwd, None);
    assert_eq!(restored.remote_history_host, None);
    assert_eq!(restored.ssh_target, None);

    terminal.submit("ssh fixture uptime").unwrap();
    let raw = wait(&|shell| !shell.busy && shell.prompt_revision > restored.prompt_revision);
    assert!(!raw.remote);
    terminal.submit("ssh rejected").unwrap();
    let failed = wait(&|shell| !shell.busy && shell.prompt_revision > raw.prompt_revision);
    assert!(!failed.remote);
    assert_eq!(failed.cwd, local.cwd);
    assert_eq!(failed.exit_status, Some(255));
    let blocks = terminal.blocks();
    assert!(
        blocks
            .iter()
            .any(|block| block.command == "ssh -p 2222 fixture")
    );
    for marker in [
        "REMOTE-LOGIN-FIXTURE",
        "REMOTE-COMMAND-FIXTURE",
        "RAW-SSH-FIXTURE",
        "FAILED-SSH-FIXTURE",
    ] {
        assert!(
            blocks
                .iter()
                .flat_map(|block| &block.lines)
                .any(|line| line.text.contains(marker)),
            "missing {marker}"
        );
    }
    assert!(
        blocks
            .iter()
            .flat_map(|block| &block.lines)
            .all(|line| !line.text.contains("PTY-INPUT-FIXTURE"))
    );
    terminal.submit("ssh fixture").unwrap();
    let retry =
        wait(&|shell| shell.remote && shell.ssh_startup.is_some_and(|startup| startup.has_output));
    assert!(terminal.cancel_ssh_startup(retry.ssh_startup.unwrap().started));
    let cancelled = wait(&|shell| {
        !shell.busy && !shell.remote && shell.prompt_revision > failed.prompt_revision
    });
    assert!(cancelled.ssh_startup.is_none());
    worker.join();
}

#[test]
fn a_tilde_never_follows_a_line_break_over_ssh() {
    assert_eq!(
        guard_ssh_escapes("cat <<E\n~.\n~\nE"),
        "cat <<E\n\x1b[201~\x1b[200~~.\n\x1b[201~\x1b[200~~\nE"
    );
    assert_eq!(guard_ssh_escapes("ls ~\nls"), "ls ~\nls");
}

#[test]
fn remote_bash_refuses_an_oversized_line_before_enqueuing_it() {
    let (terminal, _, _worker) = Terminal::disconnected_ssh(Size { cols: 80, rows: 24 }).unwrap();
    {
        let mut context = terminal.shared.shell_context.lock().unwrap();
        context.remote_cwd = Some("/fixture".into());
        context.remote_history = Some((false, String::new()));
    }
    let mut parser: Processor = Processor::new();
    parser.advance(&mut *terminal.shared.grid.lock().unwrap(), b"\x1b[?2004h");
    assert_eq!(
        terminal.submit(&"é".repeat(512)),
        Err("SSH Bash commands are limited to 1,023 bytes per line.")
    );
    assert!(!terminal.shell_context().busy);
    assert!(terminal.shared.command.lock().unwrap().is_none());
}

#[test]
fn remote_pty_keeps_output_in_the_grid() {
    let mut command = CommandBuilder::new("/bin/echo");
    command.arg("RAKIT-RAW-FIXTURE");
    let (terminal, _, worker) = Terminal::start_process(
        Size { cols: 80, rows: 24 },
        None,
        Some(SshLaunch::Raw(command)),
        blocks::Blocks::default(),
        false,
        || Ok(()),
    )
    .unwrap();
    terminal.set_shell_mode(false);
    let deadline = Instant::now() + Duration::from_secs(5);
    while terminal.status().is_none() {
        assert!(Instant::now() < deadline, "PTY fixture did not exit");
        thread::sleep(Duration::from_millis(10));
    }
    assert!(terminal.is_ssh());
    assert_eq!(terminal.status(), Some("SSH connection closed."));
    assert!(
        terminal
            .frame()
            .runs
            .iter()
            .any(|run| run.text.contains("RAKIT-RAW-FIXTURE"))
    );
    assert!(terminal.shell_context().cwd.is_none());
    assert!(terminal.blocks().is_empty());
    worker.join();
}

#[test]
fn live_find_counts_grid_matches_and_tracks_navigation() {
    let mut command = CommandBuilder::new("/usr/bin/printf");
    command.arg("needle NEEDLE\nother\n");
    let (terminal, _, worker) = Terminal::start_process(
        Size { cols: 80, rows: 24 },
        None,
        Some(SshLaunch::Raw(command)),
        blocks::Blocks::default(),
        false,
        || Ok(()),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while terminal.status().is_none() {
        assert!(Instant::now() < deadline, "PTY fixture did not exit");
        thread::sleep(Duration::from_millis(10));
    }
    worker.join();

    assert_eq!(
        terminal.find("needle", None, false, false, 10),
        Some((2, None))
    );
    assert_eq!(
        terminal.find("needle", Some(true), false, false, 10),
        Some((2, Some(1)))
    );
    assert_eq!(
        terminal.find("needle", Some(true), false, false, 10),
        Some((2, Some(2)))
    );
    assert_eq!(
        terminal.find("needle", None, false, true, 10),
        Some((1, None))
    );
    assert_eq!(
        terminal.find("needle", None, false, false, 1),
        Some((2, None))
    );
    assert_eq!(terminal.find("(", None, true, false, 10), None);
}

#[test]
fn foreground_command_names_the_running_job() {
    let (terminal, _, worker) =
        Terminal::start(Size { cols: 80, rows: 24 }, None, || Ok(())).unwrap();
    terminal.set_shell_mode(true);
    let deadline = Instant::now() + Duration::from_secs(10);
    while terminal.shell_context().prompt_revision == 0 {
        assert!(Instant::now() < deadline, "shell prompt did not appear");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(terminal.send(b"sleep 30\r"));
    let deadline = Instant::now() + Duration::from_secs(10);
    let found = loop {
        // Until the job takes the terminal, the probe still names the idle shell.
        if let Some(command) = terminal.foreground_command().filter(|c| c == "sleep 30") {
            break command;
        }
        assert!(Instant::now() < deadline, "foreground job was not reported");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(found, "sleep 30");
    assert!(terminal.send(&[0x03]));
    drop(worker);
}

#[test]
fn shell_round_trip_resize_and_descendant_cleanup() {
    let (terminal, _, worker) =
        Terminal::start(Size { cols: 80, rows: 24 }, None, || Ok(())).unwrap();
    // Keep output on the grid instead of moving it into a command block.
    terminal.set_shell_mode(true);
    terminal.resize(Size { cols: 91, rows: 28 });
    assert!(terminal.send(b"stty -echo; stty size | tr ' ' ':'; sleep 300 & printf '\\116\\101\\124\\111\\126\\105:%s\\n' $!\r"));
    let deadline = Instant::now() + Duration::from_secs(5);
    let pid = loop {
        let mut rows = vec![String::new(); 28];
        for run in terminal.frame().runs {
            rows[run.row].push_str(&run.text);
        }
        if let Some(pid) = rows.iter().find_map(|row| {
            row.strip_prefix("NATIVE:")?
                .trim()
                .parse::<libc::pid_t>()
                .ok()
        }) {
            assert!(rows.iter().any(|row| row == "28:91"));
            break pid;
        }
        assert!(Instant::now() < deadline, "PTY fixture did not finish");
        thread::sleep(Duration::from_millis(10));
    };
    assert!(pid > 1);
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
    worker.join();
    let deadline = Instant::now() + Duration::from_secs(2);
    while unsafe { libc::kill(pid, 0) } == 0 {
        assert!(
            Instant::now() < deadline,
            "PTY descendant survived shutdown"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn cold_history_preserves_cells_search_and_reflow() {
    use alacritty_terminal::{
        event::VoidListener,
        index::{Direction, Point, Side},
        selection::{Selection, SelectionType},
        term::search::RegexSearch,
    };
    let mut term = Term::new(Config::default(), &Size { cols: 24, rows: 6 }, VoidListener);
    let mut parser: Processor = Processor::new();
    let original = "awal-café-語界-pemisah-終端-akhir";
    parser.advance(
        &mut term,
        format!("\x1b[38;2;20;90;240m{original}\x1b[0m\r\n").as_bytes(),
    );
    for _ in 0..96 {
        parser.advance(&mut term, b"tail\r\n");
    }
    // The upstream regex iterates base cells, omitting combining extras.
    let base = original.replace('\u{0301}', "");
    let mut search = RegexSearch::new(&base).unwrap();
    let find = |term: &Term<VoidListener>, search: &mut RegexSearch| {
        term.search_next(
            search,
            Point::new(term.topmost_line(), Column(0)),
            Direction::Right,
            Side::Left,
            None,
        )
        .unwrap()
    };
    let before = find(&term, &mut search);
    assert!(before.start().line.0 < -64);
    assert_eq!(
        term.grid()[Point::new(before.start().line, Column(8))].zerowidth(),
        Some(&['\u{0301}'][..])
    );
    term.resize(Size { cols: 47, rows: 6 });
    let after = find(&term, &mut search);
    let mut selection = Selection::new(SelectionType::Simple, *after.start(), Side::Left);
    selection.update(*after.end(), Side::Right);
    term.selection = Some(selection);
    assert_eq!(term.selection_to_string().as_deref(), Some(original));
    assert_eq!(
        term.grid()[*after.start()].fg,
        Color::Spec(Rgb {
            r: 20,
            g: 90,
            b: 240
        })
    );
    term.resize(Size { cols: 18, rows: 6 });
    assert!(find(&term, &mut search).start().line.0 < -64);
}
