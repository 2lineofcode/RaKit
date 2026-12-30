use super::*;

/// The text of hunk `index` in a patch, from its `@@` line on.
pub(super) fn patch_hunk(patch: &str, index: usize) -> Option<&str> {
    let mut starts = std::iter::once(0)
        .chain(patch.match_indices('\n').map(|(at, _)| at + 1))
        .filter(|at| patch[*at..].starts_with("@@ "))
        .skip(index);
    let start = starts.next()?;
    Some(&patch[start..starts.next().unwrap_or(patch.len())])
}

/// `rows` with the unchanged lines before `at` filled in from the changed side, or
/// `None` when `text` no longer matches the diff. `at` past the end means the tail.
pub(super) fn revealed(rows: &[Row], at: usize, text: &str) -> Option<Vec<Row>> {
    let lines: Vec<_> = text
        .split_terminator('\n')
        .map(|line| line.replace('\t', "    "))
        .collect();
    let mut last = [0; 2];
    for row in &rows[..at.min(rows.len())] {
        if let Row::Lines(old, new) = row {
            for (side, cell) in [old, new].into_iter().enumerate() {
                if let Some(cell) = cell {
                    last[side] = cell.line;
                }
            }
        }
    }
    for row in rows {
        if let Row::Lines(_, Some(cell)) = row
            && lines.get((cell.line as usize).checked_sub(1)?) != Some(&cell.text)
        {
            return None;
        }
    }
    // Up to the hunk that follows, or to the end of the file.
    let end = match rows.get(at) {
        Some(Row::Hunk(_)) => {
            let (_, hunk) = diff_rows::hunks(&rows[at..at + 1]).pop()?;
            (hunk.new_start + u32::from(hunk.lines == 0)).saturating_sub(1)
        }
        Some(Row::Lines(..)) => return None,
        None => lines.len() as u32,
    };
    let offset = i64::from(last[0]) - i64::from(last[1]);
    let added = (last[1] + 1..=end).map(|line| {
        let cell = |line: u32| {
            Some(diff_rows::Cell {
                line,
                text: lines.get(line as usize - 1).cloned().unwrap_or_default(),
                changed: false,
                words: Vec::new(),
            })
        };
        Row::Lines(cell((i64::from(line) + offset) as u32), cell(line))
    });
    if end as usize > lines.len() {
        return None;
    }
    let mut all = Vec::with_capacity(rows.len() + end.saturating_sub(last[1]) as usize);
    all.extend(rows[..at.min(rows.len())].iter().cloned());
    all.extend(added);
    all.extend(rows[at.min(rows.len())..].iter().cloned());
    Some(all)
}

impl GitPanel {
    /// The staging a hunk of the change on show offers.
    pub(super) fn hunk_stage(&self) -> Option<&'static str> {
        let Some(crate::git::Opened {
            source: crate::git::Source::Change { path, group },
            ..
        }) = &self.opened
        else {
            return None;
        };
        let Some(crate::git::Loaded::Changes(changes)) = &self.data else {
            return None;
        };
        let modified = changes.iter().any(|change| {
            change.path == *path && change.group == *group && change.status == "Modified"
        });
        match group.as_str() {
            _ if !modified || self.busy => None,
            "staged" => Some("Unstage hunk"),
            "modified" => Some("Stage hunk"),
            _ => None,
        }
    }

    pub(super) fn stage_hunk(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(crate::git::Opened {
            source: crate::git::Source::Change { path, group },
            ..
        }) = &self.opened
        else {
            return;
        };
        let Some(hunk) = patch_hunk(&self.patch, index) else {
            return;
        };
        let (path, group, hunk) = (path.clone(), group.clone(), hunk.to_owned());
        self.keep_scroll = Some((path.clone(), group.clone(), self.diff_y));
        self.write(cx, move |repo, stop| match repo {
            git::Repository::Local(cwd) => git::staging::hunk(cwd, &path, &group, &hunk, stop),
            git::Repository::Remote(remote) => remote.stage_hunk(&path, &group, &hunk, stop),
        });
    }

    /// Show the unchanged lines behind the bar at `row`.
    pub(super) fn reveal_lines(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(crate::git::Opened {
            source: crate::git::Source::Change { path, group },
            ..
        }) = &self.opened
        else {
            return;
        };
        let (path, group) = (path.clone(), group.clone());
        let target = self.target.clone();
        let shown = self.rows.clone();
        let stop = Arc::<AtomicBool>::default();
        let job = cx.background_spawn(async move {
            match target.repository() {
                Some(git::Repository::Local(cwd)) => git::file::contents(cwd, &path, &group, &stop),
                Some(git::Repository::Remote(remote)) => remote.git_contents(&path, &group, &stop),
                None => Err("Waiting for the shell directory.".into()),
            }
        });
        // A newer diff or click replaces this task, which drops its result.
        self.reveal_job = Some(cx.spawn(async move |this, cx| {
            let text = job.await;
            let _ = this.update(cx, |panel, cx| {
                if !Arc::ptr_eq(&panel.rows, &shown) {
                    return;
                }
                match text.and_then(|text| panel.insert_lines(row, &text)) {
                    Ok(()) => panel.color_diff(cx),
                    Err(error) => panel.error = Some(error),
                }
                cx.notify();
            });
        }));
    }

    /// Put the lines of `text`, the changed side, that are missing before `row`.
    fn insert_lines(&mut self, row: usize, text: &str) -> Result<(), String> {
        let Some(rows) = self.rows.as_ref() else {
            return Ok(());
        };
        let rows =
            revealed(rows, row, text).ok_or("Git changes have changed. Refresh the list.")?;
        self.whole |= row == self.rows.as_ref().as_ref().map_or(0, Vec::len);
        self.diff = Arc::new(Doc::new(&rows, self.whole));
        self.diff_change = None;
        self.rows = Arc::new(Some(rows));
        Ok(())
    }
}
