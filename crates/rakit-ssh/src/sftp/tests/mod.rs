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
    let path = std::env::temp_dir().join(format!("rakit-sftp-panels-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&path).unwrap();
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
        client: Client::fixture(&path, right_cancel.clone()).unwrap(),
    });
    *state.peer.lock().unwrap() = Some(Remote {
        token: left_token.clone(),
        host,
        client: Client::fixture(&path, left_cancel.clone()).unwrap(),
    });
    *state.connect_cancel.lock().unwrap() = Some(right_cancel.clone());
    *state.peer_cancel.lock().unwrap() = Some(left_cancel.clone());
    assert!(state.remote(Side::Peer, &right_token).is_err());
    assert!(state.remote(Side::Remote, &left_token).is_err());
    assert!(state.remote(Side::Local, &left_token).is_err());
    assert!(state.local(&left_token).is_err());
    state.disconnect(Side::Peer).unwrap();
    assert!(left_cancel.load(Ordering::Acquire));
    assert!(!right_cancel.load(Ordering::Acquire));
    assert!(state.remote(Side::Remote, &right_token).is_ok());
    assert!(state.remote(Side::Peer, &left_token).is_err());
    state.close();
    assert!(right_cancel.load(Ordering::Acquire));
    std::fs::remove_dir_all(path).unwrap();
}
