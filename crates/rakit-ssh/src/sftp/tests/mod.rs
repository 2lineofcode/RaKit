// Ported from RaKit src-tauri/src/ssh/sftp/tests/mod.rs at 3cab6227.
use super::*;

#[derive(Default)]
struct NoCredentials;
impl Credentials for NoCredentials {
    fn get(&self, _: &str) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, &'static str> {
        Ok(None)
    }
    fn set(&self, _: &str, _: &[u8]) -> Result<(), &'static str> {
        Ok(())
    }
    fn remove(&self, _: &str) -> Result<(), &'static str> {
        Ok(())
    }
}
pub(super) fn state() -> Sftp {
    let home = std::env::temp_dir();
    let profile = home.join(format!("rakit-sftp-profile-{}", uuid::Uuid::new_v4()));
    let data = DataDir::new(&home, Some(&profile)).unwrap();
    Sftp::new(data, Arc::new(NoCredentials))
}
#[test]
fn validates_path_and_filename_boundaries() {
    assert!(validate_names(&["a".into(), "a".into()]).is_err());
    for n in ["..", ".", "", "a/b", "bad\nname"] {
        assert!(name(n).is_err());
    }
    assert!(name("a ; $(x) 日本語.md").is_ok());
    assert_eq!(join("/", "a").unwrap(), "/a");
    assert!(path(&"a".repeat(4097)).is_err());
    assert!(local::relative("/a/../b").is_err());
}

#[test]
fn remote_panels_isolate_tokens_and_disconnect_only_the_selected_connection() {
    let fixture = tempfile::tempdir().unwrap();
    let left = fixture.path().join("left");
    let right = fixture.path().join("right");
    std::fs::create_dir(&left).unwrap();
    std::fs::create_dir(&right).unwrap();
    let state = state();
    let right_cancel = Arc::new(AtomicBool::new(false));
    let left_cancel = Arc::new(AtomicBool::new(false));
    let right_token = uuid::Uuid::new_v4().to_string();
    let left_token = uuid::Uuid::new_v4().to_string();
    let host = Host {
        id: 1,
        label: "Fixture".into(),
        address: "unused.invalid".into(),
        username: "".into(),
        port: None,
        credential_ref: None,
    };
    *state.remote.lock().unwrap() = Some(Remote {
        token: right_token.clone(),
        host: host.clone(),
        client: Client::fixture(&right, right_cancel.clone()).unwrap(),
    });
    *state.peer.lock().unwrap() = Some(Remote {
        token: left_token.clone(),
        host,
        client: Client::fixture(&left, left_cancel.clone()).unwrap(),
    });
    *state.connect_cancel.lock().unwrap() = Some(right_cancel.clone());
    *state.peer_cancel.lock().unwrap() = Some(left_cancel.clone());
    assert!(state.remote(Side::Peer, &right_token).is_err());
    assert!(state.remote(Side::Remote, &left_token).is_err());
    assert!(state.remote(Side::Local, &left_token).is_err());
    assert!(state.local(&left_token).is_err());
    let left_path = state.list(Side::Peer, &left_token, ".").unwrap().path;
    let right_path = state.list(Side::Remote, &right_token, ".").unwrap().path;
    state
        .mkdir(Side::Peer, &left_token, &left_path, "original")
        .unwrap();
    state
        .rename(Side::Peer, &left_token, &left_path, "original", "nested")
        .unwrap();
    std::fs::write(left.join("nested/.hidden"), b"keep dotfiles in transfers").unwrap();

    let preview = state
        .preview(TransferInput {
            direction: Side::Local,
            peer: true,
            local_token: left_token.clone(),
            remote_token: right_token.clone(),
            source: left_path.clone(),
            destination: right_path,
            names: vec!["nested".into()],
        })
        .unwrap();
    assert!(preview.relay);
    assert_eq!(preview.items, 2);
    assert_eq!(preview.bytes, 26);

    let same_host = state.preview(TransferInput {
        direction: Side::Local,
        peer: true,
        local_token: left_token.clone(),
        remote_token: right_token.clone(),
        source: left_path.clone(),
        destination: format!("{left_path}/nested"),
        names: vec!["nested".into()],
    });
    assert_eq!(
        same_host.err().as_deref(),
        Some("Choose a destination outside the source.")
    );
    assert!(
        state
            .preview(TransferInput {
                direction: Side::Local,
                peer: true,
                local_token: right_token.clone(),
                remote_token: left_token.clone(),
                source: left_path.clone(),
                destination: left_path.clone(),
                names: vec!["nested".into()],
            })
            .is_err()
    );
    state
        .delete(Side::Peer, &left_token, &left_path, &["nested".into()])
        .unwrap();
    assert!(!left.join("nested").exists());
    state.disconnect(Side::Peer).unwrap();
    assert!(left_cancel.load(Ordering::Acquire));
    assert!(!right_cancel.load(Ordering::Acquire));
    assert!(state.remote(Side::Remote, &right_token).is_ok());
    assert!(state.remote(Side::Peer, &left_token).is_err());
    state.close();
    assert!(right_cancel.load(Ordering::Acquire));
}

#[test]
fn cancelled_connect_returns_before_opening_a_profile_or_client() {
    let state = state();
    let cancel = Arc::new(AtomicBool::new(true));
    assert_eq!(
        state.connect(Side::Peer, 1, cancel).err().as_deref(),
        Some("Transfer cancelled."),
    );
    assert!(state.peer_cancel.lock().unwrap().is_none());
    assert!(state.peer.lock().unwrap().is_none());
}

#[test]
fn close_cancels_both_browsers_before_waiting_for_either_connection() {
    let state = state();
    let peer = Arc::new(AtomicBool::new(false));
    *state.peer_cancel.lock().unwrap() = Some(peer.clone());
    let right_slot = state.remote.lock().unwrap();

    thread::scope(|scope| {
        scope.spawn(|| state.close());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !peer.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
            thread::sleep(std::time::Duration::from_millis(1));
        }
        let cancelled_while_locked = peer.load(Ordering::Acquire);
        drop(right_slot);
        assert!(cancelled_while_locked);
    });
}
