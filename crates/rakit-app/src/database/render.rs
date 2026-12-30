use super::*;

impl DatabaseView {
    /// The Data and Properties tabs above a table.
    fn detail_tabs(&self, id: u64, table: &Table, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut rail = crate::ui::segmented(theme);
        let profile = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.profile);
        let related = profile.filter(|profile| self.has_table_diagram(*profile, &table.name));
        for (label, properties) in [
            ("Data", Some(false)),
            ("Properties", Some(true)),
            ("ER", None),
        ] {
            if properties.is_none() && related.is_none() {
                continue;
            }
            let name = table.name.clone();
            let selected = properties.map_or(table.show_diagram, |properties| {
                !table.show_diagram && table.properties == properties
            });
            rail = rail.child(
                crate::ui::segment(label, t(label), selected, theme)
                    .tab_index(0)
                    .when(properties.is_none(), |tab| tab.track_focus(&table.er_focus))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(properties) = properties {
                            view.change_table(id, cx, |table| {
                                table.properties = properties;
                                table.show_diagram = false;
                            });
                        } else if let Some(profile) = related {
                            view.open_diagram(profile, Some(name.clone()), window, cx);
                        }
                    })),
            );
        }
        let data = !table.show_diagram && !table.properties;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .min_h(px(40.))
            .px(px(8.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(rail)
            .when(data, |row| {
                row.child(self.query_toolbar(id, theme, cx).flex_1().min_w_0())
            })
    }

    fn table_body(
        &self,
        id: u64,
        table: &Table,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.detail_tabs(id, table, theme, cx));
        if table.show_diagram
            && let Some(diagram) = &table.diagram
        {
            return body.child(diagram.clone());
        }
        if table.properties {
            return body.child(self.properties(id, theme, cx));
        }
        let results = match self.result_view(id, theme, window, cx) {
            Some(result) => result.into_any_element(),
            // A change reports its count above; there are no rows to show.
            None if table.query.note.is_some() => Empty.into_any_element(),
            None => {
                let error = self
                    .tabs
                    .iter()
                    .find(|tab| tab.id == id)
                    .and_then(|tab| tab.error);
                let message = hint(t(error.unwrap_or("Loading table data…")), theme);
                match error {
                    // Without a page there is no result toolbar to retry from.
                    Some(_) => div()
                        .child(message)
                        .child(self.retry_bar(id, table, theme, cx))
                        .into_any_element(),
                    None => message.into_any_element(),
                }
            }
        };
        body.child(self.query_pane(id, theme, cx).child(results))
    }

    fn retry_bar(&self, id: u64, table: &Table, theme: Theme, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .gap(px(8.))
            .px(px(24.))
            .py(px(6.))
            .child(
                crate::ui::button("database-retry", t("Reload"), theme)
                    .tab_index(0)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.command(Command::Reload(id), window, cx)
                    })),
            )
            .when(table.grid.filtered(), |bar| {
                bar.child(
                    crate::ui::button("database-retry-reset", t("Reset filters and sort"), theme)
                        .tab_index(0)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.browse(id, cx, |grid| {
                                grid.filters.clear();
                                grid.sort = None;
                                grid.offset = 0;
                            })
                        })),
                )
            })
    }

    fn query_body(&self, id: u64, theme: Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let results = self.result_view(id, theme, window, cx);
        self.query_pane(id, theme, cx).children(results)
    }
}

fn hint(text: &str, theme: Theme) -> Div {
    div()
        .px(px(24.))
        .py(px(4.))
        .text_color(rgb(theme.muted))
        .child(text.to_owned())
}

/// The drag payload of the explorer's resize handle.
struct Divider;

