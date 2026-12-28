use super::*;
#[test]
fn only_password_authentication_can_request_the_saved_secret() {
    assert!(password_prompt("user@host's password: "));
    for prompt in [
        "Password:",
        "Enter passphrase for key '/key':",
        "Verification code:",
        "Are you sure (yes/no/[fingerprint])?",
        "",
    ] {
        assert!(!password_prompt(prompt));
    }
    let stopped = AtomicBool::new(false);
    let mut desk = Desk {
        password: Some(Zeroizing::new(b"fixture-secret".to_vec())),
        prompts: None,
        password_given: false,
        cancelled: false,
    };
    for (confirm, prompt) in [
        (true, "user@host's password:"),
        (false, "Verification code:"),
    ] {
        assert_eq!(desk.answer(confirm, prompt, &stopped).0, UNANSWERED);
    }
    assert_eq!(
        desk.answer(false, "user@host's password:", &stopped).0,
        ANSWERED
    );
    assert_eq!(
        desk.answer(false, "user@host's password:", &stopped).0,
        UNANSWERED
    );
}
#[test]
fn a_typed_password_is_handed_over_once_and_dropped_on_cancel() {
    let prompts = Arc::new(Prompts::new(async_channel::bounded(1).0));
    let answer = |answers: &[Option<&str>]| {
        let mut desk = Desk {
            password: None,
            prompts: Some(prompts.clone()),
            password_given: false,
            cancelled: false,
        };
        let shown = prompts.clone();
        let answers: Vec<_> = answers
            .iter()
            .map(|answer| answer.map(|text| Zeroizing::new(text.to_owned())))
            .collect();
        let count = answers.len();
        let user = thread::spawn(move || {
            for answer in answers {
                let prompt = loop {
                    if let Some(prompt) = shown.current() {
                        break prompt;
                    }
                    thread::sleep(Duration::from_millis(5));
                };
                shown.answer(prompt.id, answer);
            }
        });
        let stopped = AtomicBool::new(false);
        for _ in 0..count {
            desk.answer(false, "ops@host's password:", &stopped);
        }
        user.join().unwrap();
    };
    answer(&[Some("typed")]);
    assert_eq!(prompts.take_password().unwrap().as_str(), "typed");
    assert!(prompts.take_password().is_none());
    answer(&[Some("wrong"), None]);
    assert!(prompts.take_password().is_none());
}
#[test]
fn unowned_socket_peers_are_rejected() {
    let (stream, _) = UnixStream::pair().unwrap();
    assert!(!authorized(&stream, None));
    let pid = std::process::id() as i32;
    let value = info(pid).unwrap();
    assert!(!authorized(
        &stream,
        #[cfg(target_os = "macos")]
        Some((pid, value.pbi_start_tvsec, value.pbi_start_tvusec)),
        #[cfg(target_os = "linux")]
        Some((pid, value.start, 0))
    ));
}
#[test]
fn socket_peer_fixture() {
    let Ok(mode) = std::env::var("RAKIT_TEST_AUTH_MODE") else {
        return;
    };
    let path = PathBuf::from(std::env::var_os("RAKIT_TEST_AUTH_PATH").unwrap());
    if mode == "peer" {
        // The answers expected in turn, `-` for a question left unanswered.
        let expected =
            std::env::var("RAKIT_TEST_AUTH_ANSWERS").unwrap_or_else(|_| "fixture-secret,-".into());
        for expected in expected.split(',') {
            let (status, value) = ask(path.clone(), false, "ops@host's password: ").unwrap();
            if expected == "-" {
                assert_ne!(status, ANSWERED);
            } else {
                assert_eq!(status, ANSWERED);
                assert_eq!(&**value, expected.as_bytes());
            }
        }
    } else {
        let mut begin = [0];
        std::io::stdin().read_exact(&mut begin).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "ssh::askpass::tests::socket_peer_fixture",
                "--test-threads=1",
            ])
            .env("RAKIT_TEST_AUTH_MODE", "peer")
            .status()
            .unwrap();
        assert!(status.success());
    }
}
#[test]
fn private_channel_serves_one_secret_to_the_owned_client_child_and_cleans_up() {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut command = CommandBuilder::new("/usr/bin/ssh");
    let broker = Broker::start(Zeroizing::new(b"fixture-secret".to_vec()), &mut command).unwrap();
    assert!(!format!("{command:?}").contains("fixture-secret"));
    let root = broker.root.clone();
    assert_eq!(
        fs::metadata(&root).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(root.join("auth"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let mut client = Command::new(std::env::current_exe().unwrap());
    client
        .args([
            "--exact",
            "ssh::askpass::tests::socket_peer_fixture",
            "--test-threads=1",
        ])
        .env("RAKIT_TEST_AUTH_MODE", "client")
        .env("RAKIT_TEST_AUTH_PATH", root.join("auth"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        client.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut client = client.spawn().unwrap();
    broker.set_client(client.id()).unwrap();
    client.stdin.take().unwrap().write_all(b"x").unwrap();
    let status = client.wait().unwrap();
    drop(broker);
    assert!(status.success());
    assert!(!root.exists());
}
