use crate::{
    explorer::Explorer,
    pane::Pane,
    prefs::{self, Prefs},
    store::LayoutStore,
};
use gpui::{prelude::*, *};
use gpui_kit::component::{ResizableState, h_resizable, resizable_panel, v_resizable};
use rakit_core::{DataDir, layout};
use rakit_terminal::{Size, Terminal, Worker};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    rc::Rc,
};

const MAX_PANES: usize = 16;
const MAX_PER_TAB: usize = 4;
const FIRST_SIZE: Size = Size {
    cols: 100,
    rows: 36,
};

actions!(
    terminal_workspace,
    [
        NewTab,
        ClosePane,
        CloseTab,
        NextTab,
        PreviousTab,
        SplitRight,
        SplitDown,
        NextPane,
        PreviousPane,
        FocusLeft,
        FocusRight,
        FocusUp,
        FocusDown,
        FocusComposer,
        ToggleExplorer,
        FindTerminal,
        Maximize,
        FontIncrease,
        FontDecrease,
        ClearTerminal,
    ]
);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = terminal_workspace, no_json)]
pub struct SelectTab(pub usize);

/// Key bindings for the ported actions, from the RaKit catalog plus user overrides.
pub fn bindings(map: &BTreeMap<String, Vec<String>>, cx: &App) -> Vec<KeyBinding> {
    let mut bindings = Vec::new();
    for (action, chords) in map {
        for chord in chords {
            let chord = chord.as_str();
            macro_rules! bind {
                ($value:expr) => {
                    // A malformed user chord is skipped instead of aborting startup.
                    bindings.extend(KeyBinding::load(
                        chord,
                        Box::new($value),
                        None,
                        false,
                        None,
                        cx,
                    ))
                };
            }
            match action.as_str() {
                "terminal:new-tab" => bind!(NewTab),
                "workspace:close" => bind!(ClosePane),
                "terminal:close-tab" => bind!(CloseTab),
                "terminal:next-tab" => bind!(NextTab),
                "terminal:previous-tab" => bind!(PreviousTab),
                "terminal:split-right" => bind!(SplitRight),
                "terminal:split-down" => bind!(SplitDown),
                "terminal:next-pane" => bind!(NextPane),
                "terminal:previous-pane" => bind!(PreviousPane),
                "terminal:pane-left" => bind!(FocusLeft),
                "terminal:pane-right" => bind!(FocusRight),
                "terminal:pane-up" => bind!(FocusUp),
                "terminal:pane-down" => bind!(FocusDown),
                "terminal:maximize" => bind!(Maximize),
                "terminal:focus" => bind!(FocusComposer),
                "terminal:explorer" => bind!(ToggleExplorer),
                "terminal:find" => bind!(FindTerminal),
                "terminal:clear" => bind!(ClearTerminal),
                "terminal:font-increase" => bind!(FontIncrease),
                "terminal:font-decrease" => bind!(FontDecrease),
                name => {
                    if let Some(number) = name
                        .strip_prefix("terminal:tab-")
                        .and_then(|number| number.parse::<usize>().ok())
                        .filter(|number| (1..=10).contains(number))
                    {
                        bind!(SelectTab(number - 1));
                    }
                }
            }
        }
    }
    bindings
}

#[derive(Clone, Copy)]
enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone)]
enum Layout {
    Pane(EntityId),
    /// Axis, persisted node id, initial first-panel ratio, sizes, children.
    Split(
        Axis,
        u32,
        f32,
        Entity<ResizableState>,
        Box<Layout>,
        Box<Layout>,
    ),
}

impl Layout {
    fn ids(&self, into: &mut Vec<EntityId>) {
        match self {
            Self::Pane(id) => into.push(*id),
            Self::Split(.., first, second) => {
                first.ids(into);
                second.ids(into);
            }
        }
    }

    fn panes(&self) -> Vec<EntityId> {
        let mut ids = Vec::new();
        self.ids(&mut ids);
        ids
    }

