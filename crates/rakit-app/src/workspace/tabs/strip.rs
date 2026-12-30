use super::*;

impl Workspace {
    pub(super) fn new_tab_button(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Prefs::get(cx).theme;
        let end = self.tabs.len();
        let target = self
            .pane_drag
            .as_ref()
            .is_some_and(|drag| drag.target == PaneTarget::Insert(end));
        let full = self.sessions.borrow().active.len() >= crate::workspace::MAX_PANES;
        icon_button(
            "new-terminal",
            "plus",
            ui::shortcut_hint(
                t("New terminal tab"),
                &crate::workspace::NewTab,
                crate::workspace::TERMINAL_CONTEXT,
                window,
                cx,
            ),
            theme,
        )
        .border_1()
        .border_color(if target {
            rgb(theme.accent).into()
        } else {
            transparent_black()
        })
        .when(full, |plus| plus.opacity(0.35))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_drag_move(cx.listener(|this, event: &DragMoveEvent<DragPane>, _, cx| {
            if event.bounds.contains(&event.event.position) {
                this.pane_over_end();
                cx.notify();
            }
        }))
        .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx)))
    }

    fn tab_key(
        &mut self,
        event: &KeyDownEvent,
        vertical: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let modifiers = key.modifiers;
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        if modifiers.platform || modifiers.control {
            return;
        }
        let id = tab.id;
        let previous = if vertical { t("up") } else { "left" };
        let next = if vertical { t("down") } else { "right" };
        match key.key.as_str() {
            "f2" if !modifiers.alt => self.start_rename(id, window, cx),
            "menu" | "f10" if key.key == "menu" || modifiers.shift => {
                if let Some(bounds) = self.tab_scroll.bounds_for_item(self.active_tab) {
                    self.open_menu(
                        Some((
                            id,
                            point(bounds.left(), bounds.bottom()) + self.tab_scroll.offset(),
                        )),
                        window,
                        cx,
                    );
                }
            }
            "enter" | "space" if !modifiers.alt => self.focus_active(window, cx),
            arrow if arrow == previous || arrow == next => {
                let delta = if arrow == previous { -1 } else { 1 };
                if modifiers.alt {
                    if let Some(other) = self
                        .active_tab
                        .checked_add_signed(delta)
                        .and_then(|index| self.tabs.get(index))
                    {
                        self.move_tab(id, other.id, cx);
                    }
                } else {
                    self.cycle_tab(delta, window, cx);
                    self.tab_focus.focus(window, cx);
                }
            }
            "home" | "end" if !modifiers.alt => {
                let index = if key.key == "home" {
                    0
                } else {
                    self.tabs.len() - 1
                };
                self.select_tab(index, window, cx);
                self.tab_focus.focus(window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(in crate::workspace) fn pane_over_tab_strip(
        &mut self,
        mouse: Point<Pixels>,
        vertical: bool,
    ) {
        if self.zen.is_some() || !self.tab_scroll.bounds().contains(&mouse) {
            return;
        }
        let point = mouse - self.tab_scroll.offset();
        for (index, tab) in self.tabs.iter().enumerate() {
            if let Some(bounds) = self.tab_scroll.bounds_for_item(index)
                && bounds.contains(&point)
            {
                let offset = point - bounds.origin;
                let fraction = if vertical {
                    offset.y / bounds.size.height
                } else {
                    offset.x / bounds.size.width
                };
                self.pane_over_tab(tab.id, fraction);
                return;
            }
        }
        self.pane_over_end();
    }

    fn scroll_drag_tabs(&mut self, vertical: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_autoscroll.is_some() {
            return;
        }
        self.tab_autoscroll = Some(cx.spawn_in(window, async move |workspace, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let tick = workspace.update_in(cx, |this, window, cx| {
                    let bounds = this.tab_scroll.bounds();
                    let mouse = window.mouse_position();
                    if cx.has_active_drag() && bounds.contains(&mouse) {
                        let offset = this.tab_scroll.offset();
                        let max = this.tab_scroll.max_offset();
                        let (near, far, current, max) = if vertical {
                            (
                                mouse.y - bounds.top(),
                                bounds.bottom() - mouse.y,
                                offset.y,
                                max.y,
                            )
                        } else {
                            (
                                mouse.x - bounds.left(),
                                bounds.right() - mouse.x,
                                offset.x,
                                max.x,
                            )
                        };
                        let edge = px(24.);
                        let delta = ((edge - near).max(px(0.)) - (edge - far).max(px(0.))) * 0.45;
                        let next = (current + delta).clamp(-max, px(0.));
                        if next != current {
                            let offset = if vertical {
                                point(offset.x, next)
                            } else {
                                point(next, offset.y)
                            };
                            this.tab_scroll.set_offset(offset);
                            if this.pane_drag.is_some() {
                                this.pane_over_tab_strip(mouse, vertical);
                            }
                            cx.notify();
                            return true;
                        }
                    }
                    this.tab_autoscroll = None;
                    false
                });
                if !matches!(tick, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// The scrolling list of tabs.
    pub(super) fn tab_list(
        &self,
        vertical: bool,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let accent = Prefs::get(cx).theme.accent;
        let mut tabs: Vec<_> = (0..self.tabs.len())
            .map(|index| self.tab_item(index, vertical, collapsed, cx))
            .collect();
        // An empty pill narrows where a tab was, so its neighbours close in.
        if let Some((at, turn, since)) = self.closed_tab
            && since.elapsed().as_millis() < 200
        {
            let theme = Prefs::get(cx).theme;
            let ghost = div()
                .flex_none()
                .rounded(px(ui::CONTROL_RADIUS))
                .bg(rgba((theme.heading << 8) | 0x0c))
                .with_animation(("tab-out", turn), timing(160), move |ghost, delta| {
                    let left = 1. - delta;
                    if vertical {
                        ghost.h(px(RAIL_ROW_HEIGHT * left)).mb(px(-2. * delta))
                    } else {
                        ghost
                            .h(px(ui::COMPACT_HEIGHT))
                            .w(px(160. * left))
                            .mr(px(-4. * delta))
                    }
                })
                .into_any_element();
            tabs.insert(at.min(tabs.len()), ghost);
        }
        div()
            .id("terminal-tabs")
            .track_scroll(&self.tab_scroll)
            .track_focus(&self.tab_focus)
            .tab_stop(true)
            .focus_visible(move |list| list.border_1().border_color(rgb(accent)))
            .on_key_down(cx.listener(move |this, event, window, cx| {
                this.tab_key(event, vertical, window, cx);
            }))
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DragTab>, window, cx| {
                    if event.bounds.contains(&event.event.position) {
                        this.scroll_drag_tabs(vertical, window, cx);
                    }
                }),
            )
            .flex()
            .min_w_0()
            .min_h_0()
            .map(|list| {
                if vertical {
                    list.flex_col()
                        .flex_1()
                        .gap(px(2.))
                        .px(px(5.))
                        .py(px(3.))
                        .overflow_y_scroll()
                } else {
                    list.items_center()
                        .gap(px(4.))
                        .h_full()
                        .px(px(5.))
                        .overflow_x_scroll()
                }
            })
            // Past the last tab, a dragged pane opens a tab at the end.
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DragPane>, window, cx| {
                    if event.bounds.contains(&event.event.position) {
                        this.pane_over_tab_strip(event.event.position, vertical);
                        this.scroll_drag_tabs(vertical, window, cx);
                        cx.notify();
                    }
                }),
            )
            .children(tabs)
    }
}
