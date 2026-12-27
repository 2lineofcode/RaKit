//! The ER canvas and toolbar from RaKit's DiagramPane.tsx.

mod layout;
mod svg;

use super::{Content, DatabaseView};
use crate::{
    icons::{icon, icon_button},
    prefs::{Prefs, ui_text},
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState};
use layout::{Card, HEADER, ROW, Route, WIDTH, XY};
use rakit_core::{
    database::{export, postgres, sqlite::diagram},
    i18n::{t, tf},
    theme::Theme,
};
use std::{cell::Cell, collections::HashMap, path::PathBuf, rc::Rc, sync::Arc};
use zeroize::Zeroizing;

const MIN_ZOOM: f32 = 0.04;
const MAX_ZOOM: f32 = 2.;

struct Drag {
    owner: EntityId,
    name: Option<String>,
    start: XY,
}

pub(super) struct Diagram {
    owner: WeakEntity<DatabaseView>,
    profile: i64,
    relation: Option<String>,
    data: diagram::Diagram,
    loading: Option<Task<()>>,
    error: Option<&'static str>,
    exporting: Option<Task<()>>,
    export_error: Option<&'static str>,
    search: Entity<InputState>,
    _search_events: Subscription,
    focus: FocusHandle,
    selected: Option<String>,
    hovered: Option<String>,
    expanded: Option<String>,
    positions: HashMap<String, XY>,
    frame: Rc<Cell<Bounds<Pixels>>>,
    pan: XY,
    drag_start: Point<Pixels>,
    moving: Option<(String, Option<XY>)>,
    zoom: f32,
    fitted: bool,
}

#[derive(Clone)]
pub(super) enum Source {
    Sqlite(PathBuf),
    Postgres(postgres::Target, Arc<Zeroizing<Vec<u8>>>),
}

impl DatabaseView {
    pub(super) fn diagram_source(&self, profile: i64) -> Option<Source> {
        if let Some(path) = self.path(profile) {
            return Some(Source::Sqlite(path));
        }
        let target = self
            .profiles
            .iter()
            .find(|entry| entry.id == profile)?
            .postgres
            .clone()?;
        if target.engine != postgres::Engine::Postgres {
            return None;
        }
        Some(Source::Postgres(
            target,
            self.postgres_passwords.get(&profile)?.clone(),
        ))
    }

    pub(super) fn refresh_diagrams(&mut self, profile: i64, cx: &mut Context<Self>) {
        let Some(source) = self.diagram_source(profile) else {
            return;
        };
        for tab in self.tabs.iter().filter(|tab| tab.profile == profile) {
            let (diagram, relation) = match &tab.content {
                Content::Diagram(diagram) => (diagram, None),
                Content::Table(table) => {
                    let Some(diagram) = &table.diagram else {
                        continue;
                    };
                    (diagram, Some(table.name.clone()))
                }
                _ => continue,
            };
            diagram.update(cx, |diagram, cx| {
                diagram.relation = relation;
                diagram.load(source.clone(), cx);
            });
        }
    }

    pub(super) fn has_table_diagram(&self, profile: i64, relation: &str) -> bool {
        if self.profiles.iter().any(|entry| {
            entry.id == profile
                && entry
                    .postgres
                    .as_ref()
                    .is_some_and(|target| target.engine != postgres::Engine::Postgres)
        }) {
            return false;
        }
        matches!(self.catalogs.get(&profile), Some(super::Catalog::Ready(catalog))
            if catalog.relations.iter().any(|entry| entry.name == relation && !entry.view))
            || matches!(self.catalogs.get(&profile), Some(super::Catalog::Postgres(catalog))
                if catalog.relations.iter().any(|entry| entry.qualified() == relation && !entry.view))
            || self.tabs.iter().any(|tab| {
                tab.profile == profile
                    && matches!(&tab.content, Content::Table(table) if table.name == relation
                    && table.postgres_relation.as_ref().is_some_and(|entry| !entry.view))
            })
    }

