//! The ER canvas and toolbar from RaKit's DiagramPane.tsx.

mod card;
mod layout;
mod loading;
mod minimap;
mod render;
mod svg;
#[cfg(test)]
mod tests;
mod toolbar;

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
}
