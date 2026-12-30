use super::*;

impl FilePreview {
    /// The selected source lines, when an agent can read this file.
    fn selected(&self, open: &Open, cx: &App) -> Option<(Host, String)> {
        if open.image || open.markdown && self.rendered {
            return None;
        }
        let (host, path) = match &open.source {
            Source::Local(root) => (
                None,
                Path::new(root)
                    .join(&open.path)
                    .into_os_string()
                    .into_string()
                    .ok()?,
            ),
            Source::Remote(target) => (Some(target.clone()), open.path.clone()),
        };
        if !agent_send::reaches(&host, self.agent.as_ref()?) || !agent_send::plain_path(&path) {
            return None;
        }
        let editor = self.editor.as_ref()?.read(cx);
        let range = editor.selected_range();
        if range.is_empty() {
            return None;
        }
        let text = editor.value();
        let (start, end) = selected_lines(&text, range.clone())?;
        let selected = text.get(range)?.trim_end_matches(['\r', '\n']);
        Some((host, agent_send::selection(&path, start, end, selected)))
    }

    pub(super) fn toggle_expanded(&mut self, cx: &mut Context<Self>) {
        self.expanded = !self.expanded;
        cx.notify();
    }

    fn tab_strip(
        &self,
        active: &str,
        dirty: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut names = HashMap::new();
        for tab in &self.tabs {
            *names.entry(file_name(&tab.path)).or_insert(0usize) += 1;
        }
        let mut items = Vec::new();
        let mut strip = div()
            .id("preview-tabs")
            .role(Role::TabList)
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(3.))
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll)
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedFileTab>, _, cx| {
                    let mouse = event.event.position;
                    let bounds = event.bounds;
                    if !bounds.contains(&mouse) {
                        return;
                    }
                    let edge = px(24.);
                    let delta = (edge - (mouse.x - bounds.left())).max(px(0.))
                        - (edge - (bounds.right() - mouse.x)).max(px(0.));
                    let offset = this.tab_scroll.offset();
                    let x =
                        (offset.x + delta * 0.45).clamp(-this.tab_scroll.max_offset().x, px(0.));
                    if x != offset.x {
                        this.tab_scroll.set_offset(point(x, offset.y));
                        cx.notify();
                    }
                }),
            );
        let owner = cx.entity_id();
        for (index, tab) in self.tabs.iter().enumerate() {
            let path = &tab.path;
            let key = tab.key.clone();
            let selected = key == active;
            let changed = (selected && dirty) || self.drafts.contains_key(&key);
            let name = file_name(path);
            let icon = file_icon(&name, theme);
            let label = if names[&name] > 1 {
                let folder =
                    distinguishing_folder(path, self.tabs.iter().map(|tab| tab.path.as_str()));
                format!("{name} · {folder}")
            } else {
                name
            };
            let hint = if changed {
                format!("{} · {}", path, t("Unsaved changes"))
            } else {
                path.clone()
            };
            items.push(SharedString::from(if changed {
                format!("• {label}")
            } else {
                label.clone()
            }));
            let path = path.clone();
            let close = icon_button(
                ("preview-close", index),
                "x",
                if self.saving.contains(&key) {
                    t("Saving…").into()
                } else {
                    tf("Close tab {0}", &[&label])
                },
                theme,
            )
            .when(self.saving.contains(&key), |button| {
                button.opacity(0.4).cursor_default()
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.request_close(key.clone(), path.clone(), window, cx);
            }));

            let drag = DraggedFileTab {
                whole: false,
                owner,
                key: tab.key.clone(),
                label: label.clone(),
                icon,
                dirty: changed,
            };
            strip = strip.child(
                ui::document_tab(index, label, icon, selected, changed, close, theme)
                    .debug_selector(move || format!("preview-tab-{index}"))
                    .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                    .drag_over::<DraggedFileTab>(move |tab, drag, _, _| {
                        if !drag.whole {
                            tab.border_color(rgb(theme.accent))
                        } else {
                            tab
                        }
                    })
                    .aria_label(hint.clone())
                    .tooltip(move |window, cx| ui::tooltip(hint.clone()).build(window, cx))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.select_tab(index, window, cx)),
                    ),
            );
        }
        if let Some(menu) = &self.tab_menu {
            menu.update(cx, |menu, _| {
                menu.items = items;
                menu.selected = self
                    .tabs
                    .iter()
                    .position(|tab| tab.key == active)
                    .unwrap_or(0);
            });
        }
        strip
    }

    pub(super) fn header(
        &self,
        open: &Open,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = open.source.key(&open.path);
        let dirty = self.dirty(cx);
        let saving = self.saving.contains(&active);
        let strip = self.tab_strip(&active, dirty, theme, cx);
        let title = file_name(&open.path);
        let grip = DraggedFileTab {
            owner: cx.entity_id(),
            whole: true,
            key: active,
            icon: file_icon(&title, theme),
            label: title,
            dirty,
        };
        div()
            .flex_none()
            .h(px(40.))
            .id("preview-header")
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.toggle_expanded(cx);
                }
            }))
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(6.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(
                icon_button("move-preview", "gripper", t("Move pane"), theme)
                    .debug_selector(|| "preview-grip".into())
                    .cursor_grab()
                    .on_drag(grip, |drag, _, _, cx| cx.new(|_| drag.clone())),
            )
            .child(strip)
            .children(self.tab_menu.clone())
            .when(!open.editable && self.editor.is_some(), |bar| {
                bar.child(
                    div()
                        .flex_none()
                        .text_size(ui_text(10.))
                        .text_color(rgb(theme.muted))
                        .child(t("Read-only")),
                )
            })
            .when(open.markdown, |bar| {
                bar.child(
                    ui::segmented(theme).flex_none().flex_nowrap().children(
                        [
                            ("preview-mode", "eye", "Preview", true),
                            ("raw-mode", "code", "Raw", false),
                        ]
                        .map(|(id, glyph, label, rendered)| {
                            ui::icon_segment(
                                id,
                                glyph,
                                t(label),
                                t(label),
                                self.rendered == rendered,
                                theme,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| this.set_rendered(rendered, window, cx),
                            ))
                        }),
                    ),
                )
            })
            .when_some(self.selected(open, cx), |bar, (host, text)| {
                bar.child(
                    icon_button("send-selection", "arrow-up", t("Send to agent"), theme)
                        .size(px(26.))
                        .bg(rgb(theme.accent_soft))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(Event::SendToAgent(host.clone(), text.clone()))
                        })),
                )
            })
            .when(open.editable, |bar| {
                bar.child(
                    icon_button(
                        "save-preview",
                        "save",
                        if saving { t("Saving…") } else { t("Save") },
                        theme,
                    )
                    .size(px(26.))
                    .when(dirty && !saving, |button| button.bg(rgb(theme.accent_soft)))
                    .when(!dirty || saving, |button| {
                        button.opacity(0.4).cursor_default()
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                )
            })
            .child(
                icon_button(
                    "expand-preview",
                    if self.expanded {
                        "screen-normal"
                    } else {
                        "screen-full"
                    },
                    if self.expanded {
                        t("Restore preview")
                    } else {
                        t("Expand preview")
                    },
                    theme,
                )
                .size(px(26.))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_expanded(cx)
                })),
            )
    }
}
