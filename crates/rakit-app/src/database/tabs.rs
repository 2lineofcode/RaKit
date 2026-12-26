//! The work tabs and the empty content, as in RaKit's `DatabasePane.tsx`.

use super::{Command, Content, DatabaseView, menu::Item};
use crate::icons::{icon, icon_button};
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Disableable, Sizable,
    button::{Button, ButtonVariants},
};
use rakit_core::{
    i18n::{t, tf},
    theme::Theme,
};

/// The drag payload of a reordered tab, drawn under the pointer.
#[derive(Clone)]
struct DraggedTab {
    id: u64,
    label: SharedString,
    theme: Theme,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(12.))
            .py(px(6.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(self.theme.accent))
            .bg(rgb(self.theme.surface))
            .text_size(ui_text(12.))
            .text_color(rgb(self.theme.heading))
            .child(self.label.clone())
    }
}

impl DatabaseView {
    /// Move a tab to where another one sits.
    fn move_tab(&mut self, from: u64, to: u64, cx: &mut Context<Self>) {
        let position = |id| self.tabs.iter().position(|tab| tab.id == id);
        if let (Some(from), Some(to)) = (position(from), position(to))
            && from != to
        {
            let tab = self.tabs.remove(from);
            self.tabs.insert(to, tab);
            cx.notify();
        }
    }

    fn open_tab_menu(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = vec![
            Item::new("Close Others", Command::CloseOthers(id))
                .disabled(self.tabs.len() < 2 || !self.can_close_tabs(Some(id))),
            Item::new("Close All", Command::CloseTabs).disabled(!self.can_close_tabs(None)),
        ];
        self.open_menu(position, items, window, cx);
    }

    /// Prefer the active SQL target, then a saved SQL profile.
    fn query_target(&self) -> Option<i64> {
        let supports_sql =
            |profile| self.supports_query_files(profile) || self.postgres_query_available(profile);
        self.tabs
            .iter()
            .find(|tab| Some(tab.id) == self.active)
            .and_then(|tab| match &tab.content {
                Content::Table(_) => Some(tab.profile),
                Content::Query(query) => (!query.detached).then_some(tab.profile),
                Content::Diagram(_) => self
                    .relation_at(self.last_relation_tab)
                    .map(|(profile, _)| profile),
            })
            .filter(|&profile| supports_sql(profile))
            .or_else(|| {
                self.profiles
                    .iter()
                    .map(|profile| profile.id)
                    .find(|&profile| supports_sql(profile))
            })
    }

    pub(super) fn focus_tab_strip(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((index, tab)) = self
            .tabs
            .iter()
            .enumerate()
            .find(|(_, tab)| Some(tab.id) == self.active)
        {
            self.tab_scroll.scroll_to_item(index);
            tab.focus.focus(window, cx);
        } else if self.query_target().is_some() {
            self.new_tab_focus.focus(window, cx);
        } else {
            self.explorer.focus.focus(window, cx);
        }
    }

