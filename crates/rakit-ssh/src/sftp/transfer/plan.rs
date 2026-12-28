//! Ported from RaKit src-tauri/src/ssh/sftp/transfer/plan.rs at 3cab6227.
use super::super::Preview;
use super::{Client, Entry, Host, Local, Side, join};
use sha2::{Digest, Sha256};
use std::time::Duration;
use std::time::Instant;

pub struct Files<'a> {
    pub local: Option<&'a Local>,
    pub remote: Option<&'a mut Client>,
}

impl Files<'_> {
    pub(super) fn version(
        &mut self,
        path: &str,
        entry: Entry,
        deadline: Instant,
    ) -> Result<FileVersion, String> {
        let digest = match self.remote.as_mut() {
            Some(client) => Some(remote_digest(client, path, entry.size, deadline)?),
            // Linux can reuse the same ctime tick for two writes of equal size.
            #[cfg(target_os = "linux")]
            None => {
                use std::io::Read;
                let mut file = self.local.unwrap().open(path)?;
                let mut remaining = entry.size.ok_or("Destination size cannot be verified.")?;
                let mut digest = Sha256::new();
                let mut buffer = [0; 65536];
                loop {
                    if Instant::now() >= deadline {
                        return Err("Destination verification timed out.".into());
                    }
                    let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
                    if n == 0 && remaining == 0 {
                        break;
                    }
                    if n == 0 || n as u64 > remaining {
                        return Err("Destination changed during transfer. Try again.".into());
                    }
                    remaining -= n as u64;
                    digest.update(&buffer[..n]);
                }
                Some(digest.finalize().into())
            }
            #[cfg(not(target_os = "linux"))]
            None => None,
        };
        Ok(FileVersion { entry, digest })
    }
    pub fn stat(&mut self, p: &str) -> Result<Option<Entry>, String> {
        if let Some(l) = self.local {
            l.stat(p)
        } else {
            self.remote.as_mut().unwrap().stat(p)
        }
    }
    pub fn list(&mut self, p: &str) -> Result<Vec<Entry>, String> {
        if let Some(l) = self.local {
            l.list(p)
        } else {
            self.remote.as_mut().unwrap().list(p)
        }
    }
    pub fn mkdir(&mut self, p: &str) -> Result<(), String> {
        if let Some(l) = self.local {
            l.mkdir(p)
        } else {
            self.remote.as_mut().unwrap().mkdir(p)
        }
    }
    pub fn remove(&mut self, p: &str, folder: bool) -> Result<(), String> {
        if let Some(l) = self.local {
            l.remove(p, folder)
        } else {
            self.remote.as_mut().unwrap().remove(p, folder)
        }
    }
    pub fn rename(&mut self, a: &str, b: &str, replace: bool) -> Result<(), String> {
        if let Some(l) = self.local {
            l.rename(a, b, replace)
        } else {
            self.remote.as_mut().unwrap().rename(a, b, replace)
        }
    }
}

pub fn deletion(
    fs: &mut Files<'_>,
    p: &str,
    out: &mut Vec<(String, bool)>,
    depth: usize,
    deadline: Instant,
) -> Result<(), String> {
    if depth > 32 || out.len() >= 10_000 || Instant::now() > deadline {
        return Err("Operation is too large (10,000 items or 32 levels maximum).".into());
    }
    let entry = fs.stat(p)?.ok_or("File or folder not found.")?;
    if entry.kind == "folder" {
        for e in fs.list(p)? {
            deletion(fs, &join(p, &e.name)?, out, depth + 1, deadline)?;
        }
    }
    if out.len() >= 10_000 {
        return Err("Operation is too large (10,000 items or 32 levels maximum).".into());
    }
    out.push((p.into(), entry.kind == "folder"));
    Ok(())
}

#[derive(Clone)]
pub(super) struct FileVersion {
    pub(super) entry: Entry,
    pub(super) digest: Option<[u8; 32]>,
}

fn remote_digest(
    client: &mut Client,
    path: &str,
    size: Option<u64>,
    deadline: Instant,
) -> Result<[u8; 32], String> {
    let size = size
        .filter(|&size| size <= 1_099_511_627_776)
        .ok_or("Destination size cannot be verified.")?;
    let handle = client.open(path, false)?;
    let result: Result<[u8; 32], String> = (|| {
        let mut digest = Sha256::new();
        let mut offset = 0;
        loop {
            if Instant::now() >= deadline {
                return Err("Destination verification timed out.".into());
            }
            let Some(bytes) = client.read_batch(&handle, offset, size - offset)? else {
                break;
            };
            offset += bytes.len() as u64;
            if offset > size {
                return Err("Destination changed during transfer. Try again.".into());
            }
            digest.update(&bytes);
        }
        if offset != size {
            return Err("Destination changed during transfer. Try again.".into());
        }
        Ok(digest.finalize().into())
    })();
    let closed = client.close_handle(&handle);
    let digest = result?;
    closed?;
    Ok(digest)
}

#[derive(Clone)]
pub(super) struct Step {
    pub(super) source: String,
    pub(super) destination: String,
    pub(super) entry: Entry,
    pub(super) target: Option<FileVersion>,
}

pub enum Left {
    Local(Local),
    Remote(Host),
}
impl Left {
    fn copy(&self) -> Result<Self, String> {
        Ok(match self {
            Self::Local(local) => Self::Local(local.copy()?),
            Self::Remote(host) => Self::Remote(host.clone()),
        })
    }
}
pub struct Clients<'a> {
    pub remote: &'a mut Client,
    pub peer: Option<&'a mut Client>,
}

