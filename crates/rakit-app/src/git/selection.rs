use super::{Branch, GitPanel, Loaded, Menu, Picked, Tab, date, history};
use gpui::*;

#[derive(Default)]
pub(super) struct Selection {
    pub(super) marked: Vec<String>,
    anchor: Option<String>,
    cursor: Option<String>,
}

impl Selection {
    fn choose(&mut self, key: &str, order: &[&str], modifiers: Modifiers) {
        let range = self.anchor.as_ref().and_then(|anchor| {
            let from = order.iter().position(|row| row == anchor)?;
            let to = order.iter().position(|row| *row == key)?;
            Some(from.min(to)..=from.max(to))
        });
        if modifiers.shift
            && let Some(range) = range
        {
            self.marked = order[range].iter().map(|key| (*key).to_owned()).collect();
        } else {
            self.anchor = Some(key.to_owned());
            if modifiers.platform {
                if let Some(index) = self.marked.iter().position(|row| row == key) {
                    self.marked.remove(index);
                } else {
                    self.marked.push(key.to_owned());
                }
            } else {
                self.marked = vec![key.to_owned()];
            }
        }
        self.cursor = Some(key.to_owned());
    }

    pub(super) fn collapse(&mut self) -> bool {
        if self.marked.len() <= 1 {
            return false;
        }
        self.marked = self.cursor.iter().cloned().collect();
        self.anchor = self.cursor.clone();
        true
    }
}

#[derive(Clone)]
pub(super) enum Row {
    Commit(Picked),
    Branch(Branch),
}

impl Row {
    fn key(&self) -> &str {
        match self {
            Self::Commit(commit) => &commit.hash,
            Self::Branch(branch) => &branch.reference,
        }
    }

    pub(super) fn menu(self, at: Point<Pixels>) -> Menu {
        match self {
            Self::Commit(commit) => Menu::Commit(at, commit),
            Self::Branch(branch) => Menu::Branch(at, branch),
        }
    }
}

impl Picked {
    pub(super) fn from_commit(commit: &history::Entry, stash: bool) -> Self {
        Self {
            hash: commit.hash.clone(),
            subject: commit.subject.clone(),
            author: commit.author.clone(),
            timestamp: commit.timestamp,
            refs: commit
                .refs
                .iter()
                .map(|reference| reference.name.clone())
                .collect(),
            stash,
        }
    }
}

impl GitPanel {
    pub(super) fn visible_branches(&self, cx: &App) -> Vec<&Branch> {
        let Some(Loaded::Branches(branches)) = &self.data else {
            return Vec::new();
        };
        let query = self.typed(cx).to_lowercase();
        let mut shown: Vec<_> = branches
            .iter()
            .filter(|branch| branch.name.to_lowercase().contains(&query))
            .collect();
        shown.sort_by_key(|branch| branch.remote);
        shown
    }

    fn list_rows(&self, catalog: bool, cx: &App) -> Vec<Row> {
        if catalog {
            return self
                .visible_branches(cx)
                .into_iter()
                .cloned()
                .map(Row::Branch)
                .collect();
        }
        let page = match &self.data {
            Some(Loaded::History(page) | Loaded::Stashes(page)) => Some(page),
            Some(Loaded::Branches(_)) => self.tip_history.as_ref(),
            _ => None,
        };
        page.into_iter()
            .flat_map(|page| &page.commits)
            .map(|commit| Row::Commit(Picked::from_commit(commit, self.tab == Tab::Stashes)))
            .collect()
    }

    pub(super) fn selected_rows(&self, catalog: bool, cx: &App) -> Vec<Row> {
        let selection = if catalog {
            &self.branch_selection
        } else {
            &self.commit_selection
        };
        self.list_rows(catalog, cx)
            .into_iter()
            .filter(|row| selection.marked.iter().any(|key| key == row.key()))
            .collect()
    }