    pub(super) fn tab_strip(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut list = div()
            .id("database-tabs")
            .flex()
            .min_w_0()
            .h_full()
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll);
        for tab in &self.tabs {
            let id = tab.id;
            let (glyph, label) = match &tab.content {
                Content::Table(table) if table.keys.is_some() => ("key", t("Keys").to_owned()),
                Content::Table(table) => ("table", table.name.clone()),
                Content::Query(query) => (
                    "code",
                    match &query.file {
                        Some(file) if file.dirty => format!("{} •", file.note.title),
                        Some(file) => file.note.title.clone(),
                        None => tf("Query {0}", &[&query.number.to_string()]),
                    },
                ),
                Content::Diagram(_) => (
                    "map",
                    self.profiles
                        .iter()
                        .find(|profile| profile.id == tab.profile)
                        .map_or_else(
                            || t("ER Diagram").to_owned(),
                            |profile| profile.label.clone(),
                        ),
                ),
            };
            let label = SharedString::from(label);
            let selected = self.active == Some(id);
            let color = if selected { theme.heading } else { theme.muted };
            let drag = DraggedTab {
                id,
                label: label.clone(),
                theme,
            };
            list = list.child(
                div()
                    .id(("database-tab", id as usize))
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h_full()
                    .max_w(px(220.))
                    .border_r_1()
                    .border_color(rgb(theme.line))
                    .text_color(rgb(color))
                    .cursor_pointer()
                    .track_focus(&tab.focus)
                    .tab_index(0)
                    .map(|tab| {
                        if selected {
                            tab.bg(rgb(theme.surface)).child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .bottom_0()
                                    .h(px(2.))
                                    .bg(rgb(theme.accent)),
                            )
                        } else {
                            tab.hover(|tab| tab.bg(rgb(theme.raised)))
                        }
                    })
                    .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                    .drag_over::<DraggedTab>(move |tab, _, _, _| {
                        tab.border_1().border_color(rgb(theme.accent))
                    })
                    .on_drop(cx.listener(move |view, drag: &DraggedTab, _, cx| {
                        view.move_tab(drag.id, id, cx)
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .min_w_0()
                            .pl(px(12.))
                            .pr(px(5.))
                            .child(icon(glyph, 15., color))
                            .child(div().min_w_0().truncate().child(label)),
                    )
                    .child(
                        icon_button(
                            ("database-tab-close", id as usize),
                            "x",
                            t("Close tab"),
                            theme,
                        )
                        .size(px(22.))
                        .mr(px(3.))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            cx.stop_propagation();
                            view.request_close_tab(id, cx);
                        })),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.active = Some(id);
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                            view.open_tab_menu(id, event.position, window, cx);
                        }),
                    )
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                        let keys = &event.keystroke;
                        let index = view.tabs.iter().position(|tab| tab.id == id);
                        if keys.key == "f10" && keys.modifiers.shift {
                            if let Some(bounds) =
                                index.and_then(|index| view.tab_scroll.bounds_for_item(index))
                            {
                                let anchor = bounds.bottom_left() + view.tab_scroll.offset();
                                let viewport = view.tab_scroll.bounds();
                                let position = point(
                                    anchor.x.clamp(viewport.left(), viewport.right()),
                                    anchor.y,
                                );
                                view.open_tab_menu(id, position, window, cx);
                                cx.stop_propagation();
                            }
                            return;
                        }
                        if keys.modifiers.control || keys.modifiers.platform || keys.modifiers.shift
                        {
                            return;
                        }
                        let destination = match keys.key.as_str() {
                            "delete" | "backspace" if !keys.modifiers.alt => {
                                view.request_close_tab(id, cx);
                                cx.stop_propagation();
                                return;
                            }
                            "left" => index.and_then(|index| index.checked_sub(1)),
                            "right" => index.map(|index| index + 1),
                            "home" if !keys.modifiers.alt => Some(0),
                            "end" if !keys.modifiers.alt => view.tabs.len().checked_sub(1),
                            _ => return,
                        };
                        if let Some(index) = destination
                            && let Some(tab) = view.tabs.get(index)
                        {
                            view.tab_scroll.scroll_to_item(index);
                            if keys.modifiers.alt {
                                view.move_tab(id, tab.id, cx);
                            } else {
                                tab.focus.focus(window, cx);
                                view.active = Some(tab.id);
                                cx.notify();
                            }
                        }
                        cx.stop_propagation();
                    })),
            );
        }
        let target = self.query_target();
        div()
            .flex()
            .flex_none()
            .items_center()
            .min_w_0()
            .h(px(35.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel))
            .text_size(ui_text(12.))
            .child(list)
            .child(
                icon_button("database-tab-new", "plus", t("New query"), theme)
                    .mx(px(4.))
                    .track_focus(&self.new_tab_focus)
                    .tab_index(0)
                    .tab_stop(target.is_some())
                    .when(target.is_none(), |button| button.opacity(0.35))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(target) = target {
                            view.open_query(target, String::new(), window, cx);
                        }
                    })),
            )
    }

    pub(super) fn empty_content(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let content = div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .p(px(16.))
            .text_size(ui_text(12.))
            .text_color(rgb(theme.muted));
        let available = self
            .profiles
            .iter()
            .any(|profile| profile.path.is_some() || profile.postgres.is_some());
        let ready_sql = self
            .profiles
            .iter()
            .find(|profile| {
                self.catalogs
                    .get(&profile.id)
                    .is_some_and(super::Catalog::is_open)
                    && (self.supports_query_files(profile.id)
                        || self.postgres_query_available(profile.id))
            })
            .map(|profile| profile.id);
        if !self.profiles_loaded {
            content.child(t(if self.error.is_some() {
                "Saved connections unavailable"
            } else {
                "Loading…"
            }))
        } else if !available {
            content.child(
                Button::new("database-empty-add")
                    .primary()
                    .small()
                    .label(t("Add Database Connection"))
                    .disabled(self.busy || !self.writable)
                    .on_click(cx.listener(|view, _, window, cx| view.open_wizard(window, cx))),
            )
        } else if let Some(target) = ready_sql {
            content.child(
                Button::new("database-empty-query")
                    .primary()
                    .small()
                    .label(t("New query"))
                    .disabled(self.busy)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_query(target, String::new(), window, cx)
                    })),
            )
        } else {
            content.child(
                Button::new("database-empty-choose")
                    .small()
                    .label(t("Choose a connection"))
                    .disabled(self.busy)
                    .on_click(
                        cx.listener(|view, _, window, cx| view.focus_first_connection(window, cx)),
                    ),
            )
        }
    }
}
