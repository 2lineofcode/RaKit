// Ported from RaKit src-tauri/src/ssh/sftp/tests/transfer_tests.rs at 3cab6227.
use super::*;
use std::time::{Duration, Instant};
#[test]
fn deletion_preflights_and_does_not_follow_links() {
    let p = std::env::temp_dir().join(format!("ne-sftp-delete-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(p.join("a/b")).unwrap();
    std::fs::write(p.join("a/b/file"), "data").unwrap();
    std::os::unix::fs::symlink("/tmp", p.join("a/link")).unwrap();
    let local = Local::new(&p).unwrap();
    let mut fs = Files {
        local: Some(&local),
        remote: None,
    };
    let mut plan = vec![];
    deletion(
        &mut fs,
        "/a",
        &mut plan,
        0,
        Instant::now() + Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(plan.len(), 4);
    assert_eq!(plan.last().unwrap(), &("/a".into(), true));
    for (p, folder) in plan {
        fs.remove(&p, folder).unwrap();
    }
    assert!(local.list("/").unwrap().is_empty());
    std::fs::remove_dir_all(p).unwrap();
}
