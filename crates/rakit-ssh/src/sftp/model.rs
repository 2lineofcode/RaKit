//! Ported from RaKit src-tauri/src/ssh/sftp/model.rs at 3cab6227.
#[derive(Clone)]
pub struct Entry {
    pub name: String,
    /// `file`, `folder`, `link`, or `other`.
    pub kind: String,
    pub size: Option<u64>,
    pub modified: Option<u64>,
    pub mode: String,
    pub(super) local_identity: Option<LocalIdentity>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct LocalIdentity {
    pub device: libc::dev_t,
    pub inode: libc::ino_t,
    pub modified_ns: libc::c_long,
    pub changed: (libc::time_t, libc::c_long),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Local,
    Remote,
    Peer,
}

pub struct Directory {
    pub token: String,
    pub label: String,
    pub path: String,
    pub entries: Vec<Entry>,
    pub remote: bool,
}

#[derive(Clone)]
pub struct TransferInput {
    /// Panel the files come from: `Local` is the left panel, `Remote` the right one.
    pub direction: Side,
    /// The left panel is a second remote connection (`Side::Peer`) instead of a local folder.
    pub peer: bool,
    pub local_token: String,
    pub remote_token: String,
    pub source: String,
    pub destination: String,
    pub names: Vec<String>,
}

pub struct Preview {
    pub id: String,
    pub items: usize,
    pub bytes: u64,
    pub conflicts: usize,
    pub upload: bool,
    pub relay: bool,
}

#[derive(Clone)]
pub struct Progress {
    pub id: String,
    pub name: String,
    pub host: String,
    pub upload: bool,
    pub relay: bool,
    /// `queued`, `running`, `completed`, `failed`, or `cancelled`.
    pub status: String,
    pub bytes: u64,
    pub total: u64,
    pub error: Option<String>,
}
