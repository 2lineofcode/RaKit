//! Workspace composition and window action handlers.

use super::*;

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.pane_drag = None;
            self.divider = None;
            self.file_drag = false;
            self.file_zone = None;
            self.tab_drag = None;
            self.tab_autoscroll = None;
        }
        // A dragged divider is written once, when it is released.
        if self.divider.is_none() {
            self.persist();
            self.persist_ui(cx);
        }
        let revealed = (self.active_tab, self.tabs.len());
        if self.revealed != revealed {
            self.revealed = revealed;
            self.tab_scroll.scroll_to_item(self.active_tab);
        }
        if matches!(self.page, Page::Ssh(over) if over != self.ssh_anchor()) {
            self.switch_page(Page::Terminal, window, cx);
        }
        let theme = Prefs::get(cx).theme;
        let vertical = Prefs::get(cx).settings.vertical_tabs;
        let preview = self.explorer.read(cx).preview.clone();
        // The preview and Git Changes offer "Send to agent" only while one can take it.
        let agent = self.agent_host(cx);
        if let Some(git) = &self.git {
            git.update(cx, |git, _| git.agent = agent.clone());
        }
        preview.update(cx, |preview, cx| preview.set_agent(agent, cx));
        let panel = self.panel(window, cx).unwrap_or_else(|| {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .text_color(rgb(theme.text))
                .child(crate::icons::icon("terminal", 30., theme.muted))
                .child(t("Your terminal is ready."))
                .child(
                    ui::primary_button("empty-new-tab", t("New terminal tab"), theme)
                        .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx))),
                )
                .into_any_element()
        });
        let terminals = self.page == Page::Terminal;
        // Opening another page ends Zen Mode.
        if !terminals {
            self.zen = None;
        }
        let zen = self.zen.is_some();
        let terminal_shortcuts = terminals
            && self.settings.is_none()
            && self.palette.is_none()
            && self.git.is_none()
            && self.rename.is_none();
        let shield = self.drag_shield(cx);
        self.explorer_slot.set(self.explorer_visible);
        div()
            .when(terminal_shortcuts, |workspace| {
                workspace.key_context(TERMINAL_CONTEXT)
            })
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(Prefs::get(cx).frame_fill(theme.frame))
            .on_drag_move(cx.listener(
                |this, _: &DragMoveEvent<crate::preview::DraggedFileTab>, _, cx| {
                    this.file_drag = true;
                    this.file_zone = None;
                    cx.notify();
                },
            ))
            // Before the panes and tabs report where a dragged pane is.
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<panes::DragPane>, _, cx| {
                    let source = event.drag(cx).0;
                    this.pane_dragged(source);
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|this, _: &panes::DragPane, window, cx| {
                this.pane_over_tab_strip(
                    window.mouse_position(),
                    Prefs::get(cx).settings.vertical_tabs,
                );
                this.finish_pane_drag(window, cx)
            }))
            .map(|root| {
                #[cfg(target_os = "linux")]
                let root = root
                    .on_modifiers_changed(crate::quake::modifiers)
                    .capture_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
                        if !event.keystroke.modifiers.platform
                            || this.held_shortcut.as_ref() == Some(&event.keystroke.key)
                        {
                            this.held_shortcut = None;
                        }
                    }));
                root
            })
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                #[cfg(target_os = "linux")]
                {
                    if crate::notes::native_menu::key(&event.keystroke.key, cx) {
                        cx.stop_propagation();
                        return;
                    }
                    let key = &event.keystroke;
                    let previous = this.held_shortcut.take();
                    if key.modifiers.platform {
                        this.held_shortcut = Some(key.key.clone());
                    }
                    if key.modifiers.platform
                        && (event.is_held || previous.as_ref() == Some(&key.key))
                    {
                        cx.stop_propagation();
                        return;
                    }
                }
                if event.keystroke.key == "escape" && this.cancel_drag(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.cancel_drag(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenWorkspaceMenu, window, cx| {
                if !this.ignores_shortcut(cx) {
                    this.leave_zen(window, cx);
                    this.toggle_app_menu(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ReopenTab, window, cx| this.reopen_tab(window, cx)))
            .on_action(cx.listener(|this, _: &NewTab, window, cx| this.new_tab(window, cx)))
            .on_action(
                cx.listener(|this, _: &ToggleExplorer, window, cx| {
                    this.toggle_explorer(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &OpenAiSettings, window, cx| {
                this.open_settings(window, cx);
                if let Some((panel, _)) = &this.settings {
                    panel.update(cx, |panel, cx| panel.show("AI", "", None, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                if !this.ignores_shortcut(cx) {
                    this.open_settings(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSystemMonitor, window, cx| {
                this.toggle_page(Page::Monitor, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenAgentDashboard, window, cx| {
                this.toggle_page(Page::Dashboard, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenNetwork, window, cx| {
                this.toggle_page(Page::Network, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenDocker, window, cx| {
                this.toggle_page(Page::Docker, window, cx);
            }))
            // Host actions from outside Network Tools, such as the SSH host list.
            .on_action(
                cx.listener(|this, action: &crate::network::OpenHost, window, cx| {
                    this.open_network(window, cx);
                    this.network
                        .0
                        .clone()
                        .update(cx, |tools, cx| tools.open_host(action, window, cx));
                }),
            )
            .on_action(cx.listener(|this, _: &OpenSsh, window, cx| {
                this.toggle_page(Page::Ssh(this.ssh_anchor()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenDatabase, window, cx| {
                this.toggle_page(Page::Database, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenNotes, window, cx| {
                this.toggle_page(Page::Notes, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SaveCommand, window, cx| {
                let command = this
                    .tabs
                    .get(this.active_tab)
                    .and_then(|tab| this.views[&tab.active].pane.read(cx).search_selection(cx));
                let Some(command) = command else {
                    // The file preview saves on the same keys.
                    cx.propagate();
                    return;
                };
                this.open_palette(">", window, cx);
                if let Some((palette, _)) = &this.palette {
                    palette.update(cx, |palette, cx| palette.save_command(command, window, cx));
                }
            }))
            .on_action(cx.listener(|_, _: &StickyAll, _, cx| prefs::toggle_sticky_headers(cx)))
            .on_action(
                cx.listener(|this, _: &ShowFiles, window, cx| {
                    this.show_explorer(false, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &GlobalSearch, window, cx| {
                this.show_explorer(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &HiddenFiles, _, cx| {
                this.explorer
                    .update(cx, |explorer, cx| explorer.toggle_hidden(cx))
            }))
            .on_action(cx.listener(|this, _: &TogglePreview, window, cx| {
                let preview = this.explorer.read(cx).preview.clone();
                if !preview.update(cx, |preview, cx| preview.toggle_visible(window, cx)) {
                    this.focus_active(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleGit, window, cx| this.toggle_git(window, cx)))
            .on_action(cx.listener(|this, _: &ClosePane, window, cx| {
                if !this.close_in_page(window, cx) {
                    this.request_close(false, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                if !this.close_in_page(window, cx) {
                    this.request_close(true, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle_tab(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousTab, window, cx| this.cycle_tab(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &SplitRight, window, cx| {
                this.split(Axis::Horizontal, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &SplitDown, window, cx| {
                    this.split(Axis::Vertical, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &NextPane, window, cx| this.cycle_pane(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousPane, window, cx| this.cycle_pane(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &FocusLeft, window, cx| {
                this.directional(true, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusRight, window, cx| {
                this.directional(true, true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusUp, window, cx| {
                this.directional(false, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusDown, window, cx| {
                this.directional(false, true, window, cx)
            }))
            .on_action(cx.listener(|this, action: &SaveRunbook, window, cx| {
                this.open_notes(window, cx);
                if let Some((notes, _)) = &this.notes {
                    notes.update(cx, |notes, cx| notes.review_runbook(&action.0, window, cx));
                }
            }))
            .on_action(cx.listener(|this, action: &SaveBlockCommand, window, cx| {
                this.open_palette(">", window, cx);
                if let Some((palette, _)) = &this.palette {
                    let command = action.0.clone();
                    palette.update(cx, |palette, cx| palette.save_command(command, window, cx));
                }
            }))
            .on_action(cx.listener(|this, action: &PreviewPath, window, cx| {
                if let Some(pane) = this
                    .tabs
                    .get(this.active_tab)
                    .and_then(|tab| this.views.get(&tab.active))
                    .map(|view| view.pane.read(cx))
                    .filter(|pane| pane.in_ssh())
                {
                    if let Some(target) = pane.remote_tools() {
                        let saved = this
                            .tabs
                            .get(this.active_tab)
                            .and_then(|tab| this.views.get(&tab.active))
                            .is_some_and(|view| view.ssh.is_some());
                        this.explorer.update(cx, |explorer, cx| {
                            explorer.set_remote_root(Some(target), saved, window, cx);
                            explorer.open_file(action.0.clone(), window, cx);
                        });
                    }
                    return;
                }
                let root = this
                    .current_cwd(cx)
                    .and_then(|cwd| cwd.into_os_string().into_string().ok());
                if let Some(root) = root {
                    let path = action.0.clone();
                    let preview = this.explorer.read(cx).preview.clone();
                    preview.update(cx, |preview, cx| preview.open(root, path, window, cx));
                }
            }))
            .on_action(cx.listener(|this, action: &SelectTab, window, cx| {
                this.select_tab(action.0, window, cx)
            }))
            .on_action(cx.listener(|_, _: &FontIncrease, _, cx| prefs::step_font_size(1, cx)))
            .on_action(cx.listener(|_, _: &FontDecrease, _, cx| prefs::step_font_size(-1, cx)))
            .on_action(cx.listener(|this, _: &ClearTerminal, _, cx| {
                if let Some(tab) = this.tabs.get(this.active_tab) {
                    this.views[&tab.active]
                        .pane
                        .update(cx, |pane, cx| pane.clear(cx));
                }
            }))
            .on_action(cx.listener(|this, action: &Blocks, window, cx| {
                if action.0 == BlockCommand::Timeline {
                    return this.show_timeline(window, cx);
                }
                if let Some(tab) = this.tabs.get(this.active_tab) {
                    this.views[&tab.active]
                        .pane
                        .update(cx, |pane, cx| pane.block_command(action.0, window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &FindTerminal, window, cx| {
                if let Some(tab) = this.tabs.get(this.active_tab) {
                    this.views[&tab.active]
                        .pane
                        .update(cx, |pane, cx| pane.toggle_find(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &FocusComposer, window, cx| {
                if let Some(tab) = this.tabs.get(this.active_tab) {
                    this.views[&tab.active]
                        .pane
                        .read(cx)
                        .composer_focus(cx)
                        .focus(window, cx);
                } else {
                    this.new_tab(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Maximize, _, cx| this.toggle_maximize(cx)))
            .on_action(cx.listener(|this, _: &SyncScroll, _, cx| this.toggle_scroll_sync(cx)))
            .on_action(cx.listener(|this, _: &ToggleFloating, window, cx| {
                if !this.ignores_shortcut(cx) {
                    this.toggle_floating(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleZen, window, cx| {
                if !this.ignores_shortcut(cx) {
                    this.toggle_zen(window, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette("", window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenFiles, window, cx| this.open_palette("@", window, cx)),
            )
            .on_action(cx.listener(|this, _: &OpenSavedCommands, window, cx| {
                this.open_palette(">", window, cx)
            }))
            .child(if zen {
                self.zen_bar(window, cx)
            } else {
                self.title_bar(vertical, window, cx)
            })
            .child({
                let frame = Prefs::get(cx).frame_fill(theme.frame);
                // Everything under the title bar sits in cards on the frame.
                let content = div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(ui::GAP))
                    .px(px(ui::GAP))
                    .pb(px(ui::GAP));
                let page = div().flex().flex_col().flex_1().min_w_0().min_h_0();
                match self.page {
                    Page::Dashboard => {
                        content.child(ui::card(self.dashboard_page(window, cx), frame).flex_1())
                    }
                    Page::Network => {
                        content.child(ui::card(page.child(self.network.0.clone()), frame).flex_1())
                    }
                    Page::Monitor => content.child(
                        ui::card(
                            page.children(
                                self.monitor.as_ref().map(|(monitor, _)| monitor.clone()),
                            ),
                            frame,
                        )
                        .flex_1(),
                    ),
                    Page::Ssh(_) => {
                        content.child(ui::card(page.children(self.ssh.clone()), frame).flex_1())
                    }
                    // Notes, Database and Docker draw their own cards.
                    Page::Notes => {
                        content.children(self.notes.as_ref().map(|(notes, _)| notes.clone()))
                    }
                    Page::Database => content.children(self.database.clone()),
                    Page::Docker => {
                        content.children(self.docker.as_ref().map(|(docker, _)| docker.clone()))
                    }
                    Page::Terminal => {
                        let explorer_handle = self
                            .explorer_visible
                            .then(|| self.explorer.read(cx).handle(theme))
                            .filter(|_| !zen);

                        let vertical = vertical && !zen;
                        content
                            .children(
                                vertical.then(|| {
                                    ui::card(self.tab_rail(window, cx), frame).flex_none()
                                }),
                            )
                            .children(
                                (vertical && !Prefs::get(cx).settings.vertical_tabs_collapsed)
                                    .then(|| self.rail_handle(theme)),
                            )
                            .children((!zen && self.explorer_slot.present()).then(|| {
                                let width = self.explorer.read(cx).width();
                                let card = ui::card(self.explorer.clone(), frame)
                                    .debug_selector(|| "explorer-card".into());
                                self.explorer_slot.wrap(card, width, ui::GAP)
                            }))
                            .children(explorer_handle)
                            .child(
                                div()
                                    .relative()
                                    .flex()
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .child(panel)
                                    .children(shield),
                            )
                    }
                }
            })
            .children(self.popup_menu(window, cx))
            .children(self.git.clone())
            .children(self.palette.as_ref().map(|(palette, _)| palette.clone()))
            .children(self.settings.as_ref().map(|(panel, _)| panel.clone()))
            .children(self.rename_dialog(window, cx))
            .map(|root| {
                #[cfg(target_os = "linux")]
                let root = root.children(crate::notes::native_menu::render(cx));
                root
            })
            .children(self.error.map(|error| {
                div()
                    .px_2()
                    .text_sm()
                    .text_color(rgb(theme.warning))
                    .child(t(error))
            }))
    }
}