impl Render for DatabaseView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let frame = Prefs::get(cx).frame_fill(theme.frame);
        if self.profiles_loaded
            && let Some(saved) = self.pending_view.take()
        {
            self.resume_view(saved, window, cx);
        }
        self.reprompt_rejected_password(window, cx);
        self.sync_sql(window, cx);
        if std::mem::take(&mut self.focus_after_tab_close) && self.dialog.is_none() {
            self.focus_tab_strip(window, cx);
        }
        if self.relation_at(self.active).is_some() {
            self.last_relation_tab = self.active;
        }
        if self.last_visible_tab != self.active {
            self.last_visible_tab = self.active;
            if let Some(index) = self.tabs.iter().position(|tab| Some(tab.id) == self.active) {
                self.tab_scroll.scroll_to_item(index);
            }
        }
        let tab = self.tabs.iter().find(|tab| Some(tab.id) == self.active);
        let body = match tab {
            Some(tab) => match &tab.content {
                Content::Table(table) => self.table_body(tab.id, table, theme, window, cx),
                Content::Query(_) => self.query_body(tab.id, theme, window, cx),
                Content::Diagram(diagram) => div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(diagram.clone()),
            },
            None => self.empty_content(theme, cx),
        };
        // Each tab and each of its views drops in when chosen.
        let shown = tab.map_or_else(String::new, |tab| match &tab.content {
            Content::Table(table) => {
                format!("{}-{}-{}", tab.id, table.properties, table.show_diagram)
            }
            _ => tab.id.to_string(),
        });
        let body = body.drop_in(ElementId::Name(format!("database-body-{shown}").into()));
        let width = self
            .explorer
            .width
            .unwrap_or_else(|| f32::from(window.viewport_size().width) * 0.26)
            .max(160.);
        let hidden = self.explorer.hidden;
        self.explorer.slot.set(!hidden);
        let explorer = self.explorer.slot.present().then(|| {
            let card = div().h_full().flex().child(
                crate::ui::card(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .child(self.explorer_panel(theme, window, cx)),
                    frame,
                )
                .flex_1(),
            );
            self.explorer.slot.wrap(card, px(width), 0.)
        });
        let measured_width = self.explorer.measured_width.clone();
        let divider = resize_handle(
            "database-divider",
            Axis::Horizontal,
            HandleLine::Gap,
            false,
            theme,
        )
        .track_focus(&self.explorer.divider_focus)
        .tab_index(0)
        .aria_label(t("Resize Database Explorer"))
        .on_click(cx.listener(|view, event: &ClickEvent, window, cx| {
            view.explorer.divider_focus.focus(window, cx);
            if event.click_count() == 2 {
                view.explorer.width = None;
                cx.notify();
            }
        }))
        .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
            let key = &event.keystroke;
            if key.modifiers.platform || key.modifiers.control || key.modifiers.alt {
                return;
            }
            let (width, available) = view.explorer.measured_width.get();
            let limit = (available - 205.).max(160.);
            let requested = match key.key.as_str() {
                "left" => width - 10.,
                "right" => width + 10.,
                "home" => 160.,
                "end" => limit,
                _ => return,
            };
            view.explorer.width = Some(requested.clamp(160., limit));
            cx.stop_propagation();
            cx.notify();
        }))
        .flex_none()
        .w(px(crate::ui::GAP))
        .h_full()
        .on_drag(Divider, |_, _, _, cx| cx.new(|_| Empty));
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|view, _: &AddConnection, window, cx| view.open_wizard(window, cx)),
            )
            .on_action(cx.listener(|view, _: &RefreshAll, _, cx| view.refresh_all(cx)))
            .on_action(
                cx.listener(|view, _: &ToggleSidebar, window, cx| view.toggle_sidebar(window, cx)),
            )
            .on_action(cx.listener(|view, _: &FormatSql, window, cx| {
                if let Some(id) = view.active {
                    view.format_sql(id, window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &FilterObjects, window, cx| {
                if !view.find_in_sql_editor(window, cx) {
                    view.filter_objects(window, cx);
                }
            }))
            .on_drag_move(cx.listener(|view, event: &DragMoveEvent<Divider>, _, cx| {
                let available = f32::from(event.bounds.size.width) - 5.;
                let x = f32::from(event.event.position.x - event.bounds.left());
                view.explorer.width = Some(x.min(available - 200.).max(160.));
                cx.notify();
            }))
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .text_size(ui_text(12.))
            .text_color(rgb(theme.text))
            .children(explorer)
            .children((!hidden).then_some(divider))
            .child(
                crate::ui::card(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .bg(rgb(theme.surface))
                        .child(self.tab_strip(theme, window, cx))
                        .child(body),
                    frame,
                )
                .flex_1(),
            )
            .on_children_prepainted(move |children, _, _| {
                if !hidden && let [explorer, divider, data, ..] = children.as_slice() {
                    measured_width.set((
                        f32::from(explorer.size.width),
                        f32::from(explorer.size.width + divider.size.width + data.size.width),
                    ));
                }
            })
            .children(self.menu_layer(theme, cx))
            .children(self.dialog_layer(theme, window, cx))
    }
}
