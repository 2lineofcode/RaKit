//! Ported from RaKit src-tauri/src/ssh/sftp/commands.rs at 3cab6227.
use super::{
    Client, Directory, Local, Preview, Remote, Root, Sftp, Side, TransferInput, join, name, path,
    transfer, validate_names,
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

impl Sftp {
    /// Opens the user's home in the left panel unless a folder is already selected.
    /// Blocks on the filesystem.
    pub fn local_home(&self, home: &Path) -> Result<Directory, String> {
        let directory = self.default_local(home)?;
        self.disconnect(Side::Peer)?;
        Ok(directory)
    }

    /// Selects a folder the user picked as the left panel's root. Blocks on the filesystem.
    pub fn open_local(&self, folder: &Path) -> Result<Directory, String> {
        let selected = Root {
            token: uuid::Uuid::new_v4().to_string(),
            local: Local::new(folder)?,
        };
        let result = selected.directory()?;
        self.disconnect(Side::Peer)?;
        *self.local.lock().map_err(|_| "SFTP unavailable.")? = Some(selected);
        Ok(result)
    }

    /// Connects a saved host to `Side::Remote` or `Side::Peer` and lists its home.
    /// Blocks on the network; `disconnect` from another thread cancels it.
    pub fn connect(
        &self,
        side: Side,
        host_id: i64,
        cancel: Arc<AtomicBool>,
    ) -> Result<Directory, String> {
        let slot = self.connection(side)?;
        if host_id <= 0 {
            return Err("Choose a saved SSH host.".into());
        }
        let _connecting = self
            .connecting
            .try_lock()
            .map_err(|_| "SFTP is busy. Try again shortly.")?;
        {
            let mut registered = self
                .connection_cancel(side)?
                .lock()
                .map_err(|_| "SFTP unavailable.")?;
            if self.stopped.load(Ordering::Acquire) || cancel.load(Ordering::Acquire) {
                return Err("Transfer cancelled.".into());
            }
            if let Some(previous) = registered.replace(cancel.clone()) {
                previous.store(true, Ordering::Release);
            }
        }
        *slot.lock().map_err(|_| "SFTP unavailable.")? = None;
        let host = rakit_core::ssh::host(&self.data, host_id)?;
        let mut client = self.client(&host, cancel.clone())?;
        self.clean_partials(&host, cancel.clone());
        let p = client.realpath(".")?;
        let entries = client.list(&p)?;
        let mut slot = slot.lock().map_err(|_| "SFTP unavailable.")?;
        if cancel.load(Ordering::Acquire) || self.stopped.load(Ordering::Acquire) {
            return Err("Transfer cancelled.".into());
        }
        let token = uuid::Uuid::new_v4().to_string();
        let result = Directory {
            token: token.clone(),
            label: host.label.clone(),
            path: p,
            entries,
            remote: true,
        };
        *slot = Some(Remote {
            token,
            host,
            client,
        });
        Ok(result)
    }

    pub(super) fn client(
        &self,
        host: &super::Host,
        cancel: Arc<AtomicBool>,
    ) -> Result<Client, String> {
        if cancel.load(Ordering::Acquire) || self.stopped.load(Ordering::Acquire) {
            return Err("Transfer cancelled.".into());
        }
        let password = host.password(&self.data, &*self.credentials);
        Client::connect(host, password, cancel)
    }

    /// Lists a folder of the panel that owns `token`. Blocks on the filesystem or network.
    pub fn list(&self, side: Side, token: &str, path: &str) -> Result<Directory, String> {
        self::path(path)?;
        match side {
            Side::Local => {
                let local = self.local(token)?;
                Ok(Directory {
                    entries: local.list(path)?,
                    remote: false,
                    label: local.label,
                    path: path.into(),
                    token: token.into(),
                })
            }
            Side::Remote | Side::Peer => {
                let mut remote = self.remote(side, token)?;
                let remote = remote.as_mut().ok_or("Connect to an SFTP host first.")?;
                let path = remote.client.realpath(path)?;
                Ok(Directory {
                    entries: remote.client.list(&path)?,
                    remote: true,
                    label: remote.host.label.clone(),
                    path,
                    token: token.into(),
                })
            }
        }
    }

    fn with_files<T>(
        &self,
        side: Side,
        token: &str,
        run: impl FnOnce(&mut transfer::Files<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let local = if side == Side::Local {
            Some(self.local(token)?)
        } else {
            None
        };
        let mut remote = if side != Side::Local {
            Some(self.remote(side, token)?)
        } else {
            None
        };
        let client = remote
            .as_mut()
            .and_then(|r| r.as_mut())
            .map(|r| &mut r.client);
        run(&mut transfer::Files {
            local: local.as_ref(),
            remote: client,
        })
    }

    /// Creates a folder. Blocks on the filesystem or network.
    pub fn mkdir(&self, side: Side, token: &str, dir: &str, new_name: &str) -> Result<(), String> {
        let new = join(dir, new_name)?;
        self.with_files(side, token, |fs| fs.mkdir(&new))
    }

    /// Renames without overwriting. Blocks on the filesystem or network.
    pub fn rename(
        &self,
        side: Side,
        token: &str,
        dir: &str,
        old_name: &str,
        new_name: &str,
    ) -> Result<(), String> {
        let old = join(dir, old_name)?;
        let new = join(dir, new_name)?;
        self.with_files(side, token, |fs| {
            if fs.stat(&new)?.is_some() {
                return Err("A file or folder with this name already exists.".into());
            }
            fs.rename(&old, &new, false)
        })
    }

    /// Recursively deletes up to 200 selected items after a full preflight; not a
    /// transaction. The caller must confirm with the user first. Blocks up to minutes.
    pub fn delete(
        &self,
        side: Side,
        token: &str,
        dir: &str,
        names: &[String],
    ) -> Result<(), String> {
        path(dir)?;
        if names.len() > 200 {
            return Err("Select up to 200 items at once.".into());
        }
        if names.is_empty() {
            return Err("Invalid file action.".into());
        }
        validate_names(names)?;
        self.with_files(side, token, |fs| {
            let mut plan = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(120);
            for n in names {
                name(n)?;
                transfer::deletion(fs, &join(dir, n)?, &mut plan, 0, deadline)?;
            }
            for (p, folder) in plan {
                fs.remove(&p, folder)?;
            }
            Ok(())
        })
    }

    /// Scans a transfer and stages it, replacing any earlier staged preview.
    /// Blocks up to about a minute (longer when hashing files to be overwritten).
    pub fn preview(&self, input: TransferInput) -> Result<Preview, String> {
        let TransferInput {
            direction,
            peer,
            local_token,
            remote_token,
            source,
            destination,
            names,
        } = input;
        path(&source)?;
        path(&destination)?;
        if names.is_empty() || names.len() > 200 {
            return Err("Select up to 200 items at once.".into());
        }
        validate_names(&names)?;
        if direction == Side::Peer {
            return Err("Invalid transfer action.".into());
        }
        // Always acquire the right connection before the left connection.
        let mut remote = self.remote(Side::Remote, &remote_token)?;
        let remote = remote.as_mut().ok_or("Connect to an SFTP host first.")?;
        let mut peer_connection = if peer {
            Some(self.remote(Side::Peer, &local_token)?)
        } else {
            None
        };
        let left = if let Some(connection) = peer_connection.as_ref() {
            let connection = connection
                .as_ref()
                .ok_or("Connect to an SFTP host first.")?;
            transfer::Left::Remote(connection.host.clone())
        } else {
            transfer::Left::Local(self.local(&local_token)?)
        };
        let mut clients = transfer::Clients {
            remote: &mut remote.client,
            peer: peer_connection
                .as_mut()
                .and_then(|slot| slot.as_mut())
                .map(|remote| &mut remote.client),
        };
        let plan = transfer::prepare(
            left,
            &mut clients,
            remote.host.clone(),
            direction,
            &source,
            &destination,
            &names,
        )?;
        let preview = plan.preview();
        *self.pending.lock().map_err(|_| "SFTP unavailable.")? = Some(plan);
        Ok(preview)
    }

    /// Drops the staged preview with this ID.
    pub fn discard(&self, id: &str) -> Result<(), String> {
        let mut plan = self.pending.lock().map_err(|_| "SFTP unavailable.")?;
        if plan.as_ref().is_some_and(|p| p.id == id) {
            *plan = None;
        }
        Ok(())
    }

    /// Snapshot of every job, for polling. Does not block on I/O.
    pub fn jobs(&self) -> Result<Vec<super::Progress>, String> {
        Ok(self
            .jobs
            .lock()
            .map_err(|_| "SFTP unavailable.")?
            .iter()
            .map(|j| j.progress.clone())
            .collect())
    }
}
