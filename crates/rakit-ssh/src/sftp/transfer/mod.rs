//! Ported from RaKit src-tauri/src/ssh/sftp/transfer/mod.rs at 3cab6227.
use super::Progress;
mod plan;
use super::Preview;
use super::{Entry, Host, Sftp, Side, join, local::Local, protocol::Client};
pub use plan::Files;
pub use plan::Plan;
pub use plan::deletion;
use plan::source;
pub use plan::{Clients, Left, prepare};
use plan::{FileVersion, Step};
use std::{
    io::{Read, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub struct Job {
    pub progress: Progress,
    plan: Arc<Plan>,
    pub cancel: Arc<AtomicBool>,
    replace: bool,
    completed: usize,
}
fn terminal(status: &str) -> bool {
    matches!(status, "completed" | "failed" | "cancelled")
}
impl Sftp {
    /// Queues the staged preview. `replace` is the user's explicit overwrite consent.
    pub fn enqueue(self: &Arc<Self>, id: &str, replace: bool) -> Result<(), String> {
        let mut pending = self.pending.lock().map_err(|_| "SFTP unavailable.")?;
        if pending.as_ref().is_none_or(|p| p.id != id) {
            return Err("Transfer preview expired. Try again.".into());
        }
        let mut jobs = self.jobs.lock().map_err(|_| "SFTP unavailable.")?;
        if self.stopped.load(Ordering::Acquire) {
            return Err("SFTP unavailable.".into());
        }
        let staged = pending.as_ref().unwrap();
        if staged.conflicts > 0 && !replace {
            return Err("Confirm replacing existing files first.".into());
        }
        if jobs.len() >= 100
            || jobs.iter().map(|j| j.plan.steps.len()).sum::<usize>() + staged.steps.len() > 20_000
            || jobs.iter().map(|j| j.plan.footprint()).sum::<usize>() + staged.footprint()
                > 32 * 1024 * 1024
        {
            return Err("Transfer queue is full. Clear finished transfers first.".into());
        }
        let mut worker = self.worker.lock().map_err(|_| "SFTP unavailable.")?;
        if worker.is_none() {
            let state = self.clone();
            *worker = Some(
                std::thread::Builder::new()
                    .name("sftp-transfers".into())
                    .spawn(move || state.work())
                    .map_err(|_| "SFTP worker failed.")?,
            );
        }
        let plan = Arc::new(pending.take().unwrap());
        let name = plan
            .steps
            .first()
            .map(|s| s.source.rsplit('/').next().unwrap_or(""))
            .unwrap_or("")
            .to_string();
        jobs.push(Job {
            progress: Progress {
                id: plan.id.clone(),
                name,
                host: if let Left::Remote(peer) = &plan.left {
                    if plan.side == Side::Local {
                        format!("{} → {}", peer.label, plan.host.label)
                    } else {
                        format!("{} → {}", plan.host.label, peer.label)
                    }
                } else {
                    plan.host.label.clone()
                },
                upload: plan.side == Side::Local,
                relay: matches!(plan.left, Left::Remote(_)),
                status: "queued".into(),
                bytes: 0,
                total: plan.total,
                error: None,
            },
            plan,
            cancel: Arc::new(AtomicBool::new(false)),
            replace,
            completed: 0,
        });
        self.wake.notify_one();
        Ok(())
    }
    /// Cancels a queued or running job. Returns immediately.
    pub fn cancel(&self, id: &str) -> Result<(), String> {
        let mut jobs = self.jobs.lock().map_err(|_| "SFTP unavailable.")?;
        let job = jobs
            .iter_mut()
            .find(|j| j.progress.id == id)
            .ok_or("Transfer not found.")?;
        job.cancel.store(true, Ordering::Release);
        if job.progress.status == "queued" {
            job.progress.status = "cancelled".into();
        }
        Ok(())
    }
    /// Stages the unfinished part of a failed or cancelled job; confirm it with `enqueue`.
    pub fn retry(&self, id: &str) -> Result<Preview, String> {
        let mut pending = self.pending.lock().map_err(|_| "SFTP unavailable.")?;
        let jobs = self.jobs.lock().map_err(|_| "SFTP unavailable.")?;
        let job = jobs
            .iter()
            .find(|j| j.progress.id == id)
            .ok_or("Transfer not found.")?;
        if !matches!(job.progress.status.as_str(), "failed" | "cancelled") {
            return Err("Invalid transfer action.".into());
        }
        let (plan, completed) = (job.plan.clone(), job.completed);
        drop(jobs);
        let plan = plan.retry(completed)?;
        let preview = plan.preview();
        *pending = Some(plan);
        Ok(preview)
    }
    /// Removes one completed job by ID, or every finished job when `id` is empty.
    pub fn clear(&self, id: &str) -> Result<(), String> {
        let mut jobs = self.jobs.lock().map_err(|_| "SFTP unavailable.")?;
        if id.is_empty() {
            jobs.retain(|j| !terminal(&j.progress.status));
        } else {
            if jobs
                .iter()
                .any(|j| j.progress.id == id && j.progress.status != "completed")
            {
                return Err("Invalid transfer action.".into());
            }
            jobs.retain(|j| j.progress.id != id);
        }
        Ok(())
    }
    fn work(&self) {
        loop {
            let (id, plan, cancel, replace) = {
                let Ok(mut jobs) = self.jobs.lock() else {
                    return;
                };
                loop {
                    if self.stopped.load(Ordering::Acquire) {
                        return;
                    }
                    if let Some(job) = jobs.iter_mut().find(|j| j.progress.status == "queued") {
                        job.progress.status = "running".into();
                        break (
                            job.progress.id.clone(),
                            job.plan.clone(),
                            job.cancel.clone(),
                            job.replace,
                        );
                    }
                    let Ok(next) = self.wake.wait(jobs) else {
                        return;
                    };
                    jobs = next;
                }
            };
            let result = self.run(&plan, cancel.clone(), replace, |bytes, completed| {
                if let Ok(mut jobs) = self.jobs.lock()
                    && let Some(j) = jobs.iter_mut().find(|j| j.progress.id == id)
                {
                    j.progress.bytes = bytes;
                    j.completed = completed;
                }
            });
            if let Ok(mut jobs) = self.jobs.lock()
                && let Some(j) = jobs.iter_mut().find(|j| j.progress.id == id)
            {
                j.progress.status = if result.is_ok() {
                    "completed"
                } else if cancel.load(Ordering::Acquire) {
                    "cancelled"
                } else {
                    "failed"
                }
                .into();
                j.progress.error = result.err();
            }
        }
    }
}
fn same(a: &Entry, b: &Entry) -> bool {
    a.kind == b.kind
        && a.size == b.size
        && a.modified == b.modified
        && a.local_identity == b.local_identity
}
fn verify_target(
    files: &mut Files<'_>,
    path: &str,
    expected: Option<&FileVersion>,
) -> Result<(), String> {
    match (expected, files.stat(path)?) {
        (None, None) => Ok(()),
        (Some(expected), Some(actual)) if same(&expected.entry, &actual) => {
            let actual = files.version(path, actual, Instant::now() + Duration::from_secs(60))?;
            if actual.digest == expected.digest {
                return Ok(());
            }
            Err("Destination changed during transfer. Prepare the transfer again.".into())
        }
        _ => Err("Destination changed during transfer. Prepare the transfer again.".into()),
    }
}

impl Sftp {
    pub(super) fn clean_partials(&self, host: &Host, cancel: Arc<AtomicBool>) {
        let Ok(mut partials) = self.partials.lock() else {
            return;
        };
        let same_endpoint = |saved: &Host| {
            saved.id == host.id
                && saved.address == host.address
                && saved.username == host.username
                && saved.port == host.port
        };
        if !partials.iter().any(|(saved, _)| same_endpoint(saved)) {
            return;
        }
        let password = host.password(&self.data, &*self.credentials);
        let Ok(mut client) = Client::connect_until(
            host,
            password,
            cancel,
            Some(Instant::now() + Duration::from_secs(3)),
        ) else {
            return;
        };
        partials
            .retain(|(saved, path)| !same_endpoint(saved) || !remove_partial(&mut client, path));
    }

    fn run(
        &self,
        plan: &Plan,
        cancel: Arc<AtomicBool>,
        replace: bool,
        progress: impl FnMut(u64, usize),
    ) -> Result<(), String> {
        let remote = self.client(&plan.host, cancel.clone())?;
        self.clean_partials(&plan.host, cancel.clone());
        if let Left::Remote(host) = &plan.left {
            self.clean_partials(host, cancel.clone());
        }
        if (plan.side == Side::Local || matches!(plan.left, Left::Remote(_)))
            && self.partials.lock().map_err(|_| "SFTP unavailable.")?.len() >= 100
        {
            return Err("Reconnect to the destination to clean up interrupted transfers.".into());
        }
        let peer = if let Left::Remote(host) = &plan.left {
            Some(self.client(host, cancel.clone())?)
        } else {
            None
        };
        run_clients_with_cleanup(
            plan,
            remote,
            peer,
            cancel,
            replace,
            progress,
            |host, path| {
                if let Ok(mut partials) = self.partials.lock() {
                    partials.push((host.clone(), path.to_owned()));
                }
                self.clean_partials(host, Arc::default());
            },
        )
    }
}
#[cfg(test)]
fn run_clients(
    plan: &Plan,
    remote: Client,
    peer: Option<Client>,
    cancel: Arc<AtomicBool>,
    replace: bool,
    progress: impl FnMut(u64, usize),
) -> Result<(), String> {
    run_clients_with_cleanup(plan, remote, peer, cancel, replace, progress, |_, _| {})
}

fn run_clients_with_cleanup(
    plan: &Plan,
    mut remote: Client,
    mut peer: Option<Client>,
    cancel: Arc<AtomicBool>,
    replace: bool,
    mut progress: impl FnMut(u64, usize),
    cleanup: impl Fn(&Host, &str),
) -> Result<(), String> {
    if matches!(plan.left, Left::Remote(_)) && peer.is_none() {
        return Err("Connect to an SFTP host first.".into());
    }
    let mut clients = Clients {
        remote: &mut remote,
        peer: peer.as_mut(),
    };
    let mut done = 0;
    for (index, step) in plan.steps.iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            return Err("Transfer cancelled.".into());
        }
        let entry = source(&plan.left, &mut clients, plan.side)
            .stat(&step.source)?
            .ok_or("File or folder not found.")?;
        if !same(&entry, &step.entry) {
            return Err("Source changed since preview. Prepare the transfer again.".into());
        }
        let dest_side = if plan.side == Side::Local {
            Side::Remote
        } else {
            Side::Local
        };
        let existing = source(&plan.left, &mut clients, dest_side).stat(&step.destination)?;
        if let Some(existing) = &existing
            && existing.kind != entry.kind
        {
            return Err("Destination has a different file type. Rename it first.".into());
        }
        if entry.kind == "folder" {
            if existing.is_none() {
                source(&plan.left, &mut clients, dest_side).mkdir(&step.destination)?;
            }
            progress(done, index + 1);
            continue;
        }
        if (existing.is_some() || step.target.is_some()) && !replace {
            return Err("A file or folder with this name already exists.".into());
        }
        if !match (&step.target, &existing) {
            (None, None) => true,
            (Some(expected), Some(actual)) => same(&expected.entry, actual),
            _ => false,
        } {
            return Err("Destination changed during transfer. Prepare the transfer again.".into());
        }
        let parent = step.destination.rsplit_once('/').unwrap().0;
        let temp = join(
            if parent.is_empty() { "/" } else { parent },
            &format!(".rakit-{}.part", uuid::Uuid::new_v4().simple()),
        )?;
        let mut report_bytes = |bytes| progress(bytes, index);
        let result = match &plan.left {
            Left::Local(local) if plan.side == Side::Local => {
                upload(local, clients.remote, step, &temp, done, &mut report_bytes)
            }
            Left::Local(local) => {
                download(local, clients.remote, step, &temp, done, &mut report_bytes)
            }
            Left::Remote(_) => {
                let peer = clients
                    .peer
                    .as_deref_mut()
                    .ok_or("Connect to an SFTP host first.")?;
                if plan.side == Side::Local {
                    relay(peer, clients.remote, step, &temp, done, &mut report_bytes)
                } else {
                    relay(clients.remote, peer, step, &temp, done, &mut report_bytes)
                }
            }
        };
        let result = result.and_then(|bytes| {
            let current = source(&plan.left, &mut clients, plan.side)
                .stat(&step.source)?
                .ok_or("File or folder not found.")?;
            if !same(&entry, &current) || bytes != entry.size.unwrap() {
                return Err("Source changed since preview. Prepare the transfer again.".into());
            }
            let mut destination = source(&plan.left, &mut clients, dest_side);
            verify_target(&mut destination, &step.destination, step.target.as_ref())?;
            if cancel.load(Ordering::Acquire) {
                return Err("Transfer cancelled.".into());
            }
            destination.rename(&temp, &step.destination, step.target.is_some())?;
            Ok(bytes)
        });
        match result {
            Ok(bytes) => {
                done += bytes;
                progress(done, index + 1);
            }
            Err(error) => {
                let mut destination = source(&plan.left, &mut clients, dest_side);
                if let Some(client) = destination.remote.as_mut() {
                    let host = match (dest_side, &plan.left) {
                        (Side::Local, Left::Remote(host)) => host,
                        _ => &plan.host,
                    };
                    if !remove_partial(client, &temp) {
                        drop(remote);
                        drop(peer);
                        cleanup(host, &temp);
                    }
                } else {
                    let _ = destination.remove(&temp, false);
                }
                return Err(error);
            }
        }
    }
    Ok(())
}
fn remove_partial(client: &mut Client, path: &str) -> bool {
    match client.remove(path, false) {
        Ok(()) => true,
        Err(error) => error == "File or folder not found.",
    }
}

