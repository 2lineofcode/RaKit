use super::*;
#[test]
fn only_password_authentication_can_request_the_saved_secret() {
    assert!(password_prompt("user@host's password: ", None));
    for prompt in [
        "Password:",
        "Enter passphrase for key '/key':",
        "Verification code:",
        "Are you sure (yes/no/[fingerprint])?",
        "",
    ] {
        assert!(!password_prompt(prompt, None));
    }
    assert!(!password_prompt("user@host's password:", Some("confirm")));
    assert!(!password_prompt("user@host's password:", Some("none")));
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
        assert_eq!(&**stored_password(path.clone()).unwrap(), b"fixture-secret");
        assert!(stored_password(path).is_none());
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
