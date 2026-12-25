// Ported from RaKit src-tauri/src/ssh/sftp/tests/local_tests.rs at 3cab6227.
use super::*;
use crate::sftp::{Root, tests::state};
#[test]
fn rooted_file_operations_never_follow_symlinks() {
    let base = std::env::temp_dir().join(format!("ne-sftp-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&base).unwrap();
    let root = Local::new(&base).unwrap();
    root.mkdir("/a").unwrap();
    std::fs::write(base.join("keep"), "original").unwrap();
    std::os::unix::fs::symlink("/tmp", base.join("escape")).unwrap();
    std::os::unix::fs::symlink("keep", base.join("link")).unwrap();
    assert!(root.dir("/escape").is_err());
    assert!(root.open("/link").is_err());
    assert!(root.temp("/../outside").is_err());
    assert!(root.rename("/keep", "/link", false).is_err());
    assert_eq!(
        std::fs::read_to_string(base.join("keep")).unwrap(),
        "original"
    );
    assert_eq!(root.list("/").unwrap().len(), 4);
    assert_eq!(root.list("/").unwrap().len(), 4);
    root.temp("/a/temp").unwrap();
    root.rename("/a/temp", "/a/done", false).unwrap();
    root.remove("/a/done", false).unwrap();
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn default_local_selects_home_once_without_replacing_a_selected_root() {
    let base = std::env::temp_dir().join(format!("rakit-sftp-home-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&base).unwrap();
    std::fs::write(base.join("fixture.txt"), "kept").unwrap();
    let state = state();
    let directory = state.default_local(&base).unwrap();
    assert_eq!(
        directory.label,
        base.canonicalize().unwrap().to_string_lossy()
    );
    assert_eq!(directory.path, "/");
    assert_eq!(directory.entries.len(), 1);
    assert_eq!(
        state.default_local(&base.join("missing")).unwrap().token,
        directory.token
    );
    assert!(
        state
            .local(&directory.token)
            .unwrap()
            .open("/fixture.txt")
            .is_ok()
    );
    let manual = Root {
        token: uuid::Uuid::new_v4().to_string(),
        local: Local::new(&base).unwrap(),
    };
    let token = manual.token.clone();
    *state.local.lock().unwrap() = Some(manual);
    assert_eq!(
        state.default_local(&base.join("missing")).unwrap().token,
        token
    );
    assert!(state.local(&directory.token).is_err());
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn failed_default_local_keeps_root_unselected() {
    let state = state();
    let missing = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    assert!(state.default_local(&missing).is_err());
    assert!(state.local.lock().unwrap().is_none());
}
