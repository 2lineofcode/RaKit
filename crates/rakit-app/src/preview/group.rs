//! File panes belonging to one terminal. Only local paths and layout go to disk.
use super::*;
use crate::workspace::state::{Anchor, Dock, Preview, Side};

const MAX_FILE_PANES: usize = 16;

pub(crate) struct Slot {
    pub dock: Dock,
    pub pane: Entity<FilePreview>,
}

#[derive(Default)]
pub(crate) struct PreviewGroup {
    pub slots: Vec<Slot>,
    current: Option<EntityId>,
    active: bool,
    hidden: bool,
}

impl EventEmitter<Event> for PreviewGroup {}

impl PreviewGroup {
    pub fn new(_: &mut Context<Self>) -> Self {
        Self::default()
    }

    fn add(&mut self, dock: Dock, cx: &mut Context<Self>) -> Entity<FilePreview> {
        let pane = cx.new(FilePreview::new);
        pane.update(cx, |p, _| p.active = self.active && !self.hidden);
        cx.observe(&pane, |this, pane, cx| {
            if pane.read(cx).open.is_none() && !pane.read(cx).has_drafts(cx) {
                this.detach(pane.entity_id());
                if let Some(next) = this.current(cx).cloned() {
                    this.activate(next.entity_id(), cx);
                }
            }
            cx.notify();
        })
        .detach();
        cx.subscribe(&pane, |this, pane, event: &Event, cx| {
            if matches!(event, Event::TabSelected(_)) {
                this.mark_current(pane.entity_id(), cx);
            }
            cx.emit(event.clone());
        })
        .detach();
        self.slots.push(Slot {
            dock,
            pane: pane.clone(),
        });
        pane
    }

    // Children stay where their parent used to be, including when it moves next to a child.
    fn detach(&mut self, id: EntityId) -> Option<Slot> {
        let index = self
            .slots
            .iter()
            .position(|slot| slot.pane.entity_id() == id)?;
        let slot = self.slots.remove(index);
        for other in &mut self.slots {
            if other.dock.at == Anchor::File(slot.dock.id) {
                other.dock.at = slot.dock.at;
            }
        }
        if self.current == Some(id) {
            self.current = None;
        }
        Some(slot)
    }

    fn next_id(&self) -> u32 {
        (0..)
            .find(|id| !self.slots.iter().any(|s| s.dock.id == *id))
            .unwrap()
    }

    pub fn visible<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a Slot> {
        self.slots
            .iter()
            .filter(move |s| !self.hidden && s.pane.read(cx).open.is_some())
    }

    fn current(&self, cx: &App) -> Option<&Entity<FilePreview>> {
        self.slots
            .iter()
            .map(|s| &s.pane)
            .filter(|p| p.read(cx).open.is_some())
            .max_by_key(|p| (p.read(cx).expanded, Some(p.entity_id()) == self.current))
    }

    fn mark_current(&mut self, id: EntityId, cx: &mut Context<Self>) {
        self.current = Some(id);
        for slot in &self.slots {
            slot.pane
                .update(cx, |p, cx| p.primary = cx.entity_id() == id);
        }
    }

    pub fn activate(&mut self, id: EntityId, cx: &mut Context<Self>) {
        if self.current == Some(id) {
            return;
        }
        self.mark_current(id, cx);
        if let Some(path) = self.path(cx) {
            cx.emit(Event::TabSelected(path));
        }
        cx.notify();
    }

    pub fn path(&self, cx: &App) -> Option<String> {
        self.current(cx)?.read(cx).path()
    }

