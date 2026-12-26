// Ported from RaKit src-tauri/src/ssh/sftp/tests/transfer_queue_tests.rs at 3cab6227.
use super::*;
#[test]
fn queue_cancel_retry_and_capacity_preserve_staged_data_without_opening_connections() {
    let path = std::env::temp_dir().join(format!("ne-sftp-queue-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&path).unwrap();
    let plan = Arc::new(Plan {
        id: uuid::Uuid::new_v4().to_string(),
        left: Left::Local(Local::new(&path).unwrap()),
        host: Host {
            id: 1,
            label: "Fixture".into(),
            address: "never-contact.invalid".into(),
            username: "".into(),
            port: None,
            credential_ref: None,
        },
        side: Side::Local,
        steps: vec![],
        total: 0,
        conflicts: 0,
        memory: 0,
    });
    let state = Arc::new(crate::sftp::tests::state());
    state.jobs.lock().unwrap().push(Job {
        progress: Progress {
            id: plan.id.clone(),
            name: "Fixture".into(),
            host: "Fixture".into(),
            upload: true,
            relay: false,
            status: "queued".into(),
            bytes: 0,
            total: 0,
            error: None,
        },
        plan: plan.clone(),
        cancel: Arc::new(AtomicBool::new(false)),
        replace: false,
        completed: 0,
    });
    state.cancel(&plan.id).unwrap();
    assert_eq!(state.jobs.lock().unwrap()[0].progress.status, "cancelled");
    let preview = state.retry(&plan.id).unwrap();
    assert_ne!(preview.id, plan.id);
    {
        let mut pending = state.pending.lock().unwrap();
        pending.as_mut().unwrap().conflicts = 1;
    }
    assert_eq!(
        state.enqueue(&preview.id, false).unwrap_err(),
        "Confirm replacing existing files first."
    );
    assert_eq!(state.jobs().unwrap().len(), 1);
    assert!(state.worker.lock().unwrap().is_none());
    state.pending.lock().unwrap().as_mut().unwrap().conflicts = 0;
    for _ in 1..100 {
        state.jobs.lock().unwrap().push(Job {
            progress: Progress {
                id: uuid::Uuid::new_v4().to_string(),
                name: "Fixture".into(),
                host: "Fixture".into(),
                upload: true,
                relay: false,
                status: "completed".into(),
                bytes: 0,
                total: 0,
                error: None,
            },
            plan: plan.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
            replace: false,
            completed: 0,
        });
    }
    assert!(state.enqueue(&preview.id, false).is_err());
    assert_eq!(
        state.pending.lock().unwrap().as_ref().unwrap().id,
        preview.id
    );
    assert!(state.worker.lock().unwrap().is_none());
    let completed_id = state.jobs.lock().unwrap()[1].progress.id.clone();
    assert!(state.clear(&plan.id).is_err());
    state.clear(&completed_id).unwrap();
    assert_eq!(state.jobs.lock().unwrap().len(), 99);
    assert_eq!(state.jobs.lock().unwrap()[0].progress.status, "cancelled");
    state.clear(&completed_id).unwrap();
    for status in ["failed", "running", "queued"] {
        state.jobs.lock().unwrap()[0].progress.status = status.into();
        assert!(state.clear(&plan.id).is_err());
        assert_eq!(state.jobs.lock().unwrap().len(), 99);
    }
    state.jobs.lock().unwrap()[0].progress.status = "cancelled".into();
    state.clear("").unwrap();
    assert!(state.jobs.lock().unwrap().is_empty());
    state.close();
    assert!(state.pending.lock().unwrap().is_none());
    std::fs::remove_dir_all(path).unwrap();
}
