use super::*;

struct TabGhost {
    size: Size<Pixels>,
    glyph: &'static str,
    label: Option<String>,
    monogram: Option<String>,
    color: u32,
}

impl Render for TabGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        div()
            .w(self.size.width)
            .h(self.size.height)
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.accent))
            .bg(Prefs::get(cx).surface_fill(theme.terminal.background))
            .text_color(rgb(self.color))
            .text_size(ui_text(11.))
            .font_weight(FontWeight::BOLD)
            .when(self.label.is_none(), |tab| tab.justify_center())
            .when_some(self.monogram.clone(), |tab, letters| tab.child(letters))
            .when(self.monogram.is_none(), |tab| {
                tab.child(icon(self.glyph, 15., self.color))
            })
            .children(
                self.label
                    .as_ref()
                    .map(|label| div().min_w_0().truncate().child(label.clone())),
            )
    }
}

/// The folder's name and the path that leads to it.
fn split_path(path: &str) -> (&str, Option<&str>) {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some((parent, name)) => (name, Some(if parent.is_empty() { "/" } else { parent })),
        None => (path, None),
    }
}

fn tint(tab: &Tab, theme: Theme) -> Option<u32> {
    let name = tab.color.as_deref()?;
    ACCENTS
        .iter()
        .find(|(color, ..)| *color == name)
        .map(|&(_, _, dark, light)| if theme.dark { dark } else { light })
}

