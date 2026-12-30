use super::*;

/// Git names files under the resolved work tree, while the tree shows the folder
/// as the shell spelled it (`/tmp` rather than `/private/tmp`). `real` is the
/// resolved form of `root`, on whichever machine holds them.
fn under_shown_root<T>(changes: Vec<(String, T)>, real: &Path, root: &str) -> Vec<(String, T)> {
    changes
        .into_iter()
        .map(|(path, change)| match Path::new(&path).strip_prefix(real) {
            Ok(rest) => (
                Path::new(root).join(rest).to_string_lossy().into_owned(),
                change,
            ),
            Err(_) => (path, change),
        })
        .collect()
}

impl Explorer {
    /// Read Git status off the main thread to color changed files and their folders.
    pub fn refresh_marks(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let remote = self.remote.clone();
        let cwd = root.clone();
        let scope = self.scope.clone();
        let stop = scope.clone();
        let job = cx.background_spawn(async move {
            let changes = match &remote {
                Some(target) => rakit_terminal::git::changed_paths_in(
                    rakit_terminal::git::Repository::Remote(target),
                    &stop,
                ),
                None => rakit_terminal::git::changed_paths(&cwd, &stop),
            }
            .unwrap_or_default();
            if changes.is_empty() {
                return changes;
            }
            let real = match &remote {
                Some(target) => target.resolved_cwd(&stop).ok().map(PathBuf::from),
                None => std::fs::canonicalize(&cwd).ok(),
            };
            match real {
                Some(real) => under_shown_root(changes, &real, &cwd),
                None => changes,
            }
        });
        cx.spawn(async move |this, cx| {
            let changes = job.await;
            let _ = this.update(cx, |this, cx| {
                if scope.load(Ordering::Acquire) {
                    return;
                }
                this.marks.clear();
                for (path, change) in changes {
                    let mark = match change.status.as_str() {
                        "Untracked" | "Added" | "Copied" => Mark::Added,
                        "Deleted" | "Unmerged" => Mark::Deleted,
                        "Ignored" => {
                            // Dimmed by itself; its parents are not changed by it.
                            this.marks.insert(path, Mark::Ignored);
                            continue;
                        }
                        _ => Mark::Modified,
                    };
                    let mut parent = Path::new(&path).parent();
                    while let Some(folder) = parent.filter(|folder| folder.starts_with(&root)) {
                        let slot = this
                            .marks
                            .entry(folder.to_string_lossy().into_owned())
                            .or_insert(mark);
                        *slot = (*slot).max(mark);
                        parent = folder.parent();
                    }
                    let slot = this.marks.entry(path).or_insert(mark);
                    *slot = (*slot).max(mark);
                }
                cx.notify();
            });
        })
        .detach();
    }
}
