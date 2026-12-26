use super::*;
use std::{fs, os::unix::fs::PermissionsExt, thread, time::Instant};

#[test]
fn cancelling_staging_stops_its_clean_filter_process() {
    let directory = std::env::temp_dir().join(format!(
        "rakit-git-filter-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&directory).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(directory.clone());
    let cwd = directory.to_str().unwrap();
    let stopped = AtomicBool::new(false);
    run(cwd, &["init", "--quiet"], &stopped).unwrap();
    let script = directory.join(".git/slow-clean.sh");
    let pid_file = directory.join(".git/filter.pid");
    fs::write(
        &script,
        "#!/bin/sh\necho $$ > .git/filter.pid\nexec /bin/sleep 30\n",
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(directory.join(".gitattributes"), "*.slow filter=slow\n").unwrap();
    fs::write(directory.join("file.slow"), "test\n").unwrap();
    run(
        cwd,
        &["config", "filter.slow.clean", "./.git/slow-clean.sh"],
        &stopped,
    )
    .unwrap();
    let pid = thread::scope(|scope| {
        let staging = scope.spawn(|| staging::change(cwd, "file.slow", "untracked", &stopped));
        let deadline = Instant::now() + Duration::from_secs(15);
        let pid = loop {
            if let Ok(marker) = fs::read_to_string(&pid_file)
                && let Some(pid) = marker.strip_suffix('\n')
            {
                break pid.parse::<u32>().ok();
            }
            if staging.is_finished() || Instant::now() >= deadline {
                break None;
            }
            thread::sleep(Duration::from_millis(10));
        };
        stopped.store(true, std::sync::atomic::Ordering::Release);
        let result = staging.join().unwrap();
        assert!(result.is_err());
        pid.unwrap_or_else(|| panic!("clean filter did not start: {result:?}"))
    })
    .to_string();
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        let state = std::process::Command::new("/bin/ps")
            .args(["-o", "stat=", "-p", pid.trim()])
            .output()
            .unwrap();
        if !state.status.success()
            || String::from_utf8_lossy(&state.stdout)
                .trim_start()
                .starts_with('Z')
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "filter outlived the cancelled Git operation"
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        fs::read_to_string(directory.join("file.slow")).unwrap(),
        "test\n"
    );
}
