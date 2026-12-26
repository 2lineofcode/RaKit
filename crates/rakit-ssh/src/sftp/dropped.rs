//! Files and folders dropped on a remote Explorer folder. Nothing existing is replaced.

use super::{join, protocol::Client};
use rakit_terminal::RemoteTarget;
use std::{
    fs,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const LIMIT: usize = 10_000;
const CANCELLED: &str = "Upload cancelled. Check the folder before trying again.";
const UNREADABLE: &str = "Dropped file is unavailable.";

/// Copy `sources` into `folder` over the pane's connection. Symlinks are left out.
/// Blocks; the upload outlives prompt changes but not the connection or `stop`.
pub fn upload_dropped(
    target: &RemoteTarget,
    folder: &str,
    sources: &[PathBuf],
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    if !target.idle() {
        return Err("Wait for the SSH shell to return to its prompt.".into());
    }
    let inside = Path::new(folder);
    if !inside.starts_with(target.cwd())
        || inside
            .components()
            .any(|part| part == std::path::Component::ParentDir)
    {
        return Err("Invalid Explorer path.".into());
    }
    upload(
        folder,
        sources,
        |cancel, deadline| Client::connect_mux(target.sftp_command()?, cancel, deadline),
        stop,
    )
}

struct Item {
    from: PathBuf,
    to: String,
    folder: bool,
}

/// Everything to create, folders before their contents.
fn plan(folder: &str, sources: &[PathBuf], stop: &AtomicBool) -> Result<Vec<Item>, String> {
    let text = |path: &Path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
            .ok_or("Invalid dropped path.")
    };
    let mut queue = Vec::new();
    // Two sources with one name would fail halfway through.
    let mut names = std::collections::HashSet::new();
    for source in sources {
        let name = text(source)?;
        if !names.insert(name.clone()) {
            return Err(format!("{name} was dropped twice."));
        }
        queue.push((source.clone(), join(folder, &name)?));
    }
    let mut items = Vec::new();
    while let Some((from, to)) = queue.pop() {
        if stop.load(Ordering::Acquire) {
            return Err(CANCELLED.into());
        }
        if items.len() >= LIMIT {
            return Err("Too many files to copy at once.".into());
        }
        let kind = fs::symlink_metadata(&from)
            .map_err(|_| UNREADABLE)?
            .file_type();
        if kind.is_dir() {
            for entry in fs::read_dir(&from).map_err(|_| UNREADABLE)? {
                let path = entry.map_err(|_| UNREADABLE)?.path();
                let child = join(&to, &text(&path)?)?;
                if items.len() + queue.len() >= LIMIT {
                    return Err("Too many files to copy at once.".into());
                }
                queue.push((path, child));
            }
        } else if !kind.is_file() {
            continue;
        }
        items.push(Item {
            from,
            to,
            folder: kind.is_dir(),
        });
    }
    if items.is_empty() {
        return Err("Symlinks and special files are not copied.".into());
    }
    Ok(items)
}

fn upload(
    folder: &str,
    sources: &[PathBuf],
    connect: impl Fn(Arc<AtomicBool>, Instant) -> Result<Client, String>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    const CHUNK: usize = 8 * 32768;
    let items = plan(folder, sources, &stop)?;
    let deadline = Instant::now() + Duration::from_secs(600);
    let mut client = connect(stop.clone(), deadline)?;
    // Refuse the whole drop before anything is written.
    for source in sources {
        let name = source
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("Invalid dropped path.")?;
        if client.stat(&join(folder, name)?)?.is_some() {
            return Err(format!("{name} already exists in that folder."));
        }
    }
    let mut buffer = vec![0; CHUNK];
    for item in items {
        if stop.load(Ordering::Acquire) || Instant::now() >= deadline {
            return Err(CANCELLED.into());
        }
        if item.folder {
            client.mkdir(&item.to)?;
            continue;
        }
        // A file swapped for a link or a pipe since the scan is not followed or waited on.
        let mut file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&item.from)
            .map_err(|_| UNREADABLE)?;
        // Exclusive creation: a file that appeared meanwhile is never truncated.
        let handle = client.open(&item.to, true)?;
        let sent = (|| -> Result<(), String> {
            let mut offset = 0;
            loop {
                if stop.load(Ordering::Acquire) {
                    return Err(CANCELLED.into());
                }
                let read = file.read(&mut buffer).map_err(|_| UNREADABLE)?;
                if read == 0 {
                    return client.close_handle(&handle);
                }
                client.write_batch(&handle, offset, &buffer[..read])?;
                offset += read as u64;
            }
        })();
        if let Err(error) = sent {
            // Remove only the partial file, on a fresh client in case this one broke.
            drop(client);
            if let Ok(mut cleanup) =
                connect(Arc::default(), Instant::now() + Duration::from_secs(3))
            {
                let _ = cleanup.remove(&item.to, false);
            }
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_a_tree_and_never_replaces() {
        let tmp = tempfile::tempdir().unwrap();
        let connect = |cancel, _| Client::fixture(tmp.path(), cancel);
        let source = tmp.path().join("source");
        let inner = source.join("inner");
        fs::create_dir_all(&inner).unwrap();
        fs::write(inner.join("big"), vec![3; 300_000]).unwrap();
        std::os::unix::fs::symlink("/etc/hosts", source.join("link")).unwrap();
        let destination = tmp.path().join("destination");
        fs::create_dir(&destination).unwrap();
        let folder = destination.to_str().unwrap();
        let sources = [source];

        upload(folder, &sources, connect, Arc::default()).unwrap();
        let copied = destination.join("source");
        assert_eq!(
            fs::read(copied.join("inner/big")).unwrap(),
            vec![3; 300_000]
        );
        assert!(fs::symlink_metadata(copied.join("link")).is_err());

        fs::write(copied.join("inner/big"), "kept").unwrap();
        let error = upload(folder, &sources, connect, Arc::default()).unwrap_err();
        assert!(error.contains("already exists"));
        assert_eq!(fs::read(copied.join("inner/big")).unwrap(), b"kept");

        // Refused before anything is written.
        let twice = [sources[0].join("inner"), copied.join("inner")];
        let error = upload(folder, &twice, connect, Arc::default()).unwrap_err();
        assert!(error.contains("twice"));
        assert!(!destination.join("inner").exists());
        let link = [sources[0].join("link")];
        assert!(upload(folder, &link, connect, Arc::default()).is_err());
    }
}
