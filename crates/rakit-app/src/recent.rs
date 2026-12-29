//! The recent projects shared by the start screen, the Command Palette and the
//! workspace. The file is read and written off the main thread.

use gpui::{App, AppContext as _, Global};
use rakit_core::{
    DataDir,
    i18n::{t, tf},
    projects::{self, Project},
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Changes held while the file is still being read.
const PENDING: usize = 64;

type Change = Box<dyn FnOnce(&mut Vec<Project>)>;

#[derive(Default)]
enum State {
    #[default]
    Unread,
    Reading(Vec<Change>),
    Ready,
    /// A file that could not be read is never written over.
    Damaged,
}

#[derive(Default)]
pub struct Recent {
    state: State,
    list: Vec<Project>,
    missing: HashSet<PathBuf>,
}

impl Global for Recent {}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// The stored projects, pinned first and then newest first.
pub fn list(cx: &App) -> &[Project] {
    cx.try_global::<Recent>()
        .map_or(&[], |recent| recent.list.as_slice())
}

/// Whether the folder was gone when last looked at.
pub fn is_missing(path: &Path, cx: &App) -> bool {
    cx.try_global::<Recent>()
        .is_some_and(|recent| recent.missing.contains(path))
}

/// Read the stored list once.
pub fn load(data: &DataDir, cx: &mut App) {
    if !matches!(cx.default_global::<Recent>().state, State::Unread) {
        return;
    }
    cx.global_mut::<Recent>().state = State::Reading(Vec::new());
    let data = data.clone();
    let reader = data.clone();
    let task = cx.background_spawn(async move { projects::load(&reader) });
    cx.spawn(async move |cx| {
        let loaded = task.await;
        cx.update(|cx| {
            let State::Reading(pending) = std::mem::take(&mut cx.default_global::<Recent>().state)
            else {
                return;
            };
            match loaded {
                Ok(list) => {
                    let recent = cx.global_mut::<Recent>();
                    recent.list = list;
                    recent.state = State::Ready;
                    if !pending.is_empty() {
                        change(
                            &data,
                            move |list| pending.into_iter().for_each(|change| change(list)),
                            cx,
                        );
                    }
                }
                Err(error) => {
                    eprintln!("{error}");
                    cx.global_mut::<Recent>().state = State::Damaged;
                }
            }
            check(cx);
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Apply a change and save the list.
pub fn change(data: &DataDir, apply: impl FnOnce(&mut Vec<Project>) + 'static, cx: &mut App) {
    let recent = cx.default_global::<Recent>();
    match &mut recent.state {
        State::Reading(pending) => {
            if pending.len() < PENDING {
                pending.push(Box::new(apply));
            }
            return;
        }
        State::Unread | State::Damaged => return,
        State::Ready => {}
    }
    let before = recent.list.clone();
    apply(&mut recent.list);
    if recent.list == before {
        return;
    }
    if data.is_writable() {
        let data = data.clone();
        let list = recent.list.clone();
        // One queued write holds the newest list.
        let _ = crate::settings_writer::submit(Some("recent-projects"), move || {
            if let Err(error) = projects::save(&data, &list) {
                eprintln!("{error}");
            }
        });
    }
    cx.refresh_windows();
}

/// Record the repository holding `directory`, if it is in one. Without `add`,
/// only a project still listed is updated, so a removed one stays removed while
/// commands keep running in it.
pub fn visit(
    data: &DataDir,
    directory: PathBuf,
    workspace: Option<String>,
    add: bool,
    cx: &mut App,
) {
    let data = data.clone();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let task = cx.background_spawn(async move {
        let root = projects::root_of(&directory, home.as_deref())?;
        let branch = projects::branch(&root);
        Some((root, branch))
    });
    cx.spawn(async move |cx| {
        let Some((root, branch)) = task.await else {
            return;
        };
        cx.update(|cx| {
            cx.default_global::<Recent>().missing.remove(&root);
            let at = now();
            change(
                &data,
                move |list| {
                    let unchanged = match list.iter().find(|project| project.path == root) {
                        None => !add,
                        // Not worth a write for every command.
                        Some(project) => {
                            workspace.is_none()
                                && project.branch == branch
                                && at - project.opened_at < 60_000
                                && list.iter().all(|p| p.opened_at <= project.opened_at)
                        }
                    };
                    if !unchanged {
                        projects::visit(list, root, branch, workspace, at);
                    }
                },
                cx,
            );
        });
    })
    .detach();
}

pub fn set_pinned(data: &DataDir, path: PathBuf, pinned: bool, cx: &mut App) {
    change(
        data,
        move |list| {
            if let Some(project) = list.iter_mut().find(|project| project.path == path) {
                project.pinned = pinned;
            }
            list.sort_by_key(|project| (!project.pinned, -project.opened_at));
        },
        cx,
    );
}

/// Forget a project. Its folder is not touched.
pub fn remove(data: &DataDir, path: PathBuf, cx: &mut App) {
    change(data, move |list| list.retain(|p| p.path != path), cx);
}

/// The folder of a project moved: keep its pin and workspace.
pub fn relocate(data: &DataDir, from: PathBuf, to: PathBuf, cx: &mut App) {
    change(
        data,
        move |list| {
            if from == to {
                return;
            }
            list.retain(|project| project.path != to);
            if let Some(project) = list.iter_mut().find(|project| project.path == from) {
                project.path = to;
                project.branch = None;
            }
        },
        cx,
    );
}

/// Look for folders that have been moved or deleted.
pub fn check(cx: &mut App) {
    let paths: Vec<_> = list(cx).iter().map(|p| p.path.clone()).collect();
    if paths.is_empty() {
        return;
    }
    let task = cx.background_spawn(async move {
        paths
            .into_iter()
            .filter(|path| !path.is_dir())
            .collect::<HashSet<_>>()
    });
    cx.spawn(async move |cx| {
        let missing = task.await;
        cx.update(|cx| {
            if cx.default_global::<Recent>().missing != missing {
                cx.global_mut::<Recent>().missing = missing;
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

/// "3 days ago".
pub fn ago(elapsed: i64) -> String {
    const HOUR: i64 = 3_600_000;
    let elapsed = elapsed.max(0);
    for (one, many, size) in [
        ("{0} year ago", "{0} years ago", 365 * 24 * HOUR),
        ("{0} month ago", "{0} months ago", 30 * 24 * HOUR),
        ("{0} week ago", "{0} weeks ago", 7 * 24 * HOUR),
        ("{0} day ago", "{0} days ago", 24 * HOUR),
        ("{0} hour ago", "{0} hours ago", HOUR),
    ] {
        let count = elapsed / size;
        if count > 0 {
            return tf(if count == 1 { one } else { many }, &[&count.to_string()]);
        }
    }
    match elapsed / 60_000 {
        0 => t("just now").into(),
        minutes => tf("{0} min ago", &[&minutes.to_string()]),
    }
}
