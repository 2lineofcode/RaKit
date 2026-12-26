//! Terminal images through the pane's existing OpenSSH subsystem channel.

use super::protocol::Client;
use rakit_terminal::RemoteTarget;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub fn upload_terminal_images(
    target: &RemoteTarget,
    images: Vec<(u8, Vec<u8>)>,
    stop: Arc<AtomicBool>,
) -> Result<Vec<PathBuf>, String> {
    if stop.load(Ordering::Acquire) {
        return Err("SSH image upload cancelled.".into());
    }
    let images = target.prepare_attachment_images(images)?;
    let dir = format!("/tmp/rakit-images-{}", uuid::Uuid::new_v4());
    let paths = upload(
        &dir,
        &images,
        |cancel, deadline| Client::connect_mux(target.sftp_command()?, cancel, deadline),
        || target.is_current(),
        stop,
    )?;
    Ok(paths.into_iter().map(PathBuf::from).collect())
}

fn upload(
    dir: &str,
    images: &[(&str, Vec<u8>)],
    connect: impl Fn(Arc<AtomicBool>, Instant) -> Result<Client, String>,
    current: impl Fn() -> bool,
    stop: Arc<AtomicBool>,
) -> Result<Vec<String>, String> {
    const CHUNK: usize = 8 * 32768;
    let deadline = Instant::now() + Duration::from_secs(60);
    let check = || -> Result<(), String> {
        if stop.load(Ordering::Acquire) || !current() || Instant::now() >= deadline {
            return Err("SSH image upload cancelled.".into());
        }
        Ok(())
    };
    check()?;
    let mut client = connect(stop.clone(), deadline)?;
    check()?;
    client.mkdir(dir)?;
    let mut paths = Vec::with_capacity(images.len());
    let result = (|| -> Result<(), String> {
        for (index, (extension, bytes)) in images.iter().enumerate() {
            check()?;
            let path = format!("{dir}/image-{}.{extension}", index + 1);
            let handle = client.open(&path, true);
            paths.push(path);
            let handle = handle?;
            for (index, bytes) in bytes.chunks(CHUNK).enumerate() {
                check()?;
                client.write_batch(&handle, (index * CHUNK) as u64, bytes)?;
            }
            client.close_handle(&handle)?;
        }
        check()
    })();
    if let Err(error) = result {
        // Reopen through the same master so cleanup can run after a cancelled request.
        drop(client);
        if let Ok(mut cleanup) = connect(Arc::default(), Instant::now() + Duration::from_secs(3)) {
            for path in &paths {
                let _ = cleanup.remove(path, false);
            }
            let _ = cleanup.remove(dir, true);
        }
        return Err(error);
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn attachment_round_trips_and_cancelled_batch_cleans_its_partial_files() {
        let tmp = tempfile::tempdir().unwrap();
        let connect = |cancel, _| Client::fixture(tmp.path(), cancel);
        let dir = tmp.path().join("complete");
        let images = [("png", vec![7; 300_000]), ("jpg", vec![2; 77])];
        let paths = upload(
            dir.to_str().unwrap(),
            &images,
            connect,
            || true,
            Arc::default(),
        )
        .unwrap();
        assert_eq!(paths.len(), images.len());
        for (path, (_, bytes)) in paths.iter().zip(&images) {
            assert_eq!(std::fs::read(path).unwrap(), *bytes);
        }
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&paths[0]).unwrap().permissions().mode() & 0o777,
            0o600
        );

        let dir = tmp.path().join("cancelled");
        let checks = Cell::new(0);
        let current = || {
            checks.set(checks.get() + 1);
            checks.get() < 5
        };
        assert!(
            upload(
                dir.to_str().unwrap(),
                &images,
                connect,
                current,
                Arc::default()
            )
            .is_err()
        );
        assert!(!dir.exists());
    }
}
