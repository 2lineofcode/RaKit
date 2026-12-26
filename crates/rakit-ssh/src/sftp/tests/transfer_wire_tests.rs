// Ported from RaKit src-tauri/src/ssh/sftp/tests/transfer_wire_tests.rs at 3cab6227.
use super::*;
struct Fixture(std::path::PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn real_local_subsystem_roundtrip_folder_merge_atomic_overwrite_and_cancel() {
    let fixture =
        Fixture(std::env::temp_dir().join(format!("ne-sftp-wire-{}", uuid::Uuid::new_v4())));
    let local_path = fixture.0.join("local");
    let remote_path = fixture.0.join("remote");
    std::fs::create_dir_all(local_path.join("nested/deep")).unwrap();
    std::fs::create_dir_all(&remote_path).unwrap();
    let bytes = vec![b'x'; 100_001];
    let filename = "α ; $(x).md";
    std::fs::write(local_path.join("nested/deep").join(filename), &bytes).unwrap();
    std::fs::write(local_path.join("empty"), []).unwrap();
    let local = Local::new(&local_path).unwrap();
    let host = Host {
        id: 1,
        label: "Fixture".into(),
        address: "unused.invalid".into(),
        username: "".into(),
        port: None,
        credential_ref: None,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let mut client = Client::fixture(&remote_path, cancel.clone()).unwrap();
    let remote_dir = client.realpath(".").unwrap();
    let plan = prepare(
        Left::Local(local.copy().unwrap()),
        &mut Clients {
            remote: &mut client,
            peer: None,
        },
        host.clone(),
        Side::Local,
        "/",
        &remote_dir,
        &["nested".into(), "empty".into()],
    )
    .unwrap();
    assert_eq!(plan.total, bytes.len() as u64);
    assert_eq!(plan.conflicts, 0);
    let mut progress = 0;
    run_client(&plan, client, cancel.clone(), false, |n| progress = n).unwrap();
    assert_eq!(progress, bytes.len() as u64);
    let retry = plan.retry(plan.steps.len() - 1).unwrap();
    assert_eq!(retry.preview().items, 1);
    assert_eq!(retry.preview().bytes, 0);
    assert_eq!(retry.steps[0].source, "/empty");
    assert_eq!(
        std::fs::read(remote_path.join("nested/deep").join(filename)).unwrap(),
        bytes
    );
    assert!(remote_path.join("empty").is_file());
    let mut client = Client::fixture(&remote_path, cancel.clone()).unwrap();
    let plan = prepare(
        Left::Local(local.copy().unwrap()),
        &mut Clients {
            remote: &mut client,
            peer: None,
        },
        host.clone(),
        Side::Local,
        "/",
        &remote_dir,
        &["empty".into()],
    )
    .unwrap();
    assert_eq!(plan.conflicts, 1);
    assert!(run_client(&plan, client, cancel.clone(), false, |_| {}).is_err());
    std::fs::write(local_path.join("empty"), "replacement").unwrap();
    let mut client = Client::fixture(&remote_path, cancel.clone()).unwrap();
    let plan = prepare(
        Left::Local(local.copy().unwrap()),
        &mut Clients {
            remote: &mut client,
            peer: None,
        },
        host.clone(),
        Side::Local,
        "/",
        &remote_dir,
        &["empty".into()],
    )
    .unwrap();
    run_client(&plan, client, cancel.clone(), true, |_| {}).unwrap();
    assert_eq!(
        std::fs::read_to_string(remote_path.join("empty")).unwrap(),
        "replacement"
    );
    local.mkdir("/download").unwrap();
    let mut client = Client::fixture(&remote_path, cancel.clone()).unwrap();
    let plan = prepare(
        Left::Local(local.copy().unwrap()),
        &mut Clients {
            remote: &mut client,
            peer: None,
        },
        host,
        Side::Remote,
        &remote_dir,
        "/download",
        &["nested".into(), "empty".into()],
    )
    .unwrap();
    run_client(&plan, client, cancel.clone(), false, |_| {}).unwrap();
    assert_eq!(
        std::fs::read(local_path.join("download/nested/deep").join(filename)).unwrap(),
        bytes
    );
    assert_eq!(
        std::fs::read_to_string(local_path.join("download/empty")).unwrap(),
        "replacement"
    );
    let client = Client::fixture(&remote_path, cancel.clone()).unwrap();
    cancel.store(true, Ordering::Release);
    assert!(run_client(&plan, client, cancel, true, |_| {}).is_err());
    assert!(
        std::fs::read_dir(&remote_path).unwrap().all(|p| !p
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".part"))
    );
}

#[test]
fn remote_relay_streams_both_directions_and_preserves_overwrite_and_source_guards() {
    let fixture =
        Fixture(std::env::temp_dir().join(format!("rakit-sftp-relay-{}", uuid::Uuid::new_v4())));
    let left_path = fixture.0.join("left");
    let right_path = fixture.0.join("right");
    std::fs::create_dir_all(left_path.join("nested")).unwrap();
    std::fs::create_dir_all(&right_path).unwrap();
    let bytes = vec![42u8; 3 * 8 * 32768 + 7];
    std::fs::write(left_path.join("nested/α ; $(literal).txt"), &bytes).unwrap();
    std::fs::write(left_path.join("empty"), []).unwrap();
    let host = Host {
        id: 1,
        label: "Left".into(),
        address: "unused.invalid".into(),
        username: "".into(),
        port: None,
        credential_ref: None,
    };
    let right_host = Host {
        id: 2,
        label: "Right".into(),
        ..host.clone()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let mut left = Client::fixture(&left_path, cancel.clone()).unwrap();
    let mut right = Client::fixture(&right_path, cancel.clone()).unwrap();
    let src = left.realpath(".").unwrap();
    let dst = right.realpath(".").unwrap();
    let plan = prepare(
        Left::Remote(host.clone()),
        &mut Clients {
            remote: &mut right,
            peer: Some(&mut left),
        },
        right_host.clone(),
        Side::Local,
        &src,
        &dst,
        &["nested".into(), "empty".into()],
    )
    .unwrap();
    assert!(plan.preview().relay);
    assert_eq!(plan.total, bytes.len() as u64);
    let mut offsets = vec![];
    run_clients(&plan, right, Some(left), cancel.clone(), false, |n, _| {
        offsets.push(n)
    })
    .unwrap();
    assert_eq!(
        std::fs::read(right_path.join("nested/α ; $(literal).txt")).unwrap(),
        bytes
    );
    assert_eq!(
        std::fs::read(right_path.join("empty")).unwrap(),
        Vec::<u8>::new()
    );
    assert_eq!(offsets.last(), Some(&(bytes.len() as u64)));
    assert!(
        offsets
            .windows(2)
            .all(|pair| pair[1] >= pair[0] && pair[1] - pair[0] <= 8 * 32768)
    );
    // Right-to-left uses the same source validation and explicit overwrite consent.
    std::fs::write(left_path.join("empty"), "keep original").unwrap();
    let mut left = Client::fixture(&left_path, cancel.clone()).unwrap();
    let mut right = Client::fixture(&right_path, cancel.clone()).unwrap();
    let plan = prepare(
        Left::Remote(host.clone()),
        &mut Clients {
            remote: &mut right,
            peer: Some(&mut left),
        },
        right_host.clone(),
        Side::Remote,
        &dst,
        &src,
        &["empty".into()],
    )
    .unwrap();
    assert_eq!(plan.conflicts, 1);
    assert!(run_clients(&plan, right, Some(left), cancel.clone(), false, |_, _| {}).is_err());
    assert_eq!(
        std::fs::read(left_path.join("empty")).unwrap(),
        b"keep original"
    );
    let retry = plan.retry(0).unwrap();
    assert!(retry.preview().relay);
    assert_ne!(retry.id, plan.id);
    run_clients(
        &retry,
        Client::fixture(&right_path, cancel.clone()).unwrap(),
        Some(Client::fixture(&left_path, cancel.clone()).unwrap()),
        cancel.clone(),
        true,
        |_, _| {},
    )
    .unwrap();
    assert_eq!(
        std::fs::read(left_path.join("empty")).unwrap(),
        Vec::<u8>::new()
    );
    let mut left = Client::fixture(&left_path, cancel.clone()).unwrap();
    let mut right = Client::fixture(&right_path, cancel.clone()).unwrap();
    let plan = prepare(
        Left::Remote(host),
        &mut Clients {
            remote: &mut right,
            peer: Some(&mut left),
        },
        right_host,
        Side::Local,
        &src,
        &dst,
        &["empty".into()],
    )
    .unwrap();
    std::fs::write(left_path.join("empty"), "changed after preview").unwrap();
    assert!(
        run_clients(&plan, right, Some(left), cancel, true, |_, _| {})
            .unwrap_err()
            .contains("Source changed")
    );
    assert_eq!(
        std::fs::read(right_path.join("empty")).unwrap(),
        Vec::<u8>::new()
    );
}

#[test]
fn remote_relay_cancellation_preserves_the_existing_destination() {
    let fixture =
        Fixture(std::env::temp_dir().join(format!("rakit-sftp-cancel-{}", uuid::Uuid::new_v4())));
    let left_path = fixture.0.join("left");
    let right_path = fixture.0.join("right");
    std::fs::create_dir_all(&left_path).unwrap();
    std::fs::create_dir_all(&right_path).unwrap();
    std::fs::write(left_path.join("file"), vec![7u8; 100_000]).unwrap();
    std::fs::write(right_path.join("file"), b"keep destination").unwrap();
    let host = Host {
        id: 1,
        label: "Fixture".into(),
        address: "unused.invalid".into(),
        username: "".into(),
        port: None,
        credential_ref: None,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let mut left = Client::fixture(&left_path, cancel.clone()).unwrap();
    let mut right = Client::fixture(&right_path, cancel.clone()).unwrap();
    let src = left.realpath(".").unwrap();
    let dst = right.realpath(".").unwrap();
    let plan = prepare(
        Left::Remote(host.clone()),
        &mut Clients {
            remote: &mut right,
            peer: Some(&mut left),
        },
        host,
        Side::Local,
        &src,
        &dst,
        &["file".into()],
    )
    .unwrap();
    assert!(
        run_clients_with_cleanup(
            &plan,
            right,
            Some(left),
            cancel.clone(),
            true,
            |_, _| {
                assert!(std::fs::read_dir(&right_path).unwrap().any(|entry| {
                    entry
                        .unwrap()
                        .path()
                        .extension()
                        .is_some_and(|ext| ext == "part")
                }));
                cancel.store(true, Ordering::Release);
            },
            |host, path| {
                assert_eq!(host.id, plan.host.id);
                let mut client = Client::fixture(&right_path, Arc::default()).unwrap();
                assert!(remove_partial(&mut client, path));
            },
        )
        .is_err()
    );
    assert!(std::fs::read_dir(&right_path).unwrap().all(|entry| {
        entry
            .unwrap()
            .path()
            .extension()
            .is_none_or(|ext| ext != "part")
    }));
    assert_eq!(
        std::fs::read(right_path.join("file")).unwrap(),
        b"keep destination"
    );
}

#[test]
fn same_size_and_mtime_destination_rewrite_during_transfer_is_preserved() {
    let fixture = tempfile::tempdir().unwrap();
    let local_path = fixture.path().join("local");
    let remote_path = fixture.path().join("remote");
    std::fs::create_dir(&local_path).unwrap();
    std::fs::create_dir(&remote_path).unwrap();
    let host = Host {
        id: 1,
        label: "Fixture".into(),
        address: "unused.invalid".into(),
        username: "".into(),
        port: None,
        credential_ref: None,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    for (side, destination) in [(Side::Local, &remote_path), (Side::Remote, &local_path)] {
        std::fs::write(local_path.join("file"), b"old").unwrap();
        std::fs::write(remote_path.join("file"), b"old").unwrap();
        let mut client = Client::fixture(&remote_path, cancel.clone()).unwrap();
        let remote = client.realpath(".").unwrap();
        let (src, dst) = if side == Side::Local {
            ("/", remote.as_str())
        } else {
            (remote.as_str(), "/")
        };
        let plan = prepare(
            Left::Local(Local::new(&local_path).unwrap()),
            &mut Clients {
                remote: &mut client,
                peer: None,
            },
            host.clone(),
            side,
            src,
            dst,
            &["file".into()],
        )
        .unwrap();
        let modified = std::fs::metadata(destination.join("file"))
            .unwrap()
            .modified()
            .unwrap();
        let mut rewritten = false;
        let error = run_client(&plan, client, cancel.clone(), true, |_| {
            if !rewritten {
                let path = destination.join("file");
                std::fs::write(&path, b"new").unwrap();
                std::fs::File::options()
                    .write(true)
                    .open(path)
                    .unwrap()
                    .set_times(std::fs::FileTimes::new().set_modified(modified))
                    .unwrap();
                rewritten = true;
            }
        })
        .unwrap_err();
        assert!(error.contains("Destination changed"), "{error}");
        assert!(rewritten);
        assert_eq!(std::fs::read(destination.join("file")).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(destination).unwrap().count(), 1);
    }
}
