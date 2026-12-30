use super::*;

/// Dragged from the right edge of the tab rail.
struct RailResize;

impl Render for RailResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl Workspace {
    /// Vertical tabs: a rail left of the Explorer.
    pub(in crate::workspace) fn tab_rail(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let prefs = Prefs::get(cx);
        let theme = prefs.theme;
        let collapsed = prefs.settings.vertical_tabs_collapsed;
        let toggle = icon_button(
            "toggle-tab-rail",
            if collapsed {
                "panel-left"
            } else {
                "panel-left-open"
            },
            if collapsed {
                t("Expand terminal tabs")
            } else {
                t("Collapse terminal tabs")
            },
            theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_rail(cx)));
        let rail = div()
            .flex_none()
            .flex()
            .flex_col()
            .min_h_0()
            .w(px(if collapsed {
                RAIL_COLLAPSED
            } else {
                self.rail_width
            }))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<RailResize>, _, cx| {
                    let width = f32::from(event.event.position.x - event.bounds.left());
                    this.rail_width = rail_width(width);
                    this.persist_ui(cx);
                    cx.notify();
                }),
            )
            .bg(Prefs::get(cx).surface_fill(theme.terminal.background))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(5.))
                    .py(px(4.))
                    .when(collapsed, |actions| actions.flex_col().gap(px(3.)))
                    .child(toggle)
                    .child(self.new_tab_button(window, cx)),
            )
            .child(self.tab_list(true, collapsed, cx));
        let Some((turn, _)) = self
            .rail_turn
            .filter(|(_, since)| since.elapsed().as_millis() < 180)
        else {
            return rail.into_any_element();
        };
        let (from, to) = if collapsed {
            (self.rail_width, RAIL_COLLAPSED)
        } else {
            (RAIL_COLLAPSED, self.rail_width)
        };
        rail.overflow_hidden()
            .with_animation(("tab-rail", turn), timing(180), move |rail, delta| {
                rail.w(px(from + (to - from) * delta))
            })
            .into_any_element()
    }

    /// The handle in the gap after the rail card.
    pub(in crate::workspace) fn rail_handle(&self, theme: Theme) -> Stateful<Div> {
        ui::between_cards(ui::resize_handle(
            "tab-rail-resize",
            Axis::Horizontal,
            ui::HandleLine::Gap,
            false,
            theme,
        ))
        .on_drag(RailResize, |_, _, _, cx| cx.new(|_| RailResize))
    }

    fn toggle_rail(&mut self, cx: &mut Context<Self>) {
        let settings = &mut cx.global_mut::<Prefs>().settings;
        settings.vertical_tabs_collapsed = !settings.vertical_tabs_collapsed;
        let collapsed = settings.vertical_tabs_collapsed;
        crate::prefs::remember("/terminal/verticalTabsCollapsed", collapsed.into(), cx);
        let turn = self.rail_turn.map_or(0, |(turn, _)| turn + 1);
        self.rail_turn = Some((turn, std::time::Instant::now()));
        cx.notify();
        cx.refresh_windows();
    }
}
