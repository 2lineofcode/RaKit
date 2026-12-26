//! The work tabs and the empty content, as in RaKit's `DatabasePane.tsx`.

use super::{Catalog, Command, Content, DatabaseView, menu::Item};
use crate::icons::{icon, icon_button};
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Sizable,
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

    /// The profile a new query opens on: the active tab's, else an open one.
    fn query_target(&self) -> Option<i64> {
        self.tabs
            .iter()
            .find(|tab| Some(tab.id) == self.active)
            .map(|tab| tab.profile)
            .or_else(|| {
                self.profiles
                    .iter()
                    .map(|profile| profile.id)
                    .find(|id| matches!(self.catalogs.get(id), Some(Catalog::Ready(_))))
            })
    }

    pub(super) fn tab_strip(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut list = div()
            .id("database-tabs")
            .flex()
            .min_w_0()
            .h_full()
            .overflow_x_scroll();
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
                        None => tf("Query {0}", &[&id.to_string()]),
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
                            view.close_tab(id, cx);
                        })),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.active = Some(id);
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                            let items = vec![
                                Item::new("Close Others", Command::CloseOthers(id))
                                    .disabled(view.tabs.len() < 2),
                                Item::new("Close All", Command::CloseTabs),
                            ];
                            view.open_menu(event.position, items, window, cx);
                        }),
                    )
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
                        let keys = &event.keystroke;
                        let index = view.tabs.iter().position(|tab| tab.id == id);
                        let neighbor = |forward: bool| {
                            let index = index?;
                            let next = if forward {
                                index + 1
                            } else {
                                index.checked_sub(1)?
                            };
                            view.tabs.get(next).map(|tab| tab.id)
                        };
                        match keys.key.as_str() {
                            "delete" | "backspace" => view.close_tab(id, cx),
                            "left" | "right" => {
                                let Some(next) = neighbor(keys.key == "right") else {
                                    return;
                                };
                                if keys.modifiers.alt {
                                    view.move_tab(id, next, cx);
                                } else {
                                    view.active = Some(next);
                                    cx.notify();
                                }
                            }
                            _ => return,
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
            .when_some(target, |bar, target| {
                bar.child(
                    icon_button("database-tab-new", "plus", t("New query"), theme)
                        .mx(px(4.))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.open_query(target, String::new(), window, cx)
                        })),
                )
            })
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
        if self.profiles.is_empty() && self.writable {
            content.child(
                Button::new("database-empty-add")
                    .primary()
                    .small()
                    .label(t("Add Database Connection"))
                    .on_click(cx.listener(|view, _, window, cx| view.open_wizard(window, cx))),
            )
        } else if let Some(target) = self.query_target() {
            content.child(
                Button::new("database-empty-query")
                    .primary()
                    .small()
                    .label(t("New query"))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_query(target, String::new(), window, cx)
                    })),
            )
        } else {
            content.child(t("Choose a connection"))
        }
    }
}
