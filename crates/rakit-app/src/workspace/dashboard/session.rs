//! Detection lives with each pane, even when the dashboard is closed.

use rakit_terminal::{AgentStatus as Status, ShellContext, git};
use std::{
    collections::{BTreeSet, HashMap},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

pub(in crate::workspace) struct Session {
    pub(super) name: &'static str,
    pub(super) since: Instant,
    revision: u64,
    pub(super) cwd: Option<String>,
    pub(super) remote: bool,
    pub(super) status: Option<Status>,
}

impl Session {
    pub(in crate::workspace) fn observe(
        slot: &mut Option<Self>,
        name: Option<&'static str>,
        shell: &ShellContext,
    ) -> bool {
        let Some(name) = name else {
            return slot.take().is_some();
        };
        let cwd = if shell.remote {
            &shell.remote_cwd
        } else {
            &shell.cwd
        };
        let status = shell.agent.status;
        if let Some(old) = slot
            && old.name == name
            && old.revision == shell.prompt_revision
            && old.remote == shell.remote
        {
            if old.status == status && old.cwd == *cwd {
                return false;
            }
            old.status = status;
            old.cwd.clone_from(cwd);
        } else {
            *slot = Some(Self {
                name,
                since: Instant::now(),
                revision: shell.prompt_revision,
                cwd: cwd.clone(),
                remote: shell.remote,
                status,
            });
        }
        true
    }
}

#[derive(Default)]
pub(super) struct Snapshot {
    pub(super) roots: HashMap<String, String>,
    pub(super) summaries: HashMap<String, Option<git::Summary>>,
}

impl Snapshot {
    pub(super) fn read(paths: BTreeSet<String>, stop: &AtomicBool) -> Self {
        let mut snapshot = Self::default();
        for cwd in paths {
            if stop.load(Ordering::Acquire) {
                break;
            }
            if let Ok(root) = git::root(git::Repository::Local(&cwd), stop) {
                snapshot
                    .summaries
                    .entry(root.clone())
                    .or_insert_with(|| git::summary::inspect(&root, stop).ok());
                snapshot.roots.insert(cwd, root);
            }
        }
        snapshot
    }

    pub(super) fn project<'a>(&'a self, s: &'a Session) -> Option<&'a str> {
        let cwd = s.cwd.as_deref()?;
        Some(if s.remote {
            cwd
        } else {
            self.roots.get(cwd).map_or(cwd, String::as_str)
        })
    }
}