    pub(super) fn open_diagram(
        &mut self,
        profile: i64,
        relation: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = self.diagram_source(profile);
        if source.is_none() && self.server_engine(profile) != Some(postgres::Engine::Postgres) {
            return;
        }
        if let Some(name) = relation {
            self.open_table(profile, name.clone(), window, cx);
            let Some(id) = self.active else { return };
            let owner = cx.weak_entity();
            let Some(tab) = self.tab(id).filter(|tab| tab.profile == profile) else {
                return;
            };
            let Content::Table(table) = &mut tab.content else {
                return;
            };
            if table.name != name {
                return;
            }
            table.show_diagram = true;
            table.er_focus.focus(window, cx);
            tab.error = None;
            if table.diagram.is_none() {
                let diagram =
                    cx.new(|cx| Diagram::new(owner, profile, Some(name), source, window, cx));
                cx.observe(&diagram, |_, _, cx| cx.notify()).detach();
                if let Some(tab) = self.tab(id)
                    && let Content::Table(table) = &mut tab.content
                {
                    table.diagram = Some(diagram);
                }
            }
            cx.notify();
        } else if let Some(tab) = self
            .tabs
            .iter()
            .find(|tab| tab.profile == profile && matches!(tab.content, Content::Diagram(_)))
        {
            self.active = Some(tab.id);
            self.focus_tab_strip(window, cx);
            cx.notify();
        } else if self.can_open_tab(cx) {
            let owner = cx.weak_entity();
            let view = cx.new(|cx| Diagram::new(owner, profile, None, source, window, cx));
            cx.observe(&view, |_, _, cx| cx.notify()).detach();
            self.push_tab(profile, Content::Diagram(view), cx);
            self.focus_tab_strip(window, cx);
        }
    }
}