    pub(super) fn select_row(
        &mut self,
        row: Row,
        modifiers: Modifiers,
        menu: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let catalog = matches!(row, Row::Branch(_));
        if catalog {
            &self.catalog_focus
        } else {
            &self.commits_focus
        }
        .focus(window, cx);
        let rows = self.list_rows(catalog, cx);
        let order: Vec<_> = rows.iter().map(Row::key).collect();
        if !order.contains(&row.key()) {
            return;
        }
        let selection = if catalog {
            &mut self.branch_selection
        } else {
            &mut self.commit_selection
        };
        let key = row.key();
        if menu.is_none() || !selection.marked.iter().any(|marked| marked == key) {
            selection.choose(
                key,
                &order,
                if self.tab == Tab::Stashes {
                    Modifiers::default()
                } else {
                    modifiers
                },
            );
        } else {
            selection.cursor = Some(key.to_owned());
        }
        if let Some(at) = menu {
            self.menu = Some(row.clone().menu(at));
        }
        match row {
            Row::Commit(commit) => self.pick_commit(commit, cx),
            Row::Branch(branch) => {
                if self
                    .tip
                    .as_ref()
                    .is_none_or(|tip| tip.reference != branch.reference || tip.hash != branch.hash)
                {
                    self.open_branch(branch, cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn list_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let catalog = self.catalog_focus.is_focused(window);
        if self.ask.is_some()
            || self.menu.is_some()
            || !(catalog || self.commits_focus.is_focused(window))
        {
            return;
        }
        let key = &event.keystroke;
        let rows = self.list_rows(catalog, cx);
        if rows.is_empty() {
            return;
        }
        let selection = if catalog {
            &mut self.branch_selection
        } else {
            &mut self.commit_selection
        };
        let cursor = rows
            .iter()
            .position(|row| selection.cursor.as_deref() == Some(row.key()));
        let modifiers = key.modifiers;
        if self.tab != Tab::Stashes && modifiers.platform && key.key == "a" {
            selection.marked = rows.iter().map(|row| row.key().to_owned()).collect();
            selection
                .cursor
                .get_or_insert_with(|| rows[0].key().to_owned());
            selection.anchor.clone_from(&selection.cursor);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        let index = match key.key.as_str() {
            "up" => cursor.map_or(rows.len() - 1, |index| index.saturating_sub(1)),
            "down" => cursor.map_or(0, |index| (index + 1).min(rows.len() - 1)),
            "home" => 0,
            "end" => rows.len() - 1,
            "enter" | "f10" | "context-menu" => cursor.unwrap_or(0),
            _ => return,
        };
        if key.key == "f10" && !modifiers.shift {
            return;
        }
        let scroll = if !catalog && self.tab == Tab::Branches {
            &self.branch_scroll
        } else {
            &self.list_scroll
        };
        let mut previous = None;
        let headings = rows[..=index]
            .iter()
            .filter(|row| {
                let heading = match row {
                    Row::Commit(commit) => date::heading(commit.timestamp),
                    Row::Branch(branch) => branch.remote.to_string(),
                };
                previous.replace(heading.clone()).as_ref() != Some(&heading)
            })
            .count();
        let item = index + headings + usize::from(!catalog);
        scroll.scroll_to_item(item);
        let menu = matches!(key.key.as_str(), "f10" | "context-menu").then(|| {
            scroll
                .bounds_for_item(item)
                .map_or(scroll.bounds().origin, |bounds| bounds.origin)
        });
        cx.stop_propagation();
        self.select_row(
            rows[index].clone(),
            if menu.is_some() {
                Modifiers::default()
            } else {
                modifiers
            },
            menu,
            window,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Modifiers, Selection};

    #[test]
    fn ranges_keep_anchor_and_toggle_preserves_other_rows() {
        let order = ["one", "two", "three", "four"];
        let mut selection = Selection::default();
        selection.choose("two", &order, Modifiers::default());
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        selection.choose("four", &order, shift);
        assert_eq!(selection.marked, ["two", "three", "four"]);
        selection.choose("three", &order, shift);
        assert_eq!(selection.marked, ["two", "three"]);
        selection.choose(
            "two",
            &order,
            Modifiers {
                platform: true,
                ..Default::default()
            },
        );
        assert_eq!(selection.marked, ["three"]);
    }
}