    pub fn input_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.current(cx)?.read(cx).input_focus(cx)
    }

    pub fn covers_terminal(&self, cx: &App) -> bool {
        self.visible(cx).any(|s| s.pane.read(cx).expanded)
    }

    pub fn has_drafts(&self, cx: &App) -> bool {
        self.slots.iter().any(|s| s.pane.read(cx).has_drafts(cx))
    }

    pub fn has_edits_under(&self, remote: Option<&RemoteTarget>, path: &str, cx: &App) -> bool {
        self.slots
            .iter()
            .any(|s| s.pane.read(cx).has_edits_under(remote, path, cx))
    }

    pub fn forget(
        &self,
        remote: Option<&RemoteTarget>,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for slot in &self.slots {
            slot.pane
                .update(cx, |p, cx| p.forget(remote, path, window, cx));
        }
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        self.active = active;
        for slot in &self.slots {
            slot.pane
                .update(cx, |p, _| p.set_active(active && !self.hidden));
        }
    }

    pub fn set_agent(&self, agent: Option<Host>, cx: &mut Context<Self>) {
        for slot in &self.slots {
            slot.pane.update(cx, |p, _| p.agent = agent.clone());
        }
    }

    pub fn send_failed(&self, error: &str, cx: &mut Context<Self>) {
        if let Some(p) = self.current(cx).cloned() {
            p.update(cx, |p, cx| p.send_failed(error, cx));
        }
    }

    pub fn matches_remote(&self, target: &RemoteTarget, cx: &App) -> bool {
        self.slots
            .iter()
            .any(|s| s.pane.read(cx).matches_remote(target))
    }

    pub fn update_remote(&self, target: RemoteTarget, window: &mut Window, cx: &mut Context<Self>) {
        for slot in &self.slots {
            slot.pane
                .update(cx, |p, cx| p.update_remote(target.clone(), window, cx));
        }
    }

    pub fn clear_scope(&self, cx: &mut Context<Self>) {
        for slot in &self.slots {
            slot.pane.update(cx, |p, cx| p.clear_scope(cx));
        }
    }

    pub fn set_local_context(&self, cx: &mut Context<Self>) {
        for slot in &self.slots {
            slot.pane.update(cx, |p, cx| p.set_local_context(cx));
        }
    }

    pub fn restore(&self, cx: &mut Context<Self>) {
        for slot in &self.slots {
            if slot.pane.read(cx).expanded {
                slot.pane.update(cx, |p, cx| p.restore(cx));
            }
        }
    }

    pub fn toggle_visible(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(pane) = self.current(cx).cloned() else {
            return false;
        };
        self.hidden = !self.hidden;
        self.set_active(self.active, cx);
        if !self.hidden {
            pane.update(cx, |p, cx| p.focus_body(window, cx));
        }
        cx.notify();
        !self.hidden
    }

    fn destination(&mut self, key: &str, cx: &mut Context<Self>) -> Entity<FilePreview> {
        if self.hidden {
            self.hidden = false;
            self.set_active(self.active, cx);
        }
        let pane = self
            .slots
            .iter()
            .find(|s| {
                let p = s.pane.read(cx);
                p.tabs.iter().any(|tab| tab.key == key) || p.drafts.contains_key(key)
            })
            .map(|s| s.pane.clone())
            .or_else(|| self.current(cx).cloned())
            .unwrap_or_else(|| {
                self.add(
                    Dock {
                        id: self.next_id(),
                        ..Default::default()
                    },
                    cx,
                )
            });
        if !pane.read(cx).expanded {
            self.restore(cx);
        }
        self.mark_current(pane.entity_id(), cx);
        pane
    }

    pub fn open(
        &mut self,
        root: String,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.destination(&path, cx)
            .update(cx, |p, cx| p.open(root, path, window, cx));
    }

    pub fn open_remote(
        &mut self,
        remote: RemoteTarget,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.destination(&remote.draft_key(&path), cx)
            .update(cx, |p, cx| p.open_remote(remote, path, window, cx));
    }

    pub fn saved_view(&self, cx: &App) -> Option<Preview> {
        let mut saved = self.slots.iter().filter_map(|slot| {
            let mut view = slot.pane.read(cx).saved_view()?;
            view.dock = slot.dock;
            view.dock.focused = self.current == Some(slot.pane.entity_id());
            view.hidden = self.hidden;
            Some(view)
        });
        let mut first = saved.next()?;
        first.peers = saved.collect();
        Some(first)
    }

    pub fn restore_view(
        &mut self,
        mut saved: Preview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hidden = saved.hidden;
        let peers = std::mem::take(&mut saved.peers);
        let mut seen = HashSet::new();
        for mut view in std::iter::once(saved).chain(peers).take(MAX_FILE_PANES) {
            if explorer::validate(&view.root, &view.path).is_err()
                || seen.contains(&view.path)
                || self.slots.iter().any(|s| s.dock.id == view.dock.id)
            {
                continue;
            }
            if let Anchor::File(parent) = view.dock.at
                && !self.slots.iter().any(|s| s.dock.id == parent)
            {
                view.dock.at = Anchor::Root;
            }
            view.files.retain(|(root, path, _)| {
                explorer::validate(root, path).is_ok() && seen.insert(path.clone())
            });
            seen.insert(view.path.clone());
            view.hidden = false;
            view.peers.clear();
            let pane = self.add(view.dock, cx);
            if view.dock.focused || self.current.is_none() {
                self.current = Some(pane.entity_id());
            }
            pane.update(cx, |p, cx| p.restore_view(view, window, cx));
        }
        if let Some(id) = self.current {
            self.mark_current(id, cx);
        }
        cx.notify();
    }

    pub fn drop_file(
        &mut self,
        drag: &DraggedFileTab,
        at: Anchor,
        side: Option<Side>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.slots.iter().find(|s| s.pane.entity_id() == drag.owner) else {
            return;
        };
        let source = slot.pane.clone();
        let target = self
            .slots
            .iter()
            .find(|s| Anchor::File(s.dock.id) == at)
            .map(|s| s.pane.clone());
        let Some(index) = source.read(cx).tabs.iter().position(|t| t.key == drag.key) else {
            return;
        };
        let dest = if let Some(side) = side {
            if drag.whole || source.read(cx).tabs.len() == 1 {
                if target.as_ref() == Some(&source) {
                    return;
                }
                let mut moved = self.detach(drag.owner).unwrap();
                moved.dock.at = at;
                moved.dock.side = side;
                self.slots.push(moved);
                self.restore(cx);
                self.activate(drag.owner, cx);
                cx.notify();
                return;
            }
            if source.read(cx).saving.contains(&drag.key) || self.slots.len() >= MAX_FILE_PANES {
                return;
            }
            self.add(
                Dock {
                    id: self.next_id(),
                    at,
                    side,
                    focused: true,
                },
                cx,
            )
        } else {
            let Some(target) = target else { return };
            if drag.whole {
                return;
            }
            if target == source {
                source.update(cx, |p, cx| {
                    if let Some(key) = p.tab_at(window.mouse_position()) {
                        p.move_tab(&drag.key, &key, cx);
                    }
                });
                return;
            }
            if source.read(cx).saving.contains(&drag.key) {
                return;
            }
            target
        };
        self.restore(cx);
        self.mark_current(dest.entity_id(), cx);
        let (tab, draft) = source.update(cx, |p, cx| {
            let active = p
                .open
                .as_ref()
                .is_some_and(|o| o.source.key(&o.path) == drag.key);
            if active {
                p.stash(cx);
            }
            let mut tab = p.tabs.remove(index);
            if active {
                tab.editor = p.editor.take().or(tab.editor);
                tab.rendered = p.rendered;
                p.discard(cx);
                if !p.tabs.is_empty() {
                    p.select_tab(index.min(p.tabs.len() - 1), window, cx);
                }
            }
            cx.notify();
            (tab, p.drafts.remove(&drag.key))
        });
        dest.update(cx, |p, cx| {
            if let Some(draft) = draft {
                p.drafts.insert(tab.key.clone(), draft);
            }
            let index = p
                .tab_at(window.mouse_position())
                .and_then(|key| p.tabs.iter().position(|t| t.key == key))
                .unwrap_or(p.tabs.len());
            p.tabs.insert(index, tab);
            p.select_tab(index, window, cx);
        });
        cx.notify();
    }
}