impl Diagram {
    fn new(
        owner: WeakEntity<DatabaseView>,
        profile: i64,
        relation: Option<String>,
        source: Option<Source>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("Find table…")));
        let search_events = cx.subscribe_in(&search, window, |this, _, event, _, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => this.center_next(cx),
            _ => {}
        });
        let mut diagram = Self {
            owner,
            profile,
            relation,
            search,
            _search_events: search_events,
            data: diagram::Diagram {
                tables: Vec::new(),
                keys: Vec::new(),
                truncated: false,
            },
            loading: None,
            error: None,
            exporting: None,
            export_error: None,
            focus: cx.focus_handle(),
            selected: None,
            hovered: None,
            expanded: None,
            positions: HashMap::new(),
            frame: Default::default(),
            pan: (0., 0.),
            drag_start: Point::default(),
            moving: None,
            zoom: 1.,
            fitted: false,
        };
        if let Some(source) = source {
            diagram.load(source, cx);
        } else {
            diagram.error = Some("Open the PostgreSQL connection to see the diagram.");
        }
        diagram
    }

    pub(super) fn saved_view(&self) -> crate::workspace::state::Diagram {
        let mut positions: std::collections::BTreeMap<_, _> = self
            .positions
            .iter()
            .map(|(name, xy)| (name.clone(), *xy))
            .collect();
        while positions.len() > 64 {
            positions.pop_last();
        }
        crate::workspace::state::Diagram {
            zoom: self.zoom,
            pan: self.pan,
            selected: self.selected.clone(),
            expanded: self.expanded.clone(),
            positions,
        }
    }

    pub(super) fn restore_view(&mut self, saved: crate::workspace::state::Diagram) {
        self.zoom = saved.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.pan = saved.pan;
        self.selected = saved.selected;
        self.expanded = saved.expanded;
        self.positions = saved.positions.into_iter().take(64).collect();
        self.fitted = true;
    }

    pub(super) fn load(&mut self, source: Source, cx: &mut Context<Self>) {
        self.error = None;
        let relation = self.relation.clone();
        self.loading = Some(cx.spawn(async move |this, cx| {
            let loaded = match source {
                Source::Sqlite(path) => {
                    cx.background_spawn(async move { diagram::read(&path, relation.as_deref()) })
                        .await
                }
                Source::Postgres(target, password) => {
                    if let Some(runtime) = crate::pane::terminal_ai_runtime() {
                        let mut job = super::PostgresJob(runtime.spawn(async move {
                            postgres::diagram::read(&target, &password, relation.as_deref()).await
                        }));
                        (&mut job.0)
                            .await
                            .unwrap_or(Err("Unable to read table relationships."))
                    } else {
                        Err("Unable to start the PostgreSQL worker.")
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                match loaded {
                    Ok(data) => this.data = data,
                    Err(error) => {
                        this.error = Some(error);
                        this.data.tables.clear();
                        this.data.keys.clear();
                        this.data.truncated = false;
                    }
                }
                this.loading = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn layout(&self) -> layout::Layout<'_> {
        layout::build(
            &self.data,
            self.relation.as_deref(),
            self.expanded.as_deref(),
            &self.positions,
        )
    }

    fn center_next(&mut self, cx: &mut Context<Self>) {
        let layout = self.layout();
        let value = self.search.read(cx).value();
        let search = value.trim().to_lowercase();
        if search.is_empty() {
            return;
        }
        let mut matches = layout
            .cards
            .iter()
            .filter(|card| card.name.to_lowercase().contains(&search))
            .cycle();
        let selected = self.selected.as_deref();
        let matching = if let Some(index) = matches
            .clone()
            .take(layout.cards.len())
            .position(|card| Some(card.name) == selected)
        {
            matches.nth(index + 1)
        } else {
            matches.next()
        };
        if let Some(card) = matching {
            let name = card.name.to_owned();
            let (x, y) = card.position;
            self.center((x + WIDTH / 2., y + HEADER / 2.));
            self.selected = Some(name);
            cx.notify();
        }
    }

    fn open(&self, relation: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let profile = self.profile;
        let _ = self.owner.update(cx, |owner, cx| {
            owner.open_diagram(profile, relation, window, cx)
        });
    }

    fn moving_name(&self) -> Option<&str> {
        self.moving.as_ref().map(|(name, _)| name.as_str())
    }

    fn frame_size(&self) -> XY {
        let size = self.frame.get().size;
        (size.width.into(), size.height.into())
    }

    fn center(&mut self, (x, y): XY) {
        let (w, h) = self.frame_size();
        self.pan = (x * self.zoom - w / 2., y * self.zoom - h / 2.);
    }

    fn zoom(&mut self, factor: f32, (x, y): XY) {
        let next = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let ratio = next / self.zoom;
        self.pan = ((self.pan.0 + x) * ratio - x, (self.pan.1 + y) * ratio - y);
        self.zoom = next;
    }

    fn zoom_center(&mut self, factor: f32) {
        let (w, h) = self.frame_size();
        self.zoom(factor, (w / 2., h / 2.));
    }

    fn fit(&mut self) {
        let (width, height) = self.layout().size;
        let (w, h) = self.frame_size();
        self.pan = (0., 0.);
        self.zoom = (w / width).min(h / height).clamp(MIN_ZOOM, 1.);
    }

    fn save(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.exporting.is_some() || self.data.tables.is_empty() {
            return;
        }
        let text = svg::export(&self.layout(), theme);
        let home = std::env::var_os("HOME").map_or_else(PathBuf::new, PathBuf::from);
        let picked = cx.prompt_for_new_path(&home.join("Downloads"), Some("diagram.svg"));
        self.export_error = None;
        self.exporting = Some(cx.spawn(async move |this, cx| {
            let error = match picked.await {
                Ok(Ok(Some(path))) => cx
                    .background_spawn(async move { export::save(&path, &text) })
                    .await
                    .err(),
                Ok(Ok(None)) => None,
                _ => Some("Unable to export ER diagram."),
            };
            let _ = this.update(cx, |this, cx| {
                this.export_error = error;
                this.exporting = None;
                cx.notify();
            });
        }));
    }

    fn card(
        &self,
        card: &Card<'_>,
        matched: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let zoom = self.zoom;
        let name = SharedString::from(card.name.to_owned());
        let k = |size| px(size * zoom);
        let font = |size| ui_text(size) * zoom;
        let (x, y) = card.position;
        let focused = self.relation.as_deref() == Some(card.name);
        let selected = self.selected.as_deref() == Some(card.name);
        let open = card.available && !focused;
        let drag_name = card.name.to_owned();
        let click_name = drag_name.clone();
        let alt_name = drag_name.clone();
        let hover_name = drag_name.clone();
        let moving = self.moving_name() == Some(card.name);
        let mut content = div()
            .id(name.clone())
            .block_mouse_except_scroll()
            .absolute()
            .left(px(x * zoom - self.pan.0))
            .top(px(y * zoom - self.pan.1))
            .w(k(WIDTH))
            .rounded(k(6.))
            .border_1()
            .border_color(rgb(if focused || matched || selected || moving {
                theme.accent
            } else {
                theme.control_border
            }))
            .bg(rgb(theme.panel))
            .shadow_sm()
            .cursor_default()
            .overflow_hidden()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.hovered = Some(hover_name.clone());
                } else if this.hovered.as_deref() == Some(&hover_name) {
                    this.hovered = None;
                }
                cx.notify();
            }))
            .child(
                div()
                    .id("title")
                    .aria_keyshortcuts("Alt+ArrowLeft Alt+ArrowRight Alt+ArrowUp Alt+ArrowDown")
                    .when(open, |title| {
                        title
                            .role(Role::Button)
                            .aria_label(tf("Open ER diagram for {0}", &[&name]))
                    })
                    .h(k(HEADER) - px(1.))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(k(6.))
                    .px(k(8.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(if focused {
                        theme.accent_soft
                    } else {
                        theme.raised
                    }))
                    .text_color(rgb(theme.heading))
                    .text_size(font(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .map(|item| {
                        if moving {
                            item.cursor(CursorStyle::ClosedHand)
                        } else {
                            item.cursor_grab()
                        }
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, _| {
                            this.drag_start = event.position
                        }),
                    )
                    .tab_index(0)
                    .focus_visible(|item| item.bg(rgb(theme.accent_soft)))
                    .when(open, |item| {
                        item.hover(|item| item.bg(rgb(theme.accent_soft)))
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                if cx.has_active_drag() && matches!(event, ClickEvent::Mouse(_)) {
                                    return;
                                }
                                this.open(Some(click_name.clone()), window, cx);
                            }))
                    })
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        let key = &event.keystroke;
                        if !key.modifiers.alt
                            || key.modifiers.shift
                            || key.modifiers.control
                            || key.modifiers.platform
                        {
                            return;
                        }
                        let (dx, dy) = match key.key.as_str() {
                            "left" => (-24., 0.),
                            "right" => (24., 0.),
                            "up" => (0., -24.),
                            "down" => (0., 24.),
                            _ => return,
                        };
                        this.positions
                            .insert(alt_name.clone(), layout::clamp((x + dx, y + dy)));
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .on_drag(
                        Drag {
                            owner: cx.entity_id(),
                            name: Some(drag_name),
                            start: (x, y),
                        },
                        |_, _, _, cx| cx.new(|_| Empty),
                    )
                    .tooltip({
                        let name = name.clone();
                        move |window, cx| crate::ui::tooltip(name.clone()).build(window, cx)
                    })
                    .child(icon("table", 13. * zoom, theme.accent))
                    .child(div().min_w_0().flex_1().truncate().child(name))
                    .when(open, |item| {
                        item.child(icon("chevron-right", 12. * zoom, theme.accent))
                    }),
            );
        for (index, label) in card.columns.iter().enumerate() {
            let name = SharedString::from(label.name.to_owned());
            let primary = label.column.is_some_and(|column| column.primary_key);
            let data_type = SharedString::from(
                label
                    .column
                    .map_or("", |column| &column.data_type)
                    .to_owned(),
            );
            let mut tip = if data_type.is_empty() {
                name.to_string()
            } else {
                format!("{name} · {data_type}")
            };
            if primary {
                tip.push_str(&format!(
                    "
{}",
                    t("Primary key")
                ));
            }
            for key in self
                .data
                .keys
                .iter()
                .filter(|key| key.from.name == card.name)
            {
                for (source, target) in key
                    .columns
                    .iter()
                    .filter(|(source, _)| source == label.name)
                {
                    let target = target.as_deref().unwrap_or_else(|| t("Unknown column"));
                    tip.push_str(&format!(
                        "
{}",
                        tf(
                            "{0} references {1}",
                            &[source, &format!("{} · {target}", key.to.name)]
                        )
                    ));
                }
            }
            let tip = SharedString::from(tip);
            content = content.child(
                div()
                    .id(("column", index))
                    .role(Role::Label)
                    .aria_label(tip.clone())
                    .h(k(ROW))
                    .flex()
                    .items_center()
                    .gap(k(6.))
                    .px(k(8.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .text_size(font(11.))
                    .text_color(rgb(theme.text))
                    .tooltip(move |window, cx| crate::ui::tooltip(tip.clone()).build(window, cx))
                    .child(
                        div()
                            .w(k(25.))
                            .flex_none()
                            .flex()
                            .gap(k(2.))
                            .when(primary, |item| {
                                item.child(icon("key", 11. * zoom, theme.accent))
                            })
                            .when(label.foreign_key, |item| {
                                item.child(icon("references", 11. * zoom, theme.accent))
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_family("Menlo")
                            .child(name),
                    )
                    .child(
                        div()
                            .max_w(relative(0.4))
                            .truncate()
                            .text_size(font(10.))
                            .text_color(rgb(theme.muted))
                            .child(data_type),
                    ),
            );
        }
        content.when(card.hidden > 0 || card.expanded, |item| {
            let name = card.name.to_owned();
            let expanded = card.expanded;
            item.child(
                div()
                    .id("more")
                    .role(Role::Button)
                    .aria_expanded(expanded)
                    .aria_label(t(if expanded {
                        "Show fewer columns"
                    } else {
                        "Show more columns"
                    }))
                    .h(k(ROW))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(font(11.))
                    .tab_index(0)
                    .cursor_pointer()
                    .text_color(rgb(theme.muted))
                    .hover(|item| item.bg(rgb(theme.accent_soft)))
                    .child(if expanded {
                        "−".to_owned()
                    } else {
                        format!("+{}", card.hidden)
                    })
                    .tooltip(move |window, cx| {
                        crate::ui::tooltip(t(if expanded {
                            "Show fewer columns"
                        } else {
                            "Show more columns"
                        }))
                        .build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.expanded = (!expanded).then(|| name.clone());
                        cx.notify();
                    })),
            )
        })
    }
}

impl Render for Diagram {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.moving = None;
        }
        let theme = Prefs::get(cx).theme;
        let layout = layout::build(
            &self.data,
            self.relation.as_deref(),
            self.expanded.as_deref(),
            &self.positions,
        );
        let (width, height) = layout.size;
        let (w, h) = self.frame_size();
        let zoom = self.zoom;
        let populated = !layout.cards.is_empty();
        if populated {
            self.pan.0 = self.pan.0.clamp(0., (width * zoom - w).max(0.));
            self.pan.1 = self.pan.1.clamp(0., (height * zoom - h).max(0.));
        }
        let pan = self.pan;
        let search = self.search.read(cx).value().trim().to_lowercase();
        let matches = |name: &str| !search.is_empty() && name.to_lowercase().contains(&search);
        let count = layout
            .cards
            .iter()
            .filter(|card| matches(card.name))
            .count();
        let toolbar = div()
            .flex()
            .flex_none()
            .min_h(px(36.))
            .px(px(8.))
            .py(px(4.))
            .gap(px(3.))
            .items_center()
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .mr_auto()
                    .flex_1()
                    .min_w(px(56.))
                    .max_w(px(235.))
                    .child(crate::ui::text_field(
                        &self.search,
                        t("Find table…"),
                        Some("search"),
                        Vec::new(),
                        window,
                        cx,
                        theme,
                    )),
            )
            .when(!search.is_empty(), |bar| {
                bar.child(
                    div()
                        .truncate()
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(if count == 0 {
                            t("No matching tables").to_owned()
                        } else {
                            count.to_string()
                        }),
                )
            })
            .when(populated, |bar| {
                bar.child(
                    div()
                        .px(px(5.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(format!("{:.0}%", zoom * 100.)),
                )
            })
            .when(self.relation.is_some(), |bar| {
                bar.child(
                    icon_button("diagram-overview", "map", t("Connection diagram"), theme)
                        .tab_index(0)
                        .on_click(cx.listener(|this, _, window, cx| this.open(None, window, cx))),
                )
            })
            .children(
                [
                    (
                        "diagram-out",
                        "minus",
                        "Zoom out",
                        populated && zoom > MIN_ZOOM,
                    ),
                    (
                        "diagram-in",
                        "plus",
                        "Zoom in",
                        populated && zoom < MAX_ZOOM,
                    ),
                    ("diagram-fit", "screen-full", "Fit diagram", populated),
                    (
                        "diagram-reset",
                        "discard",
                        "Reset table layout",
                        !self.positions.is_empty(),
                    ),
                    (
                        "diagram-export",
                        "save-as",
                        "Export ER diagram",
                        populated && self.exporting.is_none(),
                    ),
                    (
                        "diagram-reload",
                        "refresh",
                        "Reload",
                        self.loading.is_none(),
                    ),
                ]
                .into_iter()
                .filter(|(id, _, _, enabled)| *id != "diagram-reset" || *enabled)
                .map(|(id, glyph, label, enabled)| {
                    icon_button(id, glyph, t(label), theme)
                        .role(Role::Button)
                        .aria_label(t(label))
                        .tab_index(0)
                        .when(!enabled, |item| item.opacity(0.45).cursor_default())
                        .when(enabled, |item| {
                            item.on_click(cx.listener(move |this, _, window, cx| {
                                match id {
                                    "diagram-out" => this.zoom_center(1. / 1.2),
                                    "diagram-in" => this.zoom_center(1.2),
                                    "diagram-fit" => this.fit(),
                                    "diagram-reset" => {
                                        this.positions.clear();
                                        this.focus.focus(window, cx);
                                    }
                                    "diagram-export" => this.save(theme, cx),
                                    _ => {
                                        let profile = this.profile;
                                        let source = this.owner.upgrade().and_then(|owner| {
                                            owner.read(cx).diagram_source(profile)
                                        });
                                        if let Some(source) = source {
                                            this.load(source, cx);
                                        }
                                    }
                                }
                                cx.notify();
                            }))
                        })
                }),
            );
        let emphasized = self
            .moving_name()
            .or(self.hovered.as_deref())
            .or(self.selected.as_deref());
        let links = layout
            .links
            .into_iter()
            .map(|link| {
                let highlight = emphasized == Some(link.from) || emphasized == Some(link.to);
                let opacity = if highlight {
                    255
                } else if emphasized.is_some() {
                    43
                } else {
                    173
                };
                (
                    link.route,
                    rgba((theme.accent << 8) | opacity),
                    if highlight { 2.5 } else { 1.8 },
                )
            })
            .collect::<Vec<_>>();
        let mini_scale = (154. / width).min(92. / height);
        let focus = self.relation.is_some();
        let shapes = layout
            .cards
            .iter()
            .map(|card| (card.position, card.height))
            .collect::<Vec<_>>();
        let frame = self.frame.clone();
        let weak = cx.weak_entity();
        let first_fit = populated && !self.fitted;
        let drawing = canvas(
            move |bounds, window, _| {
                if frame.replace(bounds) != bounds || (first_fit && bounds.size.width > px(0.)) {
                    window.on_next_frame(move |_, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            if first_fit && !this.fitted && bounds.size.width > px(0.) {
                                this.fitted = true;
                                this.zoom = (f32::from(bounds.size.width) / width).clamp(0.6, 1.);
                            }
                            cx.notify();
                        });
                    });
                }
            },
            move |bounds, _, window, _| {
                dots(bounds, theme, window);
                let at =
                    |(x, y): XY| bounds.origin + point(px(x * zoom - pan.0), px(y * zoom - pan.1));
                for (route, color, stroke) in links {
                    let mut path = PathBuilder::stroke(px(stroke * zoom));
                    let (base, end) = match route {
                        Route::Lines(points) => {
                            path.move_to(at(points[0]));
                            for &point in &points[1..] {
                                path.line_to(at(point));
                            }
                            (points[points.len() - 2], points[points.len() - 1])
                        }
                        Route::Curve(start, a, b, end) => {
                            path.move_to(at(start));
                            path.cubic_bezier_to(at(end), at(a), at(b));
                            (b, end)
                        }
                    };
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                    let direction = (end.0 - base.0).signum();
                    let arrow = (end.0 - 8. * direction, end.1);
                    let mut path = PathBuilder::fill();
                    path.move_to(at(end));
                    path.line_to(at((arrow.0, arrow.1 - 4.)));
                    path.line_to(at((arrow.0, arrow.1 + 4.)));
                    path.close();
                    if let Ok(path) = path.build() {
                        window.paint_path(path, rgb(theme.accent));
                    }
                }
            },
        )
        .absolute()
        .inset_0();
        let focused = self.focus.clone();
        let viewport = div()
            .id("diagram-canvas")
            .role(Role::Region)
            .aria_label(t("ER canvas"))
            .track_focus(&self.focus)
            .tab_index(0)
            .flex_1()
            .relative()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(theme.frame))
            .cursor_grab()
            .focus_visible(|item| item.border_1().border_color(rgb(theme.accent)))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Drag>, _, cx| {
                let drag = event.drag(cx);
                if drag.owner != cx.entity_id() {
                    return;
                }
                let delta = event.event.position - this.drag_start;
                let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
                let (sx, sy) = drag.start;
                if let Some(name) = &drag.name {
                    let previous = this.positions.insert(
                        name.clone(),
                        layout::clamp((sx + dx / this.zoom, sy + dy / this.zoom)),
                    );
                    this.moving.get_or_insert_with(|| (name.clone(), previous));
                } else {
                    this.pan = (sx - dx, sy - dy);
                }
                cx.notify();
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(20.));
                if event.modifiers.control || event.modifiers.platform {
                    let at = event.position - this.frame.get().origin;
                    this.zoom(
                        (f32::from(delta.y) * 0.012).exp(),
                        (at.x.into(), at.y.into()),
                    );
                } else {
                    this.pan.0 -= f32::from(delta.x);
                    this.pan.1 -= f32::from(delta.y);
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "escape"
                    && (this.moving.is_some() || this.focus.is_focused(window))
                    && cx.stop_active_drag(window)
                {
                    if let Some((name, previous)) = this.moving.take() {
                        match previous {
                            Some(position) => {
                                this.positions.insert(name, position);
                            }
                            None => {
                                this.positions.remove(&name);
                            }
                        }
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if !this.focus.is_focused(window)
                    || key.modifiers.alt
                    || key.modifiers.platform
                    || key.modifiers.control
                {
                    return;
                }
                match key.key.as_str() {
                    "+" | "=" => this.zoom_center(1.2),
                    "-" => this.zoom_center(1. / 1.2),
                    "0" => this.fit(),
                    "left" => this.pan.0 -= 40.,
                    "right" => this.pan.0 += 40.,
                    "up" => this.pan.1 -= 40.,
                    "down" => this.pan.1 += 40.,
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(drawing)
            .child(
                div()
                    .id("diagram-pan")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.drag_start = event.position;
                            focused.focus(window, cx);
                        }),
                    )
                    .on_drag(
                        Drag {
                            owner: cx.entity_id(),
                            name: None,
                            start: pan,
                        },
                        |_, _, _, cx| cx.new(|_| Empty),
                    ),
            )
            .children(
                layout
                    .cards
                    .iter()
                    .filter(|card| Some(card.name) != self.moving_name())
                    .chain(
                        layout
                            .cards
                            .iter()
                            .filter(|card| Some(card.name) == self.moving_name()),
                    )
                    .map(|card| self.card(card, matches(card.name), theme, cx)),
            )
            .when(
                shapes.len() > 1 && w > 0. && (w < width * zoom - 1. || h < height * zoom - 1.),
                |view| view.child(self.mini_map(shapes, mini_scale, (width, height), theme, cx)),
            )
            .when(!populated || self.error.is_some(), |view| {
                view.child(
                    div()
                        .absolute()
                        .left(px(12.))
                        .top(px(12.))
                        .text_color(rgb(if self.error.is_some() {
                            theme.error
                        } else {
                            theme.muted
                        }))
                        .child(t(self.error.unwrap_or(if self.loading.is_some() {
                            "Loading relationships…"
                        } else {
                            "No tables"
                        }))),
                )
            });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(rgb(theme.frame))
            .child(toolbar)
            .child(viewport)
            .when(self.data.truncated, |pane| {
                pane.child(
                    div()
                        .bg(rgb(theme.panel))
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(ui_text(11.))
                        .child(t(if focus {
                            "Table diagram limit reached."
                        } else {
                            "Diagram limit reached. Open a table to see its direct relationships."
                        })),
                )
            })
            .when_some(self.export_error, |pane, error| {
                pane.child(
                    div()
                        .bg(rgb(theme.panel))
                        .text_color(rgb(theme.error))
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(ui_text(11.))
                        .child(t(error)),
                )
            })
    }
}