impl Workspace {
    fn close_button(&self, id: u32, group: SharedString, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Prefs::get(cx).theme;
        ui::compact_close(
            ("tab-close", id as usize),
            t("Close tab and stop its sessions"),
            theme,
        )
        .invisible()
        .group_hover(group, |close| close.visible())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.request_close_in(id, None, window, cx);
        }))
    }

    pub(super) fn tab_item(
        &self,
        index: usize,
        vertical: bool,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Prefs::get(cx).theme;
        let tab = &self.tabs[index];
        let id = tab.id;
        let pinned = tab.pinned;
        let color = tint(tab, theme);
        let full = self.title(tab, cx);
        let folder = tab.name.is_none() && self.cwd_label(tab, cx).is_some() && full != "~";
        let active = &self.views[&tab.active];
        let glyph = if active.ssh.is_some() || active.pane.read(cx).in_ssh() {
            "server"
        } else if folder {
            "folder"
        } else {
            "terminal"
        };
        // Horizontal tabs show the folder and its parent; that tells projects apart.
        let title = if folder && !vertical {
            let inside = full.strip_prefix("~/").unwrap_or(&full);
            let mut parts: Vec<_> = inside.rsplit('/').filter(|p| !p.is_empty()).collect();
            parts.truncate(2);
            parts.reverse();
            parts.join("/")
        } else if folder && vertical {
            split_path(&full).0.to_owned()
        } else {
            full.clone()
        };
        // Under a vertical tab: the path to the folder, or the folder of a renamed tab.
        let detail = if !vertical || collapsed {
            None
        } else if folder {
            split_path(&full).1.map(str::to_owned)
        } else {
            self.cwd_label(tab, cx).filter(|cwd| *cwd != title)
        };
        // The agent's logo and state replace the folder icon and the busy dot.
        let (logo, status) = self.tab_agent(tab, cx);
        let glyph = logo.unwrap_or(glyph);
        let mark = status.map(|status| match status {
            AgentStatus::Working => theme.accent,
            AgentStatus::Blocked => theme.warning,
            AgentStatus::Done => theme.success,
            AgentStatus::Failed => theme.error,
            AgentStatus::Cancelled => theme.muted,
        });
        let busy = tab
            .layout
            .panes()
            .iter()
            .any(|pane| self.views[pane].pane.read(cx).shell_context().busy);
        let drag = self.pane_drag.as_ref();
        let preview = drag.and_then(|drag| drag.preview);
        let shown = preview.map_or(index == self.active_tab, |shown| shown == id);
        let merge = drag.is_some_and(|drag| drag.target == PaneTarget::Tab(id));
        let insert = drag.is_some_and(|drag| drag.target == PaneTarget::Insert(index));
        let group = SharedString::from(format!("tab-{id}"));
        let text = if shown {
            theme.heading
        } else {
            theme.secondary
        };
        // A pinned horizontal tab has room for two letters only.
        let monogram = (pinned && !vertical).then(|| {
            let last = tab.name.as_deref().unwrap_or_else(|| {
                full.rsplit('/')
                    .find(|part| !part.is_empty())
                    .unwrap_or(&full)
            });
            if last == "~" {
                (index + 1).to_string()
            } else {
                last.chars().take(2).collect::<String>().to_uppercase()
            }
        });
        let ghost_label = (!collapsed && monogram.is_none()).then(|| title.clone());
        let ghost_monogram = monogram.clone();
        let scroll = self.tab_scroll.clone();
        let workspace = cx.entity().downgrade();
        let dot = |size: f32, color: u32| {
            div()
                .flex_none()
                .size(px(size))
                .rounded_full()
                .bg(rgb(color))
        };
        let label = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .map(|label| {
                if folder {
                    label.text_ellipsis_start()
                } else {
                    label.text_ellipsis()
                }
            })
            .child(title.clone());
        let mut item = div()
            .id(("tab", id as usize))
            .group(group.clone())
            .relative()
            .when(self.tab_drag == Some(id), |item| item.opacity(0.))
            .flex()
            .items_center()
            .cursor_pointer()
            .text_size(ui_text(11.))
            .font_weight(if shown {
                FontWeight::BOLD
            } else {
                FontWeight(550.)
            })
            .text_color(rgb(text));
        // The card shows at once; the pointer is already asking.
        let card = cx.entity().downgrade();
        item = item
            .tooltip_show_delay(Duration::ZERO)
            .tooltip(move |_, cx| {
                let data = card
                    .upgrade()
                    .and_then(|workspace| workspace.read(cx).tab_card(id, cx));
                match data {
                    Some(data) => cx.new(|_| data).into(),
                    None => cx.new(|_| Empty).into(),
                }
            });
        let item = item
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() > 1 {
                    this.start_rename(id, window, cx);
                } else if let Some(index) = this.index_of(id) {
                    this.select_tab(index, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(Some((id, event.position)), window, cx);
                    // The tab strip is focusable and would take the keyboard from the menu.
                    window.prevent_default();
                }),
            )
            // Pressing a tab must not start a window drag from the title bar.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_drag(DragTab { id, pinned }, move |_, _, _, cx| {
                let size = scroll
                    .bounds_for_item(index)
                    .map_or_else(|| gpui::size(px(160.), px(35.)), |bounds| bounds.size);
                let _ = workspace.update(cx, |this, cx| {
                    this.tab_drag = Some(id);
                    cx.notify();
                });
                cx.new(|_| TabGhost {
                    size,
                    glyph,
                    label: ghost_label.clone(),
                    monogram: ghost_monogram.clone(),
                    color: color.unwrap_or(text),
                })
            })
            .drag_over::<DragTab>(move |item, drag, _, _| {
                if drag.pinned == pinned && drag.id != id {
                    item.border_1().border_color(rgb(theme.accent))
                } else {
                    item
                }
            })
            .on_drop(
                cx.listener(move |this, drag: &DragTab, _, cx| this.move_tab(drag.id, id, cx)),
            );
        // Where a dragged pane would open, or the tab it would join.
        let marks = [
            insert.then(|| {
                let bar = div().absolute().bg(rgb(theme.accent));
                if vertical {
                    bar.top(px(-2.)).left_0().right_0().h(px(2.))
                } else {
                    bar.left(px(-3.)).top_0().bottom_0().w(px(2.))
                }
            }),
            merge.then(|| {
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(ui::CONTROL_RADIUS))
                    .border_1()
                    .border_color(rgb(theme.accent))
            }),
        ];
        let born = !pinned
            && self
                .born_tab
                .is_some_and(|(tab, at)| tab == id && at.elapsed().as_millis() < 220);
        if vertical {
            let name = (!collapsed).then(|| {
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .min_w_0()
                    .child(label.flex_none())
                    .children(detail.map(|detail| {
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .text_size(ui_text(10.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(theme.muted))
                            .child(detail)
                    }))
            });
            // Only a running command or an agent earns a dot.
            let state = mark.or(busy.then_some(theme.success));
            return item
                .w_full()
                .h(px(RAIL_ROW_HEIGHT))
                .flex_none()
                .rounded(px(ui::CONTROL_RADIUS))
                .when(shown, |item| item.bg(rgb(theme.raised)))
                .when(!shown, |item| {
                    item.hover(move |item| item.bg(rgba((theme.heading << 8) | 0x0c)))
                })
                .gap(px(8.))
                .map(|item| {
                    if collapsed {
                        item.justify_center()
                    } else {
                        item.pl(px(8.)).pr(px(4.))
                    }
                })
                .children(color.map(|color| {
                    div()
                        .absolute()
                        .left_0()
                        .top(px(8.))
                        .bottom(px(8.))
                        .w(px(2.))
                        .rounded_full()
                        .bg(rgb(color))
                }))
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .child(icon(glyph, 16., color.unwrap_or(text)))
                        .children(
                            state
                                .map(|color| dot(6., color).absolute().top(px(-3.)).right(px(-3.))),
                        ),
                )
                .children(name)
                .children((!collapsed).then(|| self.close_button(id, group, cx)))
                .children(marks.into_iter().flatten())
                .map(|item| {
                    if !born {
                        return item.into_any_element();
                    }
                    // A new tab grows into its place.
                    item.overflow_hidden()
                        .with_animation(("tab-in", id as usize), timing(180), |item, delta| {
                            item.h(px(RAIL_ROW_HEIGHT * delta))
                        })
                        .into_any_element()
                });
        }
        let width = if folder { 176. } else { 160. };
        let item = item
            .h(px(ui::COMPACT_HEIGHT))
            .rounded(px(ui::CONTROL_RADIUS))
            .map(|item| {
                if pinned {
                    item.w(px(32.)).flex_none().justify_center()
                } else {
                    item.w(px(width)).min_w(px(96.)).flex_shrink(1.)
                }
            })
            .map(|item| {
                if shown {
                    item.bg(rgb(theme.active_tab))
                } else if theme.title_bar.is_some() {
                    item.hover(move |item| item.bg(rgba((theme.heading << 8) | 0x0c)))
                } else {
                    // A faint fill shows where each idle tab begins and ends.
                    item.bg(rgba((theme.heading << 8) | 0x0c))
                        .hover(move |item| item.bg(rgba((theme.heading << 8) | 0x18)))
                }
            });
        let line = color.map(|color| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(2.))
                .bg(rgb(color))
        });
        let item = item.children(line);
        match monogram {
            Some(letters) => item
                .child(
                    div()
                        .relative()
                        .text_size(ui_text(10.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(color.unwrap_or(text)))
                        .child(letters),
                )
                .children(
                    mark.or(busy.then_some(theme.success))
                        .map(|color| dot(5., color).absolute().top(px(3.)).right(px(4.))),
                ),
            None => item.child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(10.))
                    .child(
                        div()
                            .size(px(17.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .bg(if shown && folder {
                                rgb(theme.accent_soft)
                            } else {
                                rgb(theme.control)
                            })
                            .child(icon(
                                glyph,
                                14.,
                                if shown && folder { theme.accent } else { text },
                            )),
                    )
                    .children(
                        mark.or(busy.then_some(theme.success))
                            .map(|color| dot(5., color)),
                    )
                    .child(label)
                    .child(self.close_button(id, group, cx).mr(px(6.))),
            ),
        }
        .children(marks.into_iter().flatten())
        .map(|item| {
            if !born {
                return item.into_any_element();
            }
            // A new tab widens into its place.
            item.overflow_hidden()
                .with_animation(("tab-in", id as usize), timing(180), move |item, delta| {
                    item.w(px(width * delta)).min_w(px(0.))
                })
                .into_any_element()
        })
    }
}
