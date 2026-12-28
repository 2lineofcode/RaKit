//! One file panel: heading, path bar, virtualized list and footer.

use super::model::{self, Sort};
use super::{Action, LEFT, SftpView};
use crate::icons::{icon, icon_button_base};
use crate::prefs::ui_text;
use crate::ui::{CARD_RADIUS, CONTROL_HEIGHT, CONTROL_RADIUS, primary_button, text_field};
use crate::workspace::{FindTerminal, HiddenFiles};
use gpui::{prelude::*, *};
use gpui_kit::component::kbd::Kbd;
use rakit_core::{
    i18n::{t, tf},
    theme::Theme,
};
use std::rc::Rc;

const ROW: f32 = 32.;

/// Files dragged from one panel onto the other.
#[derive(Clone)]
pub(super) struct FileDrag {
    panel: usize,
    revision: u64,
    names: Rc<Vec<String>>,
}

struct DragPreview {
    label: String,
    theme: Theme,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(rgb(self.theme.raised))
            .text_color(rgb(self.theme.text))
            .text_size(ui_text(12.))
            .child(self.label.clone())
    }
}

/// An icon button that dims and ignores clicks while disabled.
fn tool(
    id: (&'static str, usize),
    glyph: &'static str,
    (label, shortcut): (&'static str, Option<&'static str>),
    enabled: bool,
    theme: Theme,
    cx: &mut Context<SftpView>,
    click: impl Fn(&mut SftpView, &ClickEvent, &mut Window, &mut Context<SftpView>) + 'static,
) -> Stateful<Div> {
    icon_button_base(id, glyph, theme)
        .role(Role::Button)
        .aria_label(label)
        .when_some(shortcut, |button, shortcut| {
            button.aria_keyshortcuts(match shortcut {
                "⌘F" => "Meta+F",
                "⌘⇧." => "Meta+Shift+.",
                _ => "Escape",
            })
        })
        .tooltip(move |window, cx| {
            let key = shortcut.map(|shortcut| {
                let binding = match id.0 {
                    "sftp-filter" if shortcut == "⌘F" => {
                        Kbd::global_binding_for_action(&FindTerminal, window)
                    }
                    "sftp-hidden" => Kbd::global_binding_for_action(&HiddenFiles, window),
                    _ => None,
                };
                binding.unwrap_or_else(|| {
                    Kbd::label(if cfg!(target_os = "linux") {
                        match shortcut {
                            "⌘F" => "Super+F",
                            "⌘⇧." => "Super+Shift+.",
                            _ => shortcut,
                        }
                    } else {
                        shortcut
                    })
                })
            });
            crate::ui::tooltip(label).key_binding(key).build(window, cx)
        })
        .border_1()
        .border_color(transparent_black())
        .map(|button| {
            if enabled {
                button
                    .tab_index(0)
                    .focus_visible(move |button| button.border_color(rgb(theme.accent)))
                    .on_click(cx.listener(click))
            } else {
                button.opacity(0.35).cursor_default()
            }
        })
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
        let title = if !remote {
            t("Local").to_owned()
        } else {
            panel
                .directory
                .as_ref()
                .map_or_else(|| t("Remote").to_owned(), |d| d.label.clone())
        };
        let identity = if panel.filtering {
            div().flex_1().min_w_0().child(text_field(
                &panel.query,
                t("Filter files"),
                Some("search"),
                Vec::new(),
                window,
                cx,
                theme,
            ))
        } else {
            div().flex_1().min_w_0().flex().child(
                div()
                    .id(("sftp-identity", index))
                    .track_focus(&panel.identity)
                    .role(Role::Button)
                    .aria_label(t(if index == LEFT {
                        "Select location"
                    } else {
                        "Select host"
                    }))
                    .aria_description(title.clone())
                    .min_w_0()
                    .h(px(34.))
                    .pl(px(4.))
                    .pr(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(transparent_black())
                    .focus_visible(move |item| item.border_color(rgb(theme.accent)))
                    .cursor_pointer()
                    .hover(move |item| item.bg(rgb(theme.raised)))
                    .child(
                        div()
                            .size(px(24.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(CONTROL_RADIUS))
                            .bg(rgba((theme.accent << 8) | 0x1f))
                            .child(icon(
                                if remote { "server" } else { "vm" },
                                14.,
                                theme.accent,
                            )),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(ui_text(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.heading))
                            .child(title.clone()),
                    )
                    .child(icon("chevron-down", 12., theme.muted))
                    .when(!busy, |item| {
                        item.on_click(cx.listener(move |view, _, window, cx| {
                            view.choose_host(index, window, cx)
                        }))
                    }),
            )
        };
        let heading = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .min_h(px(46.))
            .px(px(8.))
            .child(identity)
            .child(
                tool(
                    ("sftp-filter", index),
                    if panel.filtering { "x" } else { "search" },
                    if panel.filtering {
                        (t("Close filter"), Some("Esc"))
                    } else {
                        (t("Filter files"), Some("⌘F"))
                    },
                    true,
                    theme,
                    cx,
                    move |view, _, window, cx| view.toggle_filter(index, window, cx),
                )
                .track_focus(&panel.filter_toggle)
                .aria_toggled(if panel.filtering {
                    Toggled::True
                } else {
                    Toggled::False
                }),
            )
            .child(
                tool(
                    ("sftp-hidden", index),
                    "eye",
                    (
                        t(if panel.hidden {
                            "Hide hidden files"
                        } else {
                            "Show hidden files"
                        }),
                        Some("⌘⇧."),
                    ),
                    open,
                    theme,
                    cx,
                    move |view, _, _, cx| view.toggle_hidden(index, cx),
                )
                .aria_toggled(if panel.hidden {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .when(panel.hidden, |button| button.bg(rgb(theme.accent_soft))),
            )
            .child(tool(
                ("sftp-mkdir", index),
                "new-folder",
                (t("New folder"), None),
                open && !busy,
                theme,
                cx,
                move |view, _, window, cx| {
                    view.act(index, Action::Mkdir, Vec::new(), None, window, cx)
                },
            ))
            .when(remote && panel.loading, |bar| {
                bar.child(tool(
                    ("sftp-cancel-connect", index),
                    "x",
                    (t("Disconnect"), None),
                    true,
                    theme,
                    cx,
                    move |view, _, _, cx| view.disconnect(index, cx),
                ))
            })
            .child(tool(
                ("sftp-actions", index),
                "ellipsis",
                (t("Actions"), None),
                open && !busy,
                theme,
                cx,
                move |view, event, window, cx| {
                    view.open_menu(index, event.position(), None, false, window, cx)
                },
            ));

        let path = panel.directory.as_ref().map_or("", |d| d.path.as_str());
        let arrow = |id: &'static str, glyph: &'static str, label: &'static str, enabled: bool| {
            div()
                .id((id, index))
                .flex_none()
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .border_1()
                .border_color(transparent_black())
                .aria_label(label)
                .tooltip(move |window, cx| crate::ui::tooltip(label).build(window, cx))
                .child(icon(glyph, 16., theme.secondary))
                .map(|button| {
                    if enabled {
                        button
                            .tab_index(0)
                            .cursor_pointer()
                            .hover(move |item| item.bg(rgb(theme.raised)))
                            .focus_visible(move |item| item.border_color(rgb(theme.accent)))
                    } else {
                        button.opacity(0.35)
                    }
                })
        };
        let can_back = !busy && !panel.back.is_empty();
        let can_forward = !busy && !panel.forward.is_empty();
        let can_up = !busy && open && path != "/";
        let parent = model::parent(path);
        let root_label = match &panel.directory {
            Some(directory) if !remote => directory
                .label
                .rsplit('/')
                .find(|part| !part.is_empty())
                .unwrap_or("/")
                .to_owned(),
            _ => "/".into(),
        };
        let crumb = |depth: usize, label: String, target: String, cx: &mut Context<Self>| {
            div()
                .id(("sftp-crumb", index * 10_000 + depth))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(3.))
                .px(px(4.))
                .py(px(3.))
                .rounded(px(3.))
                .border_1()
                .border_color(transparent_black())
                .text_color(rgb(theme.secondary))
                .when(open && !busy, |item| {
                    item.tab_index(0)
                        .cursor_pointer()
                        .hover(move |item| item.bg(rgb(theme.raised)))
                        .focus_visible(move |item| item.border_color(rgb(theme.accent)))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.navigate(index, target.clone(), cx)
                        }))
                })
                .child(if depth == 0 {
                    icon("folder", 14., theme.accent)
                } else {
                    icon("chevron-right", 12., theme.muted)
                })
                .child(label)
        };
        let mut crumbs = vec![crumb(0, root_label, "/".into(), cx)];
        let mut walked = String::new();
        for (depth, part) in path.split('/').filter(|part| !part.is_empty()).enumerate() {
            walked.push('/');
            walked.push_str(part);
            crumbs.push(crumb(depth + 1, part.to_owned(), walked.clone(), cx));
        }
        let path_bar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .min_h(px(36.))
            .px(px(8.))
            .pb(px(4.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .text_size(ui_text(11.))
            .child(
                arrow("sftp-back", "chevron-left", t("Back"), can_back).when(can_back, |button| {
                    button.on_click(cx.listener(move |view, _, _, cx| view.travel(index, true, cx)))
                }),
            )
            .child(
                arrow("sftp-forward", "chevron-right", t("Forward"), can_forward).when(
                    can_forward,
                    |button| {
                        button.on_click(
                            cx.listener(move |view, _, _, cx| view.travel(index, false, cx)),
                        )
                    },
                ),
            )
            .child(
                arrow("sftp-up", "chevron-up", t("Parent folder"), can_up).when(can_up, |button| {
                    button.on_click(
                        cx.listener(move |view, _, _, cx| view.navigate(index, parent.clone(), cx)),
                    )
                }),
            )
            .child(
                div()
                    .id(("sftp-breadcrumb", index))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .overflow_x_scroll()
                    .track_scroll(&panel.path_scroll)
                    .children(crumbs),
            )
            .child(tool(
                ("sftp-refresh", index),
                "refresh",
                (t("Refresh"), None),
                open && !busy,
                theme,
                cx,
                move |view, _, _, cx| view.refresh(index, cx),
            ));

        // The Modified column gives way in narrow panels.
        let modified = width > px(380.);
        let active = panel.focus.contains_focused(window, cx);
        let column = |id: &'static str, sort: Sort, label: &'static str, cx: &mut Context<Self>| {
            let mark = match (panel.sort == sort, panel.descending) {
                (false, _) => "",
                (true, false) => " ↑",
                (true, true) => " ↓",
            };
            div()
                .id((id, index))
                .role(Role::ColumnHeader)
                .aria_label(t(label))
                .aria_column_index(match sort {
                    Sort::Name => 0,
                    Sort::Size => 1,
                    Sort::Modified => 2,
                })
                .tab_index(0)
                .px(px(8.))
                .border_1()
                .border_color(transparent_black())
                .focus_visible(move |item| item.border_color(rgb(theme.accent)))
                .cursor_pointer()
                .text_color(rgb(theme.muted))
                .child(format!("{}{mark}", t(label)))
                .on_click(cx.listener(move |view, _, _, cx| view.sort_by(index, sort, cx)))
        };
        let header = div()
            .id(("sftp-file-header", index))
            .role(Role::Row)
            .aria_row_index(0)
            .flex_none()
            .flex()
            .items_center()
            .h(px(28.))
            .px(px(6.))
            .mb(px(4.))
            .font_weight(FontWeight::MEDIUM)
            .border_b_1()
            .border_color(rgb(theme.line))
            .text_size(ui_text(11.))
            .child(column("sftp-sort-name", Sort::Name, "Name", cx).flex_1())
            .child(
                column("sftp-sort-size", Sort::Size, "Size", cx)
                    .w(px(84.))
                    .flex()
                    .justify_end(),
            )
            .when(modified, |header| {
                header
                    .child(column("sftp-sort-modified", Sort::Modified, "Modified", cx).w(px(104.)))
            });

        let count = panel.rows.len();
        let items = Rc::new(panel.items());
        let can_transfer = !busy && self.connected() && panel.can_transfer(&items);
        let body = if count == 0 {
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
                empty
                    .child(
                        div()
                            .size(px(56.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(14.))
                            .bg(rgb(theme.control))
                            .child(icon(
                                if remote { "server" } else { "folder" },
                                24.,
                                theme.secondary,
                            )),
                    )
                    .child(t(if remote {
                        "Connect to host"
                    } else {
                        "Select a local folder"
                    }))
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
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                if view.is_remote(index) {
                                    view.choose_host(index, window, cx)
                                } else {
                                    view.open_local(true, cx)
                                }
                            },
                        )),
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

        let mut summary = tf("{0} items", &[&count.to_string()]);
        if !items.is_empty() {
            summary.push_str(" · ");
            summary.push_str(&tf("{0} selected", &[&items.len().to_string()]));
        }
        let footer = div()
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
                div()
                    .id(("sftp-send", index))
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(CONTROL_HEIGHT))
                    .px(px(12.))
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(transparent_black())
                    .text_size(ui_text(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .focus_visible(move |button| button.border_color(rgb(theme.heading)))
                    .map(|button| {
                        let color = if can_transfer {
                            theme.accent_contrast
                        } else {
                            theme.muted
                        };
                        let button = button.text_color(rgb(color)).child(icon(
                            if index == LEFT {
                                "cloud-upload"
                            } else {
                                "cloud-download"
                            },
                            15.,
                            color,
                        ));
                        let button = button.child(self.transfer_label(index));
                        if can_transfer {
                            button
                                .bg(rgb(theme.accent))
                                .cursor_pointer()
                                .hover(|button| button.opacity(0.9))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    let items = view.panels[index].items();
                                    view.act(index, Action::Transfer, items, None, window, cx)
                                }))
                        } else {
                            button.bg(rgb(theme.control))
                        }
                    }),
            );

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

    fn render_row(
        &self,
        (index, row): (usize, usize),
        modified: bool,
        active: bool,
        selected_items: Option<&Rc<Vec<String>>>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let panel = &self.panels[index];
        let entry = panel
            .directory
            .as_ref()
            .zip(panel.rows.get(row))
            .map(|(directory, &i)| &directory.entries[i]);
        let Some(entry) = entry else {
            return div().h(px(ROW)).into_any_element();
        };
        let name = entry.name.clone();
        let selected = panel.selected.contains(&name);
        let cursor = active && panel.cursor.as_ref() == Some(&name);
        let folder = entry.kind == "folder";
        let drag = if self.panel_busy(index)
            || !self.connected()
            || !matches!(entry.kind.as_str(), "file" | "folder")
        {
            None
        } else {
            let names = if selected {
                selected_items.cloned()
            } else {
                Some(Rc::new(vec![name.clone()]))
            };
            names.map(|names| FileDrag {
                panel: index,
                revision: self.gesture_revision,
                names,
            })
        };
        let label = if entry.kind == "link" {
            format!("{name} ↗")
        } else {
            name.clone()
        };
        let view = cx.entity().downgrade();
        let click = name.clone();
        let menu = name.clone();
        let target = name.clone();
        let line = div()
            .id(("sftp-row", row))
            .role(Role::Row)
            .aria_row_index(row + 1)
            .aria_selected(selected)
            .when(cursor, |item| item.aria_active_descendant())
            .w_full()
            .h(px(ROW - 2.))
            .flex()
            .items_center()
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(transparent_black())
            .text_size(ui_text(12.))
            .text_color(rgb(theme.muted))
            .hover(move |item| item.bg(rgb(theme.raised)))
            .when(selected, |item| {
                item.bg(rgb(if active {
                    theme.accent_soft
                } else {
                    theme.raised
                }))
            })
            .when(cursor, |item| item.border_color(rgb(theme.accent)))
            .child(
                div()
                    .id("name")
                    .role(Role::GridCell)
                    .aria_column_index(0)
                    .aria_label(label.clone())
                    .flex_1()
                    .min_w_0()
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_color(rgb(if name.starts_with('.') {
                        theme.muted
                    } else {
                        theme.text
                    }))
                    .child(if folder {
                        icon("folder", 16., theme.accent)
                    } else {
                        icon("file", 16., theme.secondary)
                    })
                    .child(div().truncate().child(label)),
            )
            .child(
                div()
                    .id("size")
                    .role(Role::GridCell)
                    .aria_column_index(1)
                    .w(px(84.))
                    .flex_none()
                    .px(px(8.))
                    .flex()
                    .justify_end()
                    .child(if folder {
                        "—".into()
                    } else {
                        model::size(entry.size)
                    }),
            )
            .when(modified, |item| {
                item.child(
                    div()
                        .id("modified")
                        .role(Role::GridCell)
                        .aria_column_index(2)
                        .w(px(104.))
                        .flex_none()
                        .px(px(8.))
                        .truncate()
                        .child(model::date(entry.modified)),
                )
            })
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                let modifiers = event.modifiers();
                view.panels[index].list.focus(window, cx);
                view.choose(
                    index,
                    &click,
                    modifiers.platform || modifiers.control,
                    modifiers.shift,
                );
                if event.click_count() == 2 {
                    view.open_entry(index, &click, window, cx);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    view.open_menu(index, event.position, Some(&menu), false, window, cx)
                }),
            )
            .when_some(drag, |item, drag| {
                item.on_drag(drag, move |drag, _, _, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.panels[drag.panel].selected = drag.names.iter().cloned().collect();
                        cx.notify();
                    });
                    let label = match drag.names.as_slice() {
                        [name] => name.clone(),
                        names => tf("{0} items", &[&names.len().to_string()]),
                    };
                    cx.new(|_| DragPreview { label, theme })
                })
            })
            .when(folder, |item| {
                item.drag_over::<FileDrag>(move |item, drag, _, _| {
                    if drag.panel != index {
                        item.border_color(rgb(theme.accent))
                            .bg(rgb(theme.accent_soft))
                    } else {
                        item
                    }
                })
                .on_drop(cx.listener(move |view, drag: &FileDrag, window, cx| {
                    view.drop_files(index, drag, Some(&target), window, cx)
                }))
            });
        // The list measures whole rows, so the gap between them is inside.
        div()
            .h(px(ROW))
            .w_full()
            .px(px(6.))
            .py(px(1.))
            .child(line)
            .into_any_element()
    }
}
