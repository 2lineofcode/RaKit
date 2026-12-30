//! One file panel: heading, path bar, virtualized list and footer.

mod rows;
mod toolbar;

use super::model::{self, Sort};
use super::{Action, LEFT, SftpView};
use crate::icons::{icon, icon_button_base};
use crate::prefs::ui_text;
use crate::ui::{CARD_RADIUS, CONTROL_RADIUS, primary_button, text_field};
use crate::workspace::{FindTerminal, HiddenFiles};
use gpui::{prelude::*, *};
use gpui_kit::component::kbd::Kbd;
use rakit_core::{
    i18n::{t, tf},
    theme::Theme,
};
use std::rc::Rc;

/// Files dragged from one panel onto the other.
#[derive(Clone)]
pub(super) struct FileDrag {
    panel: usize,
    revision: u64,
    names: Rc<Vec<String>>,
}

impl SftpView {
    pub(super) fn transfer_label(&self, index: usize) -> &'static str {
        t(if self.left_remote {
            "Transfer"
        } else if index == LEFT {
            "Upload"
        } else {
            "Download"
        })
    }

    fn drop_files(
        &mut self,
        target: usize,
        drag: &FileDrag,
        folder: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if drag.panel == target || self.gesture_revision != drag.revision || !self.connected() {
            return;
        }
        let Some(directory) = &self.panels[target].directory else {
            return;
        };
        let destination = folder.map_or_else(
            || directory.path.clone(),
            |folder| model::join(&directory.path, folder),
        );
        self.act(
            drag.panel,
            Action::Transfer,
            drag.names.as_ref().clone(),
            Some(destination),
            window,
            cx,
        );
        cx.stop_propagation();
    }

    fn empty_panel(&self, index: usize, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let panel = &self.panels[index];
        let remote = self.is_remote(index);
        let busy = self.panel_busy(index);
        let open = panel.directory.is_some();
        let empty = div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .pb(px(32.))
            .text_color(rgb(theme.muted));
        let text_button = |id: &'static str, label: &'static str| {
            super::parts::small_button((id, index), label, theme)
        };
        let hidden_files = !panel.hidden
            && panel
                .directory
                .as_ref()
                .is_some_and(|d| d.entries.iter().any(|e| e.name.starts_with('.')));
        if busy {
            empty.child(t("Loading…"))
        } else if !open {
            crate::ui::empty_state(
                if remote { "server" } else { "folder" },
                t(if remote {
                    "Connect to host"
                } else {
                    "Select a local folder"
                }),
                theme,
            )
            .child(
                primary_button(
                    ("sftp-pick", index),
                    t(if remote {
                        "Select host"
                    } else {
                        "Select folder"
                    }),
                    theme,
                )
                .tab_index(0)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.is_remote(index) {
                        view.choose_host(index, window, cx)
                    } else {
                        view.open_local(true, cx)
                    }
                })),
            )
        } else {
            let filtered = !panel.query.read(cx).value().is_empty();
            empty
                .child(t(if filtered {
                    "No matching files"
                } else if hidden_files {
                    "No visible files"
                } else {
                    "Folder is empty"
                }))
                .when(hidden_files, |empty| {
                    empty.child(
                        text_button("sftp-show-hidden", t("Show hidden files")).on_click(
                            cx.listener(move |view, _, _, cx| view.toggle_hidden(index, cx)),
                        ),
                    )
                })
        }
        .into_any_element()
    }

    fn panel_footer(
        &self,
        index: usize,
        selected: usize,
        can_transfer: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = self.panels[index].rows.len();
        let mut summary = tf("{0} items", &[&count.to_string()]);
        if selected != 0 {
            summary.push_str(" · ");
            summary.push_str(&tf("{0} selected", &[&selected.to_string()]));
        }
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .min_h(px(44.))
            .pl(px(12.))
            .pr(px(8.))
            .border_t_1()
            .border_color(rgb(theme.line))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.muted))
            .child(summary)
            .child(
                primary_button(("sftp-send", index), self.transfer_label(index), theme)
                    .tab_index(0)
                    .flex_row_reverse()
                    .gap(px(6.))
                    .border_1()
                    .border_color(transparent_black())
                    .focus_visible(move |button| button.border_color(rgb(theme.heading)))
                    .child(icon(
                        if index == LEFT {
                            "cloud-upload"
                        } else {
                            "cloud-download"
                        },
                        15.,
                        if can_transfer {
                            theme.accent_contrast
                        } else {
                            theme.muted
                        },
                    ))
                    .map(|button| {
                        if can_transfer {
                            button.on_click(cx.listener(move |view, _, window, cx| {
                                let items = view.panels[index].items();
                                view.act(index, Action::Transfer, items, None, window, cx)
                            }))
                        } else {
                            button
                                .bg(rgb(theme.control))
                                .text_color(rgb(theme.muted))
                                .cursor_default()
                        }
                    }),
            )
    }

    pub(super) fn render_panel(
        &self,
        index: usize,
        width: Pixels,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let panel = &self.panels[index];
        let remote = self.is_remote(index);
        let busy = self.panel_busy(index);
        let open = panel.directory.is_some();
        let (heading, title) = self.panel_heading(index, theme, window, cx);
        let path_bar = self.path_bar(index, theme, cx);
        // The Modified column gives way in narrow panels.
        let modified = width > px(380.);
        let active = panel.focus.contains_focused(window, cx);
        let header = self.column_headers(index, modified, theme, cx);
        let count = panel.rows.len();
        let items = Rc::new(panel.items());
        let can_transfer = !busy && self.connected() && panel.can_transfer(&items);
        let body = if count == 0 {
            self.empty_panel(index, theme, cx)
        } else {
            let selected = can_transfer.then(|| items.clone());
            uniform_list(
                ("sftp-files", index),
                count,
                cx.processor(
                    move |view: &mut Self, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|row| {
                                view.render_row(
                                    (index, row),
                                    modified,
                                    active,
                                    selected.as_ref(),
                                    theme,
                                    cx,
                                )
                            })
                            .collect()
                    },
                ),
            )
            .track_scroll(&panel.scroll)
            .flex_1()
            .into_any_element()
        };
        let list = div()
            .id(("sftp-list", index))
            .role(Role::Grid)
            .aria_label(t(if remote {
                "Remote files"
            } else {
                "Local files"
            }))
            .aria_description(title)
            .aria_row_count(count + 1)
            .aria_column_count(if modified { 3 } else { 2 })
            .aria_keyshortcuts("F6")
            .track_focus(&panel.list)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .border_2()
            .border_color(transparent_black())
            .when(busy, |list| list.opacity(0.6))
            .on_key_down(
                cx.listener(move |view, event, window, cx| view.list_key(index, event, window, cx)),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                let panel = &mut view.panels[index];
                panel.selected.clear();
                panel.anchor = None;
                panel.cursor = None;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    view.open_menu(index, event.position, None, true, window, cx)
                }),
            )
            .drag_over::<FileDrag>(move |list, drag, _, _| {
                if drag.panel != index && open {
                    list.border_color(rgb(theme.accent))
                        .bg(rgb(theme.accent_soft))
                } else {
                    list
                }
            })
            .on_drop(cx.listener(move |view, drag: &FileDrag, window, cx| {
                view.drop_files(index, drag, None, window, cx)
            }))
            // Scroll while a drag hovers near either edge.
            .on_drag_move(
                cx.listener(move |view, event: &DragMoveEvent<FileDrag>, _, cx| {
                    let (bounds, at) = (event.bounds, event.event.position);
                    if !bounds.contains(&at) {
                        return;
                    }
                    let step = if at.y < bounds.top() + px(24.) {
                        px(6.)
                    } else if at.y > bounds.bottom() - px(24.) {
                        px(-6.)
                    } else {
                        return;
                    };
                    let handle = view.panels[index].scroll.0.borrow().base_handle.clone();
                    let mut offset = handle.offset();
                    offset.y = (offset.y + step).min(px(0.)).max(-handle.max_offset().y);
                    handle.set_offset(offset);
                    cx.notify();
                }),
            )
            .child(header)
            .child(body);

        let footer = self.panel_footer(index, items.len(), can_transfer, theme, cx);
        div()
            .id(("sftp-panel", index))
            .track_focus(&panel.focus)
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(CARD_RADIUS))
            .border_1()
            .border_color(if active {
                rgba((theme.accent << 8) | 0x80)
            } else {
                rgb(theme.line)
            })
            .bg(rgb(theme.panel))
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                let modifiers = event.keystroke.modifiers;
                let key = event.keystroke.key.as_str();
                if event.is_held
                    || event.prefer_character_input
                    || view.modal.is_some()
                    || view.panels[index].query.read(cx).is_composing()
                {
                    return;
                }
                if key == "f6" && !modifiers.platform && !modifiers.control && !modifiers.alt {
                    view.switch_panel(index, window, cx);
                } else if modifiers.platform && !modifiers.control && !modifiers.alt {
                    // Fallbacks for when the shortcuts are rebound.
                    if modifiers.shift && matches!(key, "." | ">") {
                        view.toggle_hidden(index, cx);
                    } else if !modifiers.shift && key == "f" {
                        view.open_filter(index, window, cx);
                    } else {
                        return;
                    }
                } else {
                    return;
                }
                cx.stop_propagation();
            }))
            .on_action(cx.listener(move |view, _: &FindTerminal, window, cx| {
                view.open_filter(index, window, cx)
            }))
            .on_action(
                cx.listener(move |view, _: &HiddenFiles, _, cx| view.toggle_hidden(index, cx)),
            )
            .child(heading)
            .child(path_bar)
            .child(list)
            .child(footer)
    }
}