fn relay(
    source: &mut Client,
    destination: &mut Client,
    step: &Step,
    temp: &str,
    done: u64,
    progress: &mut impl FnMut(u64),
) -> Result<u64, String> {
    let input = source.open(&step.source, false)?;
    let output = match destination.open(temp, true) {
        Ok(handle) => handle,
        Err(error) => {
            let _ = source.close_handle(&input);
            return Err(error);
        }
    };
    let result: Result<u64, String> = (|| {
        let mut offset = 0;
        while let Some(bytes) = source.read_batch(
            &input,
            offset,
            step.entry.size.unwrap().saturating_sub(offset),
        )? {
            if offset + bytes.len() as u64 > step.entry.size.unwrap() {
                return Err("Source changed since preview. Prepare the transfer again.".into());
            }
            destination.write_batch(&output, offset, &bytes)?;
            offset += bytes.len() as u64;
            progress(done + offset);
        }
        Ok(offset)
    })();
    let input_closed = source.close_handle(&input);
    let output_closed = destination.close_handle(&output);
    let bytes = result?;
    input_closed?;
    output_closed?;
    Ok(bytes)
}
#[cfg(test)]
fn run_client(
    plan: &Plan,
    remote: Client,
    cancel: Arc<AtomicBool>,
    replace: bool,
    mut progress: impl FnMut(u64),
) -> Result<(), String> {
    run_clients(plan, remote, None, cancel, replace, |bytes, _| {
        progress(bytes)
    })
}