impl Diagram {
    fn mini_map(
        &self,
        shapes: Vec<(XY, f32)>,
        scale: f32,
        (width, height): XY,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (w, h) = self.frame_size();
        let (x, y) = self.pan;
        let zoom = self.zoom;
        let frame = Rc::new(Cell::new(Bounds::default()));
        let read_frame = frame.clone();
        div()
            .id("diagram-minimap")
            .role(Role::Region)
            .aria_label(t("Diagram minimap"))
            .absolute()
            .right(px(12.))
            .bottom(px(13.))
            .w(px(width * scale))
            .h(px(height * scale))
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .block_mouse_except_scroll()
            .tab_index(0)
            .cursor_crosshair()
            .tooltip(|window, cx| crate::ui::tooltip(t("Diagram minimap")).build(window, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let at = (event.position - read_frame.get().origin) / scale;
                    this.center((at.x.into(), at.y.into()));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let (dx, dy) = match event.keystroke.key.as_str() {
                    "left" => (-w / 2., 0.),
                    "right" => (w / 2., 0.),
                    "up" => (0., -h / 2.),
                    "down" => (0., h / 2.),
                    _ => return,
                };
                this.pan = (this.pan.0 + dx, this.pan.1 + dy);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                canvas(
                    move |bounds, _, _| frame.set(bounds),
                    move |bounds, _, window, _| {
                        let rect = |x, y, w, h| {
                            Bounds::new(
                                bounds.origin + point(px(x * scale), px(y * scale)),
                                size(px(w * scale), px(h * scale)),
                            )
                        };
                        for ((x, y), height) in shapes {
                            window.paint_quad(fill(rect(x, y, WIDTH, height), rgb(theme.muted)));
                        }
                        window.paint_quad(quad(
                            rect(
                                x / zoom,
                                y / zoom,
                                (w / zoom).min(width),
                                (h / zoom).min(height),
                            ),
                            px(0.),
                            rgb(theme.accent_soft),
                            px(1.),
                            rgb(theme.accent),
                            BorderStyle::Solid,
                        ));
                    },
                )
                .size_full(),
            )
    }
}

fn dots(bounds: Bounds<Pixels>, theme: Theme, window: &mut Window) {
    let step = 16;
    let color = rgb(theme.control_border);
    for x in (0..f32::from(bounds.size.width) as i32).step_by(step) {
        for y in (0..f32::from(bounds.size.height) as i32).step_by(step) {
            window.paint_quad(fill(
                Bounds::new(
                    bounds.origin + point(px(x as f32), px(y as f32)),
                    size(px(1.), px(1.)),
                ),
                color,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        database::{Command, Content, DatabaseView},
        prefs::Prefs,
    };
    use gpui::{Focusable, TestAppContext, VisualTestContext};
    use rakit_core::{DataDir, database, settings::Settings};

    fn settle(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn opens_uses_and_refreshes_sqlite_diagrams(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("catalog.db");
        let fixture = rusqlite::Connection::open(&path).unwrap();
        fixture
            .execute_batch(
                "CREATE TABLE parent(id INTEGER PRIMARY KEY);
             CREATE TABLE child(parent_id INTEGER REFERENCES parent);",
            )
            .unwrap();
        let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
        let profile = database::save_sqlite(&data, None, &path, Some("Relationships")).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Settings::default()));
        });
        let (view, cx) = cx.add_window_view(|_, cx| DatabaseView::new(&data, cx));
        cx.executor().allow_parking();
        settle(cx);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.command(Command::Open(profile), window, cx)
            });
        });
        settle(cx);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.command(Command::Diagram(profile, None), window, cx)
            });
        });
        settle(cx);
        let overview = view.read_with(cx, |view, _| match &view.tabs[0].content {
            Content::Diagram(diagram) => diagram.clone(),
            _ => panic!("expected a connection diagram"),
        });
        assert_eq!(
            overview.read_with(cx, |diagram, _| diagram.data.keys.len()),
            1
        );
        cx.update(|window, cx| {
            overview.update(cx, |diagram, cx| {
                diagram.search.focus_handle(cx).focus(window, cx)
            });
        });
        cx.simulate_input("child");
        cx.simulate_keystrokes("enter");
        settle(cx);
        assert!(
            overview.read_with(cx, |diagram, _| diagram.selected.as_deref()
                == Some("child"))
        );

        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.command(
                    Command::Diagram(profile, Some("parent".to_owned())),
                    window,
                    cx,
                );
            });
        });
        settle(cx);
        let table_diagram = view.read_with(cx, |view, _| match &view.tabs[1].content {
            Content::Table(table) if table.show_diagram => table.diagram.clone().unwrap(),
            _ => panic!("expected a table diagram"),
        });
        assert_eq!(
            table_diagram.read_with(cx, |diagram, _| diagram.data.tables.len()),
            2
        );
        fixture
            .execute_batch("CREATE TABLE other(parent_id INTEGER REFERENCES parent);")
            .unwrap();
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.command(Command::Open(profile), window, cx)
            });
        });
        settle(cx);
        for diagram in [overview, table_diagram] {
            assert_eq!(
                diagram.read_with(cx, |diagram, _| diagram.data.keys.len()),
                2
            );
        }
    }
}
