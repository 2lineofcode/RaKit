//! The work tabs and the empty content, as in RaKit's `DatabasePane.tsx`.

mod lifecycle;

use super::{Command, Content, DatabaseView, menu::Item};
use crate::icons::{icon, icon_button};
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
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
            if self.explorer.hidden {
                self.focus.focus(window, cx);
            } else {
                self.explorer.focus.focus(window, cx);
            }
        }
    }

    fn sidebar_button(&self, theme: Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let hint = crate::ui::shortcut_hint(
            t("Toggle database explorer"),
            &super::ToggleSidebar,
            super::CONTEXT,
            window,
            cx,
        );
        let glyph = if self.explorer.hidden {
            "panel-left-open"
        } else {
            "panel-left"
        };
        div().flex_none().pl(px(8.)).child(
            icon_button("database-sidebar", glyph, hint, theme)
                .tab_index(0)
                .on_click(cx.listener(|view, _, window, cx| view.toggle_sidebar(window, cx))),
        )
    }

    pub(super) fn tab_strip(&self, theme: Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let mut list = div()
            .id("database-tabs")
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(2.))
            .pl(px(6.))
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll);
        for tab in &self.tabs {
            let id = tab.id;
            let (glyph, label) = match &tab.content {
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
                    .h(px(28.))
                    .max_w(px(220.))
                    .rounded(px(crate::ui::CONTROL_RADIUS))
                    .border_1()
                    .border_color(transparent_black())
                    .text_color(rgb(color))
                    .cursor_pointer()
                    .track_focus(&tab.focus)
                    .tab_index(0)
                    .map(|tab| {
                        if selected {
                            tab.bg(rgb(theme.control))
                        } else {
                            tab.hover(|tab| tab.bg(rgb(theme.raised)))
                        }
                    })
                    .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                    .drag_over::<DraggedTab>(move |tab, _, _, _| {
                        tab.border_color(rgb(theme.accent))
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
            .h(px(40.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .text_size(ui_text(12.))
            .child(self.sidebar_button(theme, window, cx))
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
            .min_h_0()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .p(px(24.))
            .text_size(ui_text(12.))
            .text_color(rgb(theme.muted));
        if !self.profiles_loaded {
            return content.child(t(if self.error.is_some() {
                "Saved connections unavailable"
            } else {
                "Loading…"
            }));
        }
        let available: Vec<_> = self
            .profiles
            .iter()
            .filter(|profile| profile.path.is_some() || profile.postgres.is_some())
            .collect();
        let ready_sql = available
            .iter()
            .find(|profile| {
                self.catalogs
                    .get(&profile.id)
                    .is_some_and(super::Catalog::is_open)
                    && (self.supports_query_files(profile.id)
                        || self.postgres_query_available(profile.id))
            })
            .map(|profile| profile.id);
        let cards = available.iter().map(|profile| {
            let id = profile.id;
            let open = self.catalogs.get(&id).is_some_and(super::Catalog::is_open);
            let detail = profile
                .path
                .as_ref()
                .and_then(|path| path.file_name())
                .map_or_else(
                    || profile.kind.clone(),
                    |file| format!("{} · {}", profile.kind, file.to_string_lossy()),
                );
            crate::ui::list_row(("database-open", id as usize), false, theme)
                .tab_index(0)
                .role(Role::Button)
                .w_full()
                .gap(px(10.))
                .px(px(10.))
                .py(px(8.))
                .border_1()
                .border_color(rgb(theme.line))
                .child(
                    div()
                        .flex_none()
                        .size(px(30.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(crate::ui::CONTROL_RADIUS))
                        .bg(rgb(theme.control))
                        .child(super::explorer::driver_logo(
                            profile.postgres.as_ref().map(|target| target.engine),
                            18.,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme.heading))
                                .child(profile.label.clone()),
                        )
                        .child(div().truncate().text_size(ui_text(11.)).child(detail)),
                )
                .when(open, |row| {
                    row.child(div().size(px(7.)).rounded_full().bg(rgb(theme.success)))
                })
                .child(icon("chevron-right", 14., theme.muted))
                .on_click(cx.listener(move |view, _, window, cx| {
                    // Show the connection in the tree; never fold it from here.
                    view.collapsed.retain(|entry| *entry != id);
                    if !view.catalog_usable(id) {
                        view.toggle_profile(id, window, cx);
                    }
                    cx.notify();
                }))
        });
        let content = content
            .child(
                div()
                    .flex_none()
                    .size(px(44.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(crate::ui::CARD_RADIUS))
                    .bg(rgba((theme.accent << 8) | 0x1f))
                    .child(icon("database", 22., theme.accent)),
            )
            .child(
                div()
                    .text_center()
                    .child(
                        div()
                            .text_size(ui_text(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.heading))
                            .child(t("Database")),
                    )
                    .child(t(if available.is_empty() {
                        "No saved connections"
                    } else {
                        "Choose a connection"
                    })),
            )
            .when(!available.is_empty(), |content| {
                content.child(
                    div()
                        .id("database-connections")
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .w_full()
                        .max_w(px(360.))
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(cards),
                )
            });
        content.child(
            div()
                .flex()
                .flex_none()
                .gap(px(8.))
                .children(ready_sql.map(|target| {
                    crate::ui::primary_button("database-empty-query", t("New query"), theme)
                        .tab_index(0)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.busy {
                                view.open_query(target, String::new(), window, cx)
                            }
                        }))
                }))
                .child(
                    crate::ui::button("database-empty-add", t("Add Database Connection"), theme)
                        .tab_index(0)
                        .when(self.busy || !self.writable, |button| button.opacity(0.45))
                        .on_click(cx.listener(|view, _, window, cx| {
                            if !view.busy && view.writable {
                                view.open_wizard(window, cx)
                            }
                        })),
                ),
        )
    }
}
