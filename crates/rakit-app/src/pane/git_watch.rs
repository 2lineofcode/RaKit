use super::Pane;
use async_channel::{Sender, WeakSender, bounded};
use gpui::{App, AppContext, Context, Entity, Global, Subscription, WeakEntity};
use notify::{Config, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher};
use rakit_terminal::git::{Summary, summary};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub(super) struct Watch {
    cwd: String,
    repo: Entity<Repo>,
    _subscription: Subscription,
}

#[derive(Default)]
struct Repos(HashMap<String, WeakEntity<Repo>>);
impl Global for Repos {}

struct Repo {
    refresh: Sender<()>,
    summary: Option<Summary>,
    _updates: gpui::Task<()>,
}

impl Pane {
    pub fn refresh_git(&mut self, cwd: Option<String>, cx: &mut Context<Self>) {
        let remote = self.remote_tools();
        if remote.is_none()
            && let Some(watch) = &self.git_watch
            && Some(&watch.cwd) == cwd.as_ref()
        {
            let _ = watch.repo.read(cx).refresh.try_send(());
            return;
        }
        // Keep the shared watcher alive while resolving a cd within this worktree.
        let previous = self.git_watch.take().map(|watch| watch.repo);
        if previous.is_none() || remote.is_some() || cwd.is_none() {
            self.git_summary = None;
        }
        self._git = cx.spawn(async move |this, cx| {
            if let Some(target) = remote {
                let summary = cx
                    .background_spawn(
                        async move { target.git_summary(&AtomicBool::new(false)).ok() },
                    )
                    .await;
                let _ = this.update(cx, |pane, cx| {
                    pane.git_summary = summary;
                    cx.notify();
                });
            } else if let Some(cwd) = cwd {
                let paths = cx
                    .background_spawn(async move {
                        summary::watch_paths(&cwd, &AtomicBool::new(false))
                            .map(|paths| (cwd, paths))
                    })
                    .await;
                let _ = this.update(cx, |pane, cx| {
                    if let Some((cwd, (root, git))) = paths {
                        let repo = shared_repo(root, git, cx);
                        pane.git_summary = repo.read(cx).summary.clone();
                        let subscription = cx.observe(&repo, |pane, repo, cx| {
                            pane.git_summary = repo.read(cx).summary.clone();
                            cx.notify();
                        });
                        pane.git_watch = Some(Watch {
                            cwd,
                            repo,
                            _subscription: subscription,
                        });
                    } else {
                        pane.git_summary = None;
                    }
                    cx.notify();
                });
                drop(previous);
            }
        });
    }
}

