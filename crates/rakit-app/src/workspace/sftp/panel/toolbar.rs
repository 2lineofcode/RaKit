use super::*;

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
    pub(super) fn panel_heading(
        &self,
        index: usize,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Div, String) {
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

        (heading, title)
    }

    pub(super) fn path_bar(&self, index: usize, theme: Theme, cx: &mut Context<Self>) -> Div {
        let panel = &self.panels[index];
        let remote = self.is_remote(index);
        let busy = self.panel_busy(index);
        let open = panel.directory.is_some();
        let path = panel.directory.as_ref().map_or("", |d| d.path.as_str());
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
        div()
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
            .child(tool(
                ("sftp-back", index),
                "chevron-left",
                (t("Back"), None),
                can_back,
                theme,
                cx,
                move |view, _, _, cx| view.travel(index, true, cx),
            ))
            .child(tool(
                ("sftp-forward", index),
                "chevron-right",
                (t("Forward"), None),
                can_forward,
                theme,
                cx,
                move |view, _, _, cx| view.travel(index, false, cx),
            ))
            .child(tool(
                ("sftp-up", index),
                "chevron-up",
                (t("Parent folder"), None),
                can_up,
                theme,
                cx,
                move |view, _, _, cx| view.navigate(index, parent.clone(), cx),
            ))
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
            ))
    }
}