    fn insert(
        &mut self,
        target: EntityId,
        id: EntityId,
        axis: Axis,
        node: u32,
        state: &Entity<ResizableState>,
    ) -> bool {
        match self {
            Self::Pane(current) if *current == target => {
                *self = Self::Split(
                    axis,
                    node,
                    0.5,
                    state.clone(),
                    Box::new(Self::Pane(target)),
                    Box::new(Self::Pane(id)),
                );
                true
            }
            Self::Pane(_) => false,
            Self::Split(.., first, second) => {
                first.insert(target, id, axis, node, state)
                    || second.insert(target, id, axis, node, state)
            }
        }
    }

    fn remove(&self, ids: &[EntityId]) -> Option<Self> {
        match self {
            Self::Pane(id) => (!ids.contains(id)).then_some(Self::Pane(*id)),
            Self::Split(axis, node, ratio, state, first, second) => {
                match (first.remove(ids), second.remove(ids)) {
                    (Some(first), Some(second)) => Some(Self::Split(
                        *axis,
                        *node,
                        *ratio,
                        state.clone(),
                        Box::new(first),
                        Box::new(second),
                    )),
                    (first, second) => first.or(second),
                }
            }
        }
    }

    /// Current first-panel share, or the initial one before the first layout.
    fn ratio(initial: f32, state: &Entity<ResizableState>, cx: &App) -> f32 {
        if let [left, right] = state.read(cx).sizes().as_slice()
            && *left + *right > px(0.)
        {
            *left / (*left + *right)
        } else {
            initial
        }
    }

    fn geometry(&self, rect: Bounds<f32>, panes: &mut Vec<(EntityId, Bounds<f32>)>, cx: &App) {
        match self {
            Self::Pane(id) => panes.push((*id, rect)),
            Self::Split(axis, _, initial, state, first, second) => {
                let (mut a, mut b) = (rect, rect);
                let ratio = Self::ratio(*initial, state, cx);
                match axis {
                    Axis::Horizontal => {
                        a.size.width *= ratio;
                        b.size.width -= a.size.width;
                        b.origin.x += a.size.width;
                    }
                    Axis::Vertical => {
                        a.size.height *= ratio;
                        b.size.height -= a.size.height;
                        b.origin.y += a.size.height;
                    }
                }
                first.geometry(a, panes, cx);
                second.geometry(b, panes, cx);
            }
        }
    }
}

struct Tab {
    id: u32,
    name: Option<String>,
    pinned: bool,
    color: Option<String>,
    layout: Layout,
    active: EntityId,
    maximized: bool,
}

struct View {
    id: u32,
    pane: Entity<Pane>,
    _focus: Subscription,
    _output: Task<()>,
    _cwd: Subscription,
}

#[derive(Default)]
pub struct Sessions {
    active: HashMap<EntityId, Worker>,
    retired: Vec<Task<()>>,
    store: Option<LayoutStore>,
}

impl Sessions {
    pub fn with_store(store: Option<LayoutStore>) -> Self {
        Self {
            store,
            ..Self::default()
        }
    }

    pub fn shutdown(&mut self, cx: &mut App) -> Task<()> {
        let active = std::mem::take(&mut self.active);
        let retired = std::mem::take(&mut self.retired);
        for worker in active.values() {
            worker.stop();
        }
        let store = self.store.take();
        cx.background_spawn(async move {
            if let Some(store) = store {
                store.finish();
            }
            for (_, worker) in active {
                worker.join();
            }
            for task in retired {
                task.await;
            }
        })
    }
}

pub struct Workspace {
    tabs: Vec<Tab>,
    active_tab: usize,
    views: HashMap<EntityId, View>,
    sessions: Rc<RefCell<Sessions>>,
    closing: bool,
    error: Option<&'static str>,
    explorer: Entity<Explorer>,
    explorer_visible: bool,
    next_id: u32,
    saved: String,
    _appearance: Subscription,
}

impl Workspace {
    pub fn new(
        sessions: Rc<RefCell<Sessions>>,
        restored: Option<layout::Workspace>,
        notice: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        prefs::apply_appearance(window, cx);
        let appearance = cx.observe_window_appearance(window, |workspace, window, cx| {
            prefs::apply_appearance(window, cx);
            for view in workspace.views.values() {
                view.pane.read(cx).configure(cx);
            }
            cx.refresh_windows();
        });
        let mut workspace = Self {
            tabs: Vec::new(),
            active_tab: 0,
            views: HashMap::new(),
            sessions,
            closing: false,
            error: None,
            explorer: cx.new(|cx| Explorer::new(window, cx)),
            explorer_visible: false,
            next_id: 1,
            saved: String::new(),
            _appearance: appearance,
        };
        if let Some(restored) = restored {
            workspace.restore(restored, window, cx);
        }
        if workspace.tabs.is_empty() {
            workspace.new_tab(window, cx);
        }
        workspace.error = workspace.error.or(notice);
        workspace
    }

    fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id - 1
    }

    fn restore(&mut self, saved: layout::Workspace, window: &mut Window, cx: &mut Context<Self>) {
        for tab in saved.tabs {
            let mut panes = HashMap::new();
            let Some(layout) = self.restore_node(&tab.layout, &mut panes, window, cx) else {
                continue;
            };
            let active = panes
                .get(&tab.active_pane)
                .copied()
                .unwrap_or_else(|| layout.panes()[0]);
            if saved.active_tab == Some(tab.id) {
                self.active_tab = self.tabs.len();
            }
            self.next_id = self.next_id.max(tab.id + 1);
            self.tabs.push(Tab {
                id: tab.id,
                name: tab.name,
                pinned: tab.pinned,
                color: tab.color,
                layout,
                active,
                maximized: tab.zoomed,
            });
        }
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.focus(tab.active, window, cx);
        }
    }

    fn restore_node(
        &mut self,
        node: &layout::Node,
        panes: &mut HashMap<u32, EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Layout> {
        match node {
            layout::Node::Pane { id } => {
                let pane = self.spawn_pane(None, window, cx)?;
                self.views.get_mut(&pane)?.id = *id;
                self.next_id = self.next_id.max(*id + 1);
                panes.insert(*id, pane);
                Some(Layout::Pane(pane))
            }
            layout::Node::Split {
                id,
                axis,
                ratio,
                first,
                second,
            } => {
                self.next_id = self.next_id.max(*id + 1);
                let first = self.restore_node(first, panes, window, cx);
                let second = self.restore_node(second, panes, window, cx);
                match (first, second) {
                    (Some(first), Some(second)) => Some(Layout::Split(
                        if axis == "x" {
                            Axis::Horizontal
                        } else {
                            Axis::Vertical
                        },
                        *id,
                        *ratio as f32,
                        cx.new(|_| ResizableState::default()),
                        Box::new(first),
                        Box::new(second),
                    )),
                    (first, second) => first.or(second),
                }
            }
        }
    }

    fn node(&self, layout: &Layout, cx: &App) -> layout::Node {
        match layout {
            Layout::Pane(id) => layout::Node::Pane {
                id: self.views[id].id,
            },
            Layout::Split(axis, id, initial, state, first, second) => layout::Node::Split {
                id: *id,
                axis: match axis {
                    Axis::Horizontal => "x",
                    Axis::Vertical => "y",
                }
                .into(),
                ratio: f64::from(Layout::ratio(*initial, state, cx)).clamp(0.2, 0.8),
                first: Box::new(self.node(first, cx)),
                second: Box::new(self.node(second, cx)),
            },
        }
    }

    /// Queue the layout for writing when it differs from the last queued one.
    fn persist(&mut self, cx: &App) {
        let sessions = self.sessions.borrow();
        let Some(store) = &sessions.store else {
            return;
        };
        let snapshot = layout::Workspace {
            tabs: self
                .tabs
                .iter()
                .map(|tab| layout::Tab {
                    id: tab.id,
                    layout: self.node(&tab.layout, cx),
                    active_pane: self.views[&tab.active].id,
                    name: tab.name.clone(),
                    pinned: tab.pinned,
                    color: tab.color.clone(),
                    zoomed: tab.maximized,
                })
                .collect(),
            active_tab: self.tabs.get(self.active_tab).map(|tab| tab.id),
            ssh_hosts: BTreeMap::new(),
        };
        let key = format!("{snapshot:?}");
        if key != self.saved {
            self.saved = key;
            store.save(snapshot);
        }
    }

    fn spawn_pane(
        &mut self,
        cwd: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        let mut sessions = self.sessions.borrow_mut();
        sessions.retired.retain(|task| !task.is_ready());
        if sessions.active.len() + sessions.retired.len() >= MAX_PANES {
            return None;
        }
        let Ok((terminal, changes, worker)) =
            Terminal::start(FIRST_SIZE, cwd, || DataDir::from_env().map(|_| ()))
        else {
            self.error = Some("Unable to start a terminal.");
            cx.notify();
            return None;
        };
        self.error = None;
        Prefs::get(cx).configure(&terminal);
        let pane = cx.new(|cx| Pane::new(terminal, FIRST_SIZE, window, cx));
        let id = pane.entity_id();
        let focus = pane.read(cx).focus.clone();
        let focus = cx.on_focus_in(&focus, window, move |workspace, window, cx| {
            if let Some(tab) = workspace.tabs.get_mut(workspace.active_tab)
                && tab.active != id
                && tab.layout.panes().contains(&id)
            {
                tab.active = id;
                workspace.sync_explorer(window, cx);
                cx.notify();
            }
        });
        let cwd = cx.observe_in(&pane, window, move |workspace, _, window, cx| {
            if workspace
                .tabs
                .get(workspace.active_tab)
                .is_some_and(|tab| tab.active == id)
            {
                workspace.sync_explorer(window, cx);
            }
        });
        let output = pane.update(cx, |_, cx| {
            cx.spawn(async move |pane, cx| {
                while changes.recv().await.is_ok() {
                    if pane.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            })
        });
        sessions.active.insert(id, worker);
        let node = self.next_id;
        self.next_id += 1;
        self.views.insert(
            id,
            View {
                id: node,
                pane,
                _focus: focus,
                _output: output,
                _cwd: cwd,
            },
        );
        Some(id)
    }

    fn current_cwd(&self, cx: &App) -> Option<PathBuf> {
        let tab = self.tabs.get(self.active_tab)?;
        self.views
            .get(&tab.active)?
            .pane
            .read(cx)
            .shell_context()
            .cwd
            .map(PathBuf::from)
    }

    fn sync_explorer(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.explorer_visible {
            let path = self
                .current_cwd(cx)
                .and_then(|cwd| cwd.into_os_string().into_string().ok());
            self.explorer
                .update(cx, |explorer, cx| explorer.set_root(path, window, cx));
        }
    }

    fn toggle_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.explorer_visible = !self.explorer_visible;
        self.sync_explorer(window, cx);
        cx.notify();
    }

    fn focus(&self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.views.get(&id) {
            view.pane.read(cx).focus.clone().focus(window, cx);
        }
        self.sync_explorer(window, cx);
        cx.notify();
    }

    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.spawn_pane(self.current_cwd(cx), window, cx) {
            let tab = self.id();
            self.tabs.push(Tab {
                id: tab,
                name: None,
                pinned: false,
                color: None,
                layout: Layout::Pane(id),
                active: id,
                maximized: false,
            });
            self.active_tab = self.tabs.len() - 1;
            self.focus(id, window, cx);
        }
    }

    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(index) {
            self.active_tab = index;
            self.focus(tab.active, window, cx);
        }
    }

    fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tabs.is_empty() {
            self.select_tab(
                (self.active_tab as isize + delta).rem_euclid(self.tabs.len() as isize) as usize,
                window,
                cx,
            );
        }
    }

    fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        if tab.layout.panes().len() >= MAX_PER_TAB {
            return;
        }
        if let Some(id) = self.spawn_pane(self.current_cwd(cx), window, cx) {
            let node = self.id();
            let tab = &mut self.tabs[self.active_tab];
            let state = cx.new(|_| ResizableState::default());
            tab.layout.insert(tab.active, id, axis, node, &state);
            tab.active = id;
            tab.maximized = false;
            self.focus(id, window, cx);
        }
    }

    fn cycle_pane(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let ids = tab.layout.panes();
        let Some(index) = ids.iter().position(|id| *id == tab.active) else {
            return;
        };
        let target = ids[(index as isize + delta).rem_euclid(ids.len() as isize) as usize];
        tab.active = target;
        self.focus(target, window, cx);
    }

    fn directional(
        &mut self,
        horizontal: bool,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let mut panes = Vec::new();
        tab.layout
            .geometry(Bounds::new(point(0., 0.), size(1., 1.)), &mut panes, cx);
        let project = |r: Bounds<f32>| {
            if horizontal {
                (r.origin.x, r.size.width, r.origin.y, r.size.height)
            } else {
                (r.origin.y, r.size.height, r.origin.x, r.size.width)
            }
        };
        let Some((_, current)) = panes.iter().find(|(id, _)| *id == tab.active) else {
            return;
        };
        let (origin, span, cross, cross_span) = project(*current);
        let next = panes
            .into_iter()
            .filter_map(|(id, rect)| {
                if id == tab.active {
                    return None;
                }
                let (candidate, length, side, side_length) = project(rect);
                let gap = if forward {
                    candidate - origin - span
                } else {
                    origin - candidate - length
                };
                let overlap = (side + side_length).min(cross + cross_span) - side.max(cross);
                (gap >= -1e-6 && overlap > 1e-6).then_some((
                    id,
                    gap,
                    (side + side_length / 2. - cross - cross_span / 2.).abs(),
                ))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)));
        if let Some((id, _, _)) = next {
            tab.active = id;
            self.focus(id, window, cx);
        }
    }

    fn request_close(&mut self, whole_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let Some(tab) = self.tabs.get(self.active_tab) else {
            window.remove_window();
            return;
        };
        let ids = if whole_tab {
            tab.layout.panes()
        } else {
            vec![tab.active]
        };
        let busy = ids
            .iter()
            .any(|id| self.views[id].pane.read(cx).shell_context().busy);
        if !busy {
            self.close(&ids, whole_tab, window, cx);
            return;
        }
        self.closing = true;
        let answer = window.prompt(
            PromptLevel::Warning,
            "Close terminal?",
            Some("A command is still running in this terminal."),
            &["Cancel", "Close Terminal"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let confirmed = answer.await == Ok(1);
            let _ = this.update_in(cx, |workspace, window, cx| {
                workspace.closing = false;
                if confirmed {
                    workspace.close(&ids, whole_tab, window, cx);
                }
            });
        })
        .detach();
    }

    fn close(
        &mut self,
        ids: &[EntityId],
        whole_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.tabs.iter().position(|tab| {
            let panes = tab.layout.panes();
            ids.iter().all(|id| panes.contains(id)) && (!whole_tab || panes.len() == ids.len())
        }) else {
            return;
        };
        {
            let mut sessions = self.sessions.borrow_mut();
            for id in ids {
                self.views.remove(id);
                if let Some(worker) = sessions.active.remove(id) {
                    worker.stop();
                    sessions
                        .retired
                        .push(cx.background_spawn(async move { worker.join() }));
                }
            }
        }
        let tab = &mut self.tabs[index];
        if let Some(layout) = tab.layout.remove(ids) {
            if ids.contains(&tab.active) {
                tab.active = layout.panes()[0];
            }
            tab.layout = layout;
            tab.maximized = false;
        } else {
            self.tabs.remove(index);
            if self.active_tab > index {
                self.active_tab -= 1;
            }
            self.active_tab = self.active_tab.min(self.tabs.len().saturating_sub(1));
        }
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.focus(tab.active, window, cx);
        } else {
            self.persist(cx);
            window.remove_window();
        }
    }

    fn render_layout(&self, layout: &Layout) -> AnyElement {
        match layout {
            Layout::Pane(id) => div()
                .id(("pane", *id))
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(self.views[id].pane.clone())
                .into_any_element(),
            Layout::Split(axis, _, ratio, state, first, second) => {
                // Initial sizes are proportional; the group scales them to its container.
                let panel = |share: f32, child| {
                    resizable_panel()
                        .size(px(share * 1000.))
                        .size_range(px(90.)..Pixels::MAX)
                        .child(child)
                };
                let id = ("terminal-split", state.entity_id());
                let group = match axis {
                    Axis::Horizontal => h_resizable(id),
                    Axis::Vertical => v_resizable(id),
                };
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        group
                            .with_state(state)
                            .child(panel(*ratio, self.render_layout(first)))
                            .child(panel(1. - *ratio, self.render_layout(second))),
                    )
                    .into_any_element()
            }
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.persist(cx);
        let theme = Prefs::get(cx).theme;
        let tabs = self.tabs.iter().enumerate().map(|(index, tab)| {
            let cwd = self.views[&tab.active].pane.read(cx).shell_context().cwd;
            let title = tab.name.clone().unwrap_or_else(|| {
                cwd.and_then(|cwd| {
                    Path::new(&cwd)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| "Terminal".into())
            });
            div()
                .id(("tab", index))
                .cursor_pointer()
                .rounded(px(6.))
                .px(px(12.))
                .py(px(4.))
                .text_size(px(13.))
                .text_color(rgb(theme.text))
                .hover(move |tab| tab.bg(rgb(theme.raised)))
                .when(index == self.active_tab, |tab| {
                    tab.bg(rgb(theme.accent_soft))
                })
                .on_click(cx.listener(move |workspace, _, window, cx| {
                    workspace.select_tab(index, window, cx)
                }))
                .child(title)
        });
        let layout = self.tabs.get(self.active_tab).map(|tab| {
            if tab.maximized {
                self.render_layout(&Layout::Pane(tab.active))
            } else {
                self.render_layout(&tab.layout)
            }
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme.frame))
            .on_action(cx.listener(|this, _: &NewTab, window, cx| this.new_tab(window, cx)))
            .on_action(
                cx.listener(|this, _: &ToggleExplorer, window, cx| {
                    this.toggle_explorer(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &ClosePane, window, cx| {
                    this.request_close(false, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &CloseTab, window, cx| this.request_close(true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle_tab(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousTab, window, cx| this.cycle_tab(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &SplitRight, window, cx| {
                this.split(Axis::Horizontal, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &SplitDown, window, cx| {
                    this.split(Axis::Vertical, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &NextPane, window, cx| this.cycle_pane(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousPane, window, cx| this.cycle_pane(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &FocusLeft, window, cx| {
                this.directional(true, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusRight, window, cx| {
                this.directional(true, true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusUp, window, cx| {
                this.directional(false, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusDown, window, cx| {
                this.directional(false, true, window, cx)
            }))
            .on_action(cx.listener(|this, action: &SelectTab, window, cx| {
                this.select_tab(action.0, window, cx)
            }))
            .on_action(cx.listener(|_, _: &FontIncrease, _, cx| prefs::step_font_size(1, cx)))
            .on_action(cx.listener(|_, _: &FontDecrease, _, cx| prefs::step_font_size(-1, cx)))
            .on_action(cx.listener(|this, _: &ClearTerminal, _, cx| {
                if let Some(tab) = this.tabs.get(this.active_tab) {
                    this.views[&tab.active]
                        .pane
                        .update(cx, |pane, cx| pane.clear(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &FindTerminal, window, cx| {
                if let Some(tab) = this.tabs.get(this.active_tab) {
                    this.views[&tab.active]
                        .pane
                        .update(cx, |pane, cx| pane.toggle_find(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &FocusComposer, window, cx| {
                if let Some(tab) = this.tabs.get(this.active_tab) {
                    this.views[&tab.active]
                        .pane
                        .read(cx)
                        .composer_focus(cx)
                        .focus(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Maximize, _, cx| {
                if let Some(tab) = this.tabs.get_mut(this.active_tab) {
                    tab.maximized = !tab.maximized;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .px(px(6.))
                    .h(px(36.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .children(tabs)
                    .child(
                        div()
                            .id("new-terminal")
                            .cursor_pointer()
                            .rounded(px(6.))
                            .px(px(9.))
                            .text_size(px(17.))
                            .text_color(rgb(theme.text))
                            .hover(move |item| item.bg(rgb(theme.raised)))
                            .on_click(
                                cx.listener(|workspace, _, window, cx| {
                                    workspace.new_tab(window, cx)
                                }),
                            )
                            .child("+"),
                    )
                    .child(
                        div()
                            .id("toggle-explorer")
                            .cursor_pointer()
                            .rounded(px(6.))
                            .px(px(8.))
                            .py(px(4.))
                            .text_sm()
                            .text_color(rgb(theme.text))
                            .hover(move |item| item.bg(rgb(theme.raised)))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.toggle_explorer(window, cx)),
                            )
                            .child("Explorer"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(self.explorer_visible.then(|| self.explorer.clone()))
                    .children(layout),
            )
            .children(self.error.map(|error| {
                div()
                    .px_2()
                    .text_sm()
                    .text_color(rgb(theme.warning))
                    .child(error)
            }))
    }
}