pub struct Plan {
    pub id: String,
    pub(super) left: Left,
    pub(super) host: Host,
    pub(super) side: Side,
    pub(super) steps: Vec<Step>,
    pub(super) total: u64,
    pub(super) conflicts: usize,
    pub(super) memory: usize,
}

impl Plan {
    pub fn preview(&self) -> Preview {
        Preview {
            id: self.id.clone(),
            items: self.steps.len(),
            bytes: self.total,
            conflicts: self.conflicts,
            upload: self.side == Side::Local,
            relay: matches!(self.left, Left::Remote(_)),
        }
    }
    pub(super) fn footprint(&self) -> usize {
        self.memory
    }
    pub(super) fn retry(&self, completed: usize) -> Result<Self, String> {
        let steps = self
            .steps
            .get(completed..)
            .ok_or("Invalid transfer progress.")?
            .to_vec();
        let total = steps
            .iter()
            .filter(|step| step.entry.kind == "file")
            .filter_map(|step| step.entry.size)
            .sum();
        let conflicts = steps.iter().filter(|step| step.target.is_some()).count();
        Ok(Self {
            id: uuid::Uuid::new_v4().to_string(),
            left: self.left.copy()?,
            host: self.host.clone(),
            side: self.side,
            steps,
            total,
            memory: self.memory,
            conflicts,
        })
    }
}

pub(super) fn source<'a>(left: &'a Left, clients: &'a mut Clients<'_>, side: Side) -> Files<'a> {
    match (side, left) {
        (Side::Local, Left::Local(local)) => Files {
            local: Some(local),
            remote: None,
        },
        (Side::Local, Left::Remote(_)) => Files {
            local: None,
            remote: clients.peer.as_deref_mut(),
        },
        _ => Files {
            local: None,
            remote: Some(clients.remote),
        },
    }
}

pub fn prepare(
    left: Left,
    clients: &mut Clients<'_>,
    host: Host,
    side: Side,
    src: &str,
    dst: &str,
    names: &[String],
) -> Result<Plan, String> {
    if side == Side::Peer || (matches!(left, Left::Remote(_)) && clients.peer.is_none()) {
        return Err("Connect to an SFTP host first.".into());
    }
    let mut plan = Plan {
        id: uuid::Uuid::new_v4().to_string(),
        left,
        host,
        side,
        steps: Vec::new(),
        total: 0,
        conflicts: 0,
        memory: 0,
    };
    // Validate the destination directory before staging any operation.
    source(
        &plan.left,
        clients,
        if side == Side::Local {
            Side::Remote
        } else {
            Side::Local
        },
    )
    .list(dst)?;
    let deadline = Instant::now() + Duration::from_secs(60);
    for n in names {
        let source = join(src, n)?;
        let destination = join(dst, n)?;
        if matches!(&plan.left, Left::Remote(peer) if peer.id == plan.host.id)
            && (source == destination
                || dst == source
                || dst
                    .strip_prefix(&source)
                    .is_some_and(|suffix| suffix.starts_with('/')))
        {
            return Err("Choose a destination outside the source.".into());
        }
        walk(&mut plan, clients, &source, &destination, 0, deadline, true)?;
    }
    if plan.footprint() > 16 * 1024 * 1024 {
        return Err("Transfer plan is too large.".into());
    }
    Ok(plan)
}

pub(super) fn walk(
    plan: &mut Plan,
    clients: &mut Clients<'_>,
    src: &str,
    dst: &str,
    depth: usize,
    deadline: Instant,
    dest_parent_exists: bool,
) -> Result<(), String> {
    if depth > 32 || plan.steps.len() >= 10_000 || Instant::now() > deadline {
        return Err("Operation is too large (10,000 items or 32 levels maximum).".into());
    }
    let entry = source(&plan.left, clients, plan.side)
        .stat(src)?
        .ok_or("File or folder not found.")?;
    if !matches!(entry.kind.as_str(), "file" | "folder") {
        return Err("Symbolic links and special files are not transferred.".into());
    }
    let other = if dest_parent_exists {
        source(
            &plan.left,
            clients,
            if plan.side == Side::Local {
                Side::Remote
            } else {
                Side::Local
            },
        )
        .stat(dst)?
    } else {
        None
    };
    let target_exists = other.is_some();
    if other.as_ref().is_some_and(|other| other.kind != entry.kind) {
        return Err("Destination has a different file type. Rename it first.".into());
    }
    let target = if let Some(other) = other.filter(|other| other.kind == "file") {
        plan.conflicts += 1;
        let side = if plan.side == Side::Local {
            Side::Remote
        } else {
            Side::Local
        };
        Some(source(&plan.left, clients, side).version(dst, other, deadline)?)
    } else {
        None
    };
    if entry.kind == "file" {
        plan.total = plan
            .total
            .checked_add(entry.size.ok_or("File size is unavailable.")?)
            .filter(|n| *n <= 1_099_511_627_776)
            .ok_or("Transfer exceeds 1 TiB.")?;
    }
    plan.memory += src.len() + dst.len() + entry.name.len() + 512;
    if plan.memory > 16 * 1024 * 1024 {
        return Err("Transfer plan is too large.".into());
    }
    plan.steps.push(Step {
        source: src.into(),
        destination: dst.into(),
        entry: entry.clone(),
        target,
    });
    if entry.kind == "folder" {
        for child in source(&plan.left, clients, plan.side).list(src)? {
            walk(
                plan,
                clients,
                &join(src, &child.name)?,
                &join(dst, &child.name)?,
                depth + 1,
                deadline,
                target_exists,
            )?;
        }
    }
    Ok(())
}