fn upload(
    local: &Local,
    remote: &mut Client,
    step: &Step,
    temp: &str,
    done: u64,
    progress: &mut impl FnMut(u64),
) -> Result<u64, String> {
    let mut file = local.open(&step.source)?;
    let h = remote.open(temp, true)?;
    let result: Result<u64, String> = (|| {
        let mut offset = 0;
        let mut buffer = vec![0; 8 * 32768];
        loop {
            let n = file
                .read(&mut buffer)
                .map_err(|_| "Unable to read local file.")?;
            if n == 0 {
                break;
            }
            if offset + n as u64 > step.entry.size.unwrap() {
                return Err("Source changed since preview. Prepare the transfer again.".into());
            }
            remote.write_batch(&h, offset, &buffer[..n])?;
            offset += n as u64;
            progress(done + offset);
        }
        Ok(offset)
    })();
    let closed = remote.close_handle(&h);
    let bytes = result?;
    closed?;
    Ok(bytes)
}
fn download(
    local: &Local,
    remote: &mut Client,
    step: &Step,
    temp: &str,
    done: u64,
    progress: &mut impl FnMut(u64),
) -> Result<u64, String> {
    let mut file = local.temp(temp)?;
    let h = remote.open(&step.source, false)?;
    let result: Result<u64, String> = (|| {
        let mut offset = 0;
        while let Some(bytes) =
            remote.read_batch(&h, offset, step.entry.size.unwrap().saturating_sub(offset))?
        {
            if offset + bytes.len() as u64 > step.entry.size.unwrap() {
                return Err("Source changed since preview. Prepare the transfer again.".into());
            }
            file.write_all(&bytes)
                .map_err(|_| "Unable to write local file. Check available space.")?;
            offset += bytes.len() as u64;
            progress(done + offset);
        }
        file.sync_all()
            .map_err(|_| "Unable to write local file. Check available space.")?;
        Ok(offset)
    })();
    let closed = remote.close_handle(&h);
    let bytes = result?;
    closed?;
    Ok(bytes)
}
#[cfg(test)]
#[path = "../tests/transfer_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/transfer_wire_tests.rs"]
mod wire_tests;

#[cfg(test)]
#[path = "../tests/transfer_queue_tests.rs"]
mod queue_tests;
