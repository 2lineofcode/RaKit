use super::*;

use std::sync::atomic::Ordering;

#[test]
fn cancelled_local_commit_action_terminates_its_signing_process_group() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    let repo = Repo::new();
    let base = repo.commit("base");
    let one = repo.commit("one");
    let two = repo.commit("two");
    let stop = Arc::new(AtomicBool::new(false));
    let hook = repo.path().join(".git/fake-gpg");
    fs::write(
        &hook,
        "#!/bin/sh\nprintf '%s' \"$$\" >hook.pid\nexec /bin/sleep 30\n",
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
    run(
        repo.cwd(),
        &["config", "gpg.program", hook.to_str().unwrap()],
        &stop,
    )
    .unwrap();
    run(repo.cwd(), &["config", "commit.gpgsign", "true"], &stop).unwrap();
    run(repo.cwd(), &["config", "user.signingkey", "fixture"], &stop).unwrap();
    let mut request = repo.request("squash", &[two.clone(), one]).unwrap();
    request.message = "edited".into();
    let cwd = repo.cwd().to_owned();
    let cancelled = stop.clone();
    let task = std::thread::spawn(move || {
        local(
            &cwd,
            &request.payload().unwrap(),
            &request.message,
            &cancelled,
        )
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let pid = loop {
        if let Some(pid) = fs::read_to_string(repo.path().join("hook.pid"))
            .ok()
            .and_then(|text| text.parse::<i32>().ok())
        {
            break Some(pid);
        }
        if task.is_finished() || Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    stop.store(true, Ordering::Release);
    assert!(task.join().unwrap().is_err());
    let pid = pid.expect("signing hook did not start");
    let deadline = Instant::now() + Duration::from_secs(2);
    while unsafe { libc::kill(pid, 0) } == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        unsafe { libc::kill(pid, 0) },
        -1,
        "hook must not survive cancellation"
    );
    stop.store(false, Ordering::Release);
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim(),
        two
    );
    assert_ne!(base, two);
}
