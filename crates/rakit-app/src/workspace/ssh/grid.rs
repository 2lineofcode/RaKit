use super::*;

impl Vault {
    pub(super) fn render_hosts(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let rows: Vec<Host> = self.visible(cx).cloned().collect();
        for host in &rows {
            if self.handles[&host.id]
                .iter()
                .any(|handle| handle.is_focused(window))
            {
                self.current = Some(host.id);
            }
        }
        let current = self.current_host(cx);
        let modal = self.editor.is_some() || self.removing.is_some();
        let can_add = self.writable && self.ready && !self.pending;
        let mut parts = Vec::new();
        let import = can_add.then(|| {
            button("import-ssh", t("Import ~/.ssh/config"), false, theme)
                .on_click(cx.listener(|vault, _, window, cx| vault.import_config(None, window, cx)))
        });
        if !self.hosts.is_empty() {
            parts.push(
                toolbar()
                    .child(search_box(
                        &self.search,
                        t("Search SSH hosts"),
                        window,
                        cx,
                        theme,
                    ))
                    .child(count_badge(
                        tf("{0} hosts", &[&rows.len().to_string()]),
                        theme,
                    ))
                    .child(div().flex_1())
                    .children(import)
                    .when(can_add, |bar| {
                        bar.child(add_button("new-ssh-host", t("New host"), theme).on_click(
                            cx.listener(|vault, _, window, cx| vault.start_edit(None, window, cx)),
                        ))
                    })
                    .into_any_element(),
            );
        } else if let Some(import) = import {
            parts.push(
                toolbar()
                    .child(div().flex_1())
                    .child(import)
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            let title = if !self.ready {
                t(if self.status.is_some() {
                    "The SSH vault is unavailable."
                } else {
                    "Loading SSH hosts…"
                })
            } else if self.hosts.is_empty() {
                t("No saved hosts.")
            } else {
                t("No matching hosts")
            };
            let action = if !self.ready {
                self.status.is_some().then(|| {
                    button("retry-ssh-hosts", t("Retry"), false, theme)
                        .on_click(cx.listener(|vault, _, _, cx| vault.load(cx)))
                })
            } else if !self.hosts.is_empty() {
                Some(
                    button("clear-ssh-search", t("Clear search"), false, theme).on_click(
                        cx.listener(|vault, _, window, cx| {
                            vault
                                .search
                                .update(cx, |search, cx| search.set_value("", window, cx));
                            vault.search.focus_handle(cx).focus(window, cx);
                            cx.notify();
                        }),
                    ),
                )
            } else {
                can_add.then(|| {
                    add_button("first-ssh-host", t("New host"), theme)
                        .track_focus(&self.add_focus.clone().tab_stop(true))
                        .on_click(
                            cx.listener(|vault, _, window, cx| vault.start_edit(None, window, cx)),
                        )
                })
            };
            parts.push(
                crate::ui::empty_state("server", title, theme)
                    .children(action)
                    .into_any_element(),
            );
            return parts;
        }
        let order: Vec<i64> = self.hosts.iter().map(|host| host.id).collect();
        let sortable = self.writable && !self.pending && !modal && self.hosts.len() > 1;
        let columns = crate::ui::card_grid_columns(window);
        let count = rows.len();
        let order = std::rc::Rc::new(order);
        let card = cx.processor(move |vault, index: usize, window, cx| {
            let host = &rows[index];
            let id = host.id;
            let handles = &vault.handles[&id];
            let tab_stop = !modal && current == Some(id);
            let handle = |control: usize| handles[control].clone().tab_stop(tab_stop);
            let focused = handles.iter().any(|handle| handle.is_focused(window));
            let mut address = endpoint(host);
            // The card shows an explicit port even when it is the default.
            if host.port == Some(22) {
                address.push_str(":22");
            }
            let drag = DragHost {
                id,
                label: host.label.clone().into(),
            };
            let from = order.iter().position(|other| *other == id);
            let positions = order.clone();
            let edit = host.clone();
            let remove = host.clone();
            let ring = move |item: StyleRefinement| item.border_color(rgb(theme.accent));
            let group = SharedString::from(format!("ssh-host-{id}"));
            // Show the connect arrow on hover or keyboard focus.
            let quiet = |actions: Div| {
                let group = group.clone();
                actions.when(!focused, |actions| {
                    actions
                        .invisible()
                        .group_hover(group, |actions| actions.visible())
                })
            };
            let initial = host_initial(host);
            crate::ui::grid_card(("ssh-host", id as usize), theme)
                .debug_selector(move || format!("ssh-host-{id}"))
                .group(group.clone())
                .when(focused, |row| row.bg(rgb(theme.raised)))
                .when(sortable, |row| {
                    row.drag_over::<DragHost>(move |row, drag, _, _| {
                        let source = positions.iter().position(|other| *other == drag.id);
                        let row = row.border_color(rgb(theme.accent));
                        match (columns > 1, source < from) {
                            (true, true) => row.border_r_2(),
                            (true, false) => row.border_l_2(),
                            (false, true) => row.border_b_2(),
                            (false, false) => row.border_t_2(),
                        }
                    })
                    .on_drop(cx.listener(
                        move |vault, drag: &DragHost, window, cx| {
                            vault.place_host(drag.id, id, window, cx)
                        },
                    ))
                })
                .child(
                    div()
                        .id(("ssh-connect", id as usize))
                        .track_focus(&handle(CONNECT))
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .rounded(px(CONTROL_RADIUS))
                        .border_1()
                        .border_color(transparent_black())
                        .focus_visible(ring)
                        .cursor_pointer()
                        .child(host_tile(initial, theme))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .line_height(ui_text(17.))
                                .gap(px(2.))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(ui_text(13.))
                                        .text_color(rgb(theme.heading))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(host.label.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(ui_text(11.))
                                        .font_family("Menlo")
                                        .text_color(rgb(theme.muted))
                                        .child(address),
                                ),
                        )
                        .child(quiet(div()).child(icon("arrow-right", 14., theme.accent)))
                        .on_click(
                            cx.listener(move |vault, _, window, cx| vault.connect(id, window, cx)),
                        ),
                )
                .child(div().flex().items_center().gap(px(2.)).map(|actions| {
                    actions
                        .when(vault.writable, |actions| {
                            actions.child(
                                icon_button(
                                    ("ssh-grip", id as usize),
                                    "gripper",
                                    t("Drag to reorder · Alt+↑/↓"),
                                    theme,
                                )
                                .size(px(26.))
                                .border_1()
                                .border_color(transparent_black())
                                .focus_visible(ring)
                                .track_focus(&handle(GRIP))
                                .when(sortable, |grip| {
                                    grip.cursor_grab()
                                        .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                                }),
                            )
                        })
                        .child(div().flex_1())
                        .child({
                            let address = host.address.clone();
                            Button::new(("ssh-host-tools", id as usize))
                                .ghost()
                                .w(px(26.))
                                .h(px(26.))
                                .p_0()
                                .child(icon("ellipsis", 15., theme.secondary))
                                .track_focus(&handle(TOOLS))
                                .tab_stop(tab_stop)
                                .accessibility_label(t("Open in another tool"))
                                .tooltip(t("Open in another tool"))
                                .dropdown_menu(move |menu, _, _| {
                                    [
                                        (HostTool::Ping, "Ping"),
                                        (HostTool::Traceroute, "Traceroute"),
                                        #[cfg(target_os = "macos")]
                                        (HostTool::PortScan, "Port Scan"),
                                    ]
                                    .into_iter()
                                    .fold(
                                        menu,
                                        |menu, (tool, label)| {
                                            menu.menu(
                                                t(label),
                                                Box::new(OpenHost(tool, address.clone())),
                                            )
                                        },
                                    )
                                })
                        })
                        .when(vault.writable, |row| {
                            row.child(
                                icon_button(
                                    ("ssh-edit", id as usize),
                                    "pencil",
                                    t("Edit host"),
                                    theme,
                                )
                                .size(px(26.))
                                .border_1()
                                .border_color(transparent_black())
                                .focus_visible(ring)
                                .track_focus(&handle(EDIT))
                                .on_click(cx.listener(
                                    move |vault, _, window, cx| {
                                        vault.start_edit(Some(&edit), window, cx)
                                    },
                                )),
                            )
                            .child(
                                icon_button(
                                    ("ssh-remove", id as usize),
                                    "trash",
                                    t("Remove host"),
                                    theme,
                                )
                                .size(px(26.))
                                .border_1()
                                .border_color(transparent_black())
                                .focus_visible(ring)
                                .track_focus(&handle(REMOVE))
                                .on_click(cx.listener(
                                    move |vault, _, window, cx| {
                                        vault.ask_remove(remove.clone(), window, cx)
                                    },
                                )),
                            )
                        })
                }))
        });
        parts.push(
            crate::ui::virtual_card_grid("ssh-host-grid", columns, count, card)
                .track_scroll(&self.scroll)
                .on_key_down(cx.listener(Self::host_grid_key))
                .into_any_element(),
        );
        parts
    }
}