fn shared_repo(root: String, git: String, cx: &mut App) -> Entity<Repo> {
    let repos = &mut cx.default_global::<Repos>().0;
    repos.retain(|_, repo| repo.upgrade().is_some());
    if let Some(repo) = repos.get(&root).and_then(WeakEntity::upgrade) {
        return repo;
    }
    let repo = cx.new(|cx: &mut Context<Repo>| {
        let (refresh, requests) = bounded(1);
        let (send, results) = bounded(1);
        // Only panes keep the sender alive. The last close releases the watcher off the UI thread.
        let weak = refresh.downgrade();
        let executor = cx.background_executor().clone();
        let path = root.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        cx.on_release(move |repo, _| {
            cancel.store(true, Ordering::Release);
            repo.refresh.close();
        })
        .detach();
        cx.background_spawn(async move {
            let outputs = Arc::new(Outputs::default());
            let watcher = watch(Path::new(&path), Path::new(&git), weak, outputs.clone()).ok();
            loop {
                if requests.is_closed() {
                    break;
                }
                if watcher.is_some() {
                    outputs.update(&path, &stop);
                }
                let value = summary::inspect(&path, &stop).ok();
                if send.send(value).await.is_err() || requests.recv().await.is_err() {
                    break;
                }
                // Coalesce bursts, but don't starve edits during a continuous build.
                for _ in 0..10 {
                    executor.timer(Duration::from_millis(300)).await;
                    if requests.try_recv().is_err() {
                        break;
                    }
                }
            }
        })
        .detach();
        let updates = cx.spawn(async move |this, cx| {
            while let Ok(value) = results.recv().await {
                if this
                    .update(cx, |repo, cx| {
                        if repo.summary != value {
                            repo.summary = value;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Repo {
            refresh,
            summary: None,
            _updates: updates,
        }
    });
    cx.default_global::<Repos>()
        .0
        .insert(root, repo.downgrade());
    repo
}

#[derive(Default)]
struct Outputs {
    paths: Mutex<Vec<PathBuf>>,
    current: AtomicBool,
}

impl Outputs {
    fn update(&self, root: &str, stop: &AtomicBool) {
        if !self.current.swap(true, Ordering::AcqRel) {
            let paths = summary::ignored_outputs(root, stop);
            *self.paths.lock().unwrap() = paths;
        }
    }
}

fn watch(
    root: &Path,
    git: &Path,
    refresh: WeakSender<()>,
    outputs: Arc<Outputs>,
) -> notify::Result<RecommendedWatcher> {
    let metadata = git.to_owned();
    let rules = [
        root.join(".gitignore"),
        git.join("index"),
        git.join("info/exclude"),
        git.join("config"),
    ];
    let config = Config::default()
        .with_fsevent_latency(Duration::from_millis(75))
        .with_follow_symlinks(false)
        .with_event_kinds(EventKindMask::CORE);
    let mut watcher = RecommendedWatcher::new(
        move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            if event.need_rescan() || event.paths.iter().any(|path| rules.contains(path)) {
                outputs.current.store(false, Ordering::Release);
            } else {
                let ignored = outputs.paths.lock().unwrap();
                if !event.paths.iter().any(|path| {
                    relevant(path, &metadata) && !ignored.iter().any(|dir| path.starts_with(dir))
                }) {
                    return;
                }
            }
            if let Some(sender) = refresh.upgrade() {
                let _ = sender.try_send(());
            }
        },
        config,
    )?;
    watcher.watch(root, RecursiveMode::Recursive)?;
    if !git.starts_with(root) {
        watcher.watch(git, RecursiveMode::NonRecursive)?;
    }
    Ok(watcher)
}

fn relevant(path: &Path, git: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(git) else {
        return true;
    };
    matches!(
        relative.to_str(),
        Some("" | "HEAD" | "index" | "packed-refs" | "info/exclude")
    ) || relative.starts_with("refs/heads")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Instant};

    #[test]
    fn git_reads_and_ignored_builds_do_not_schedule_refreshes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let cwd = root.to_str().unwrap();
        assert!(
            rakit_terminal::git::command(cwd)
                .args(["init", "--quiet"])
                .status()
                .unwrap()
                .success()
        );
        let (refresh, requests) = bounded(1);
        fs::write(root.join(".gitignore"), "target/\n").unwrap();
        let outputs = Arc::new(Outputs::default());
        outputs.update(cwd, &AtomicBool::new(false));
        let _watcher = watch(&root, &root.join(".git"), refresh.downgrade(), outputs).unwrap();
        fs::create_dir(root.join("target")).unwrap();
        for n in 0..100 {
            fs::write(root.join(format!("target/{n}")), "output").unwrap();
        }
        summary::inspect(cwd, &AtomicBool::new(false)).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        assert!(requests.is_empty());
    }

    #[gpui::test]
    fn shares_worktree_and_follows_external_changes(cx: &mut gpui::TestAppContext) {
        // Native filesystem events arrive on a separate thread.
        cx.executor().allow_parking();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let cwd = root.to_str().unwrap();
        let git = |args: &[&str]| {
            assert!(
                rakit_terminal::git::command(cwd)
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        git(&["init", "--quiet"]);
        fs::create_dir(root.join("nested")).unwrap();
        let open = |cwd: &str, cx: &mut gpui::TestAppContext| {
            let (path, metadata) = summary::watch_paths(cwd, &AtomicBool::new(false)).unwrap();
            cx.update(|cx| shared_repo(path, metadata, cx))
        };
        let repo = open(cwd, cx);
        let other = open(root.join("nested").to_str().unwrap(), cx);
        assert_eq!(repo.entity_id(), other.entity_id());
        cx.run_until_parked();
        let current =
            |cx: &mut gpui::TestAppContext| cx.update(|cx| repo.read(cx).summary.clone().unwrap());
        assert_eq!(current(cx).files, 0);
        let wait = |cx: &mut gpui::TestAppContext, predicate: fn(&Summary) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !predicate(&current(cx)) {
                assert!(Instant::now() < deadline, "{:?}", current(cx));
                std::thread::sleep(Duration::from_millis(20));
                cx.run_until_parked();
                cx.executor().advance_clock(Duration::from_millis(300));
            }
        };
        let file = root.join("nested/file");
        fs::write(&file, "edited").unwrap();
        wait(cx, |s| s.files == 1);
        git(&["symbolic-ref", "HEAD", "refs/heads/external"]);
        wait(cx, |s| s.branch == "external");
        fs::remove_file(file).unwrap();
        wait(cx, |s| s.files == 0);
        let rules = root.join(".gitignore");
        fs::write(&rules, "target/\n").unwrap();
        fs::create_dir(root.join("target")).unwrap();
        fs::write(root.join("target/output"), "generated").unwrap();
        wait(cx, |s| s.files == 1);
        fs::write(&rules, "").unwrap();
        wait(cx, |s| s.files == 2);
        fs::write(root.join("target/second"), "generated").unwrap();
        wait(cx, |s| s.files == 3);
        fs::write(&rules, "target/\n").unwrap();
        wait(cx, |s| s.files == 1);
        git(&["add", "-f", "--", "target/output"]);
        wait(cx, |s| s.files == 2);
        assert!(
            summary::ignored_outputs(cwd, &AtomicBool::new(false))
                .iter()
                .all(|path| path != &root.join("target"))
        );
        let refresh = cx.update(|cx| repo.read(cx).refresh.downgrade());
        let weak = repo.downgrade();
        cx.update(|_| drop((repo, other)));
        cx.run_until_parked();
        assert!(weak.upgrade().is_none());
        assert!(refresh.upgrade().is_none());
    }
}
