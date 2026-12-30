use super::*;
use std::rc::Rc;

type Run = Rc<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

struct Entry {
    label: SharedString,
    shortcut: SharedString,
    icon: Option<&'static str>,
    enabled: bool,
    separated: bool,
    /// A color swatch: its shade and whether it is the tab's color.
    swatch: Option<(u32, bool)>,
    run: Run,
}

fn entry(
    label: impl Into<SharedString>,
    run: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) -> Entry {
    Entry {
        label: label.into(),
        shortcut: "".into(),
        icon: None,
        enabled: true,
        separated: false,
        swatch: None,
        run: Rc::new(run),
    }
}

fn tooltip(text: SharedString) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| crate::ui::tooltip(text.clone()).build(window, cx)
}

impl Workspace {
    pub(in crate::workspace) fn toggle_app_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.menu.as_ref().is_some_and(|menu| menu.tab.is_none()) {
            self.close_menu(window, cx);
        } else {
            self.open_menu(None, window, cx);
        }
    }

    pub(super) fn open_menu(
        &mut self,
        tab: Option<(u32, Point<Pixels>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.menu = Some(Menu {
            tab,
            highlight: 0,
            focus,
        });
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            // Give the keyboard back, unless it has already moved elsewhere.
            if menu.focus.is_focused(window) {
                self.focus_active(window, cx);
            }
            cx.notify();
        }
    }

    fn entries(&self, window: &Window, cx: &App) -> Vec<Entry> {
        let Some(menu) = &self.menu else {
            return Vec::new();
        };
        let Some((id, _)) = menu.tab else {
            // The key bound now, so a remap shows too.
            let bound = |action: &dyn Action| -> SharedString {
                window
                    .highest_precedence_binding_for_action(action)
                    .map(crate::ui::shortcut)
                    .unwrap_or_default()
                    .into()
            };
            return vec![
                Entry {
                    shortcut: bound(&OpenNetwork),
                    icon: Some("menu-network"),
                    ..entry(t("Network Tools"), |this, window, cx| {
                        this.open_network(window, cx)
                    })
                },
                Entry {
                    shortcut: bound(&OpenNotes),
                    icon: Some("file-text"),
                    ..entry(t("Notes"), |this, window, cx| this.open_notes(window, cx))
                },
                Entry {
                    shortcut: bound(&OpenSsh),
                    icon: Some("menu-ssh"),
                    ..entry(t("SSH workspace"), |this, window, cx| {
                        this.open_ssh(window, cx)
                    })
                },
                Entry {
                    shortcut: bound(&OpenDatabase),
                    icon: Some("database"),
                    ..entry(t("Database workspace"), |this, window, cx| {
                        this.open_database(window, cx)
                    })
                },
                Entry {
                    shortcut: bound(&OpenDocker),
                    icon: Some("docker-container"),
                    ..entry(t("Docker"), |this, window, cx| this.open_docker(window, cx))
                },
                Entry {
                    shortcut: bound(&OpenSystemMonitor),
                    icon: Some("pulse"),
                    separated: true,
                    ..entry(t("System Monitor"), |this, window, cx| {
                        this.open_monitor(window, cx)
                    })
                },
                Entry {
                    shortcut: bound(&OpenAgentDashboard),
                    icon: Some("terminal"),
                    ..entry(t("Agent Dashboard"), |this, window, cx| {
                        this.open_dashboard(window, cx)
                    })
                },
                Entry {
                    shortcut: bound(&crate::workspace::OpenPalette),
                    icon: Some("list-selection"),
                    separated: true,
                    ..entry(t("Command Palette"), |this, window, cx| {
                        this.open_palette("", window, cx)
                    })
                },
                Entry {
                    shortcut: bound(&crate::workspace::OpenSettings),
                    icon: Some("menu-settings"),
                    ..entry(t("Settings"), |this, window, cx| {
                        this.open_settings(window, cx)
                    })
                },
            ];
        };
        let Some(index) = self.index_of(id) else {
            return Vec::new();
        };
        let prefs = Prefs::get(cx);
        let theme = prefs.theme;
        let vertical = prefs.settings.vertical_tabs;
        let sticky = prefs.settings.sticky_headers;
        let tab = &self.tabs[index];
        let pinned = tab.pinned;
        let title = self.title(tab, cx);
        let neighbor = |at: Option<usize>| {
            at.and_then(|at| self.tabs.get(at))
                .filter(|other| other.pinned == pinned)
                .map(|other| other.id)
        };
        let before = neighbor(index.checked_sub(1));
        let after = neighbor(Some(index + 1));
        let move_to = move |other: Option<u32>| {
            move |this: &mut Workspace, _: &mut Window, cx: &mut Context<Workspace>| {
                if let Some(other) = other {
                    this.move_tab(id, other, cx);
                }
            }
        };
        let mut entries = vec![
            entry(
                if pinned { t("Unpin tab") } else { t("Pin tab") },
                move |this, _, _| {
                    this.reorder(|tabs| {
                        if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == id) {
                            tab.pinned = !tab.pinned;
                        }
                    });
                },
            ),
            Entry {
                separated: true,
                ..entry(t("Copy tab title"), move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(title.clone()))
                })
            },
            entry(t("Rename tab"), move |this, window, cx| {
                this.start_rename(id, window, cx)
            }),
            Entry {
                enabled: tab.name.is_some(),
                ..entry(t("Reset tab name"), move |this, _, _| {
                    if let Some(index) = this.index_of(id) {
                        this.tabs[index].name = None;
                    }
                })
            },
            Entry {
                separated: true,
                enabled: before.is_some(),
                ..entry(
                    if vertical {
                        t("Move tab up")
                    } else {
                        t("Move tab left")
                    },
                    move_to(before),
                )
            },
            Entry {
                enabled: after.is_some(),
                ..entry(
                    if vertical {
                        t("Move tab down")
                    } else {
                        t("Move tab right")
                    },
                    move_to(after),
                )
            },
            Entry {
                separated: true,
                ..entry(t("Close tab"), move |this, window, cx| {
                    this.request_close_in(id, None, window, cx)
                })
            },
            entry(
                if sticky {
                    t("Hide sticky command headers")
                } else {
                    t("Show sticky command headers")
                },
                |_, window, cx| window.dispatch_action(Box::new(crate::workspace::StickyAll), cx),
            ),
        ];
        // The default color and RaKit's six accents.
        let current = tab.color.as_deref();
        for (number, color) in [None]
            .into_iter()
            .chain(ACCENTS.iter().map(Some))
            .enumerate()
        {
            let name = color.map(|(name, ..)| *name);
            let shade = color.map_or(
                theme.muted,
                |&(_, _, dark, light)| {
                    if theme.dark { dark } else { light }
                },
            );
            let label = color.map_or_else(
                || "Default tab color".to_owned(),
                |(_, label, ..)| format!("{label} tab color"),
            );
            entries.push(Entry {
                separated: number == 0,
                swatch: Some((shade, current == name)),
                ..entry(label, move |this, _, _| {
                    if let Some(index) = this.index_of(id) {
                        this.tabs[index].color = name.map(str::to_owned);
                    }
                })
            });
        }
        let pane = tab.active;
        if self.views[&pane].ssh.is_some() {
            entries.push(entry(t("Reconnect SSH"), move |this, window, cx| {
                this.reconnect_ssh(pane, window, cx);
            }));
        }
        entries
    }

    fn run_entry(&mut self, run: &Run, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
        run(self, window, cx);
        cx.notify();
    }

    fn menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.entries(window, cx);
        let enabled: Vec<_> = (0..entries.len())
            .filter(|index| entries[*index].enabled)
            .collect();
        let Some(menu) = &mut self.menu else {
            return;
        };
        let position = enabled
            .iter()
            .position(|index| *index == menu.highlight)
            .unwrap_or(0);
        let count = enabled.len().max(1);
        let step = |by: usize| enabled.get((position + by) % count).copied().unwrap_or(0);
        match event.keystroke.key.as_str() {
            "down" => menu.highlight = step(1),
            "up" => menu.highlight = step(count - 1),
            "home" => menu.highlight = enabled.first().copied().unwrap_or(0),
            "end" => menu.highlight = enabled.last().copied().unwrap_or(0),
            "enter" | "space" => {
                if let Some(entry) = entries.get(menu.highlight).filter(|entry| entry.enabled) {
                    let run = entry.run.clone();
                    self.run_entry(&run, window, cx);
                }
            }
            "escape" | "tab" => self.close_menu(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The tab's context menu at the pointer, or the app menu under its button.
    pub(in crate::workspace) fn popup_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let theme = Prefs::get(cx).theme;
        let position = menu.tab.map(|(_, position)| position);
        let wide = position.is_none();
        let highlight = menu.highlight;
        let mut rows = Vec::new();
        let mut swatches = Vec::new();
        for (number, item) in self.entries(window, cx).into_iter().enumerate() {
            let separator = div().h(px(1.)).mx(px(3.)).my(px(4.)).bg(rgb(theme.line));
            let run = item.run.clone();
            let row = div()
                .id(("menu-item", number))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| this.run_entry(&run, window, cx)));
            if let Some((shade, chosen)) = item.swatch {
                if item.separated {
                    rows.push(separator.into_any_element());
                }
                swatches.push(
                    row.size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .border_2()
                        .border_color(if chosen || number == highlight {
                            rgb(theme.accent).into()
                        } else {
                            transparent_black()
                        })
                        .tooltip(tooltip(item.label))
                        .child(div().size(px(14.)).rounded_full().bg(rgb(shade))),
                );
                continue;
            }
            if item.separated {
                rows.push(separator.into_any_element());
            }
            let enabled = item.enabled;
            rows.push(
                div()
                    .id(("menu-row", number))
                    .child(
                        row.flex()
                            .items_center()
                            .gap(px(9.))
                            .px(px(8.))
                            .py(px(5.))
                            .when(wide, |row| row.h(px(32.)))
                            .rounded(px(4.))
                            .when(number == highlight && enabled, |row| {
                                row.bg(rgb(theme.accent_soft))
                            })
                            .when(!enabled, |row| row.opacity(0.4).cursor_default())
                            // The pointer moves the one highlight, as focus does in RaKit.
                            .when(enabled, |row| {
                                row.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                    if *hovered && let Some(menu) = &mut this.menu {
                                        menu.highlight = number;
                                        cx.notify();
                                    }
                                }))
                            })
                            .children(item.icon.map(|name| icon(name, 18., theme.text)))
                            .child(div().flex_1().child(item.label))
                            .child(
                                div()
                                    .text_size(ui_text(10.))
                                    .text_color(rgb(theme.muted))
                                    .child(item.shortcut),
                            ),
                    )
                    // A disabled item swallows the click.
                    .when(!enabled, |row| {
                        row.capture_any_mouse_down(|_, _, cx| cx.stop_propagation())
                    })
                    .into_any_element(),
            );
        }
        let surface = ui::popup(theme)
            .track_focus(&menu.focus)
            .on_key_down(cx.listener(Self::menu_key))
            .min_w(px(if wide { 210. } else { 170. }))
            .p(px(5.))
            .on_mouse_down_out(
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    // The app menu's own button closes it through its click.
                    let trigger = wide
                        && event.position.y < px(TITLE_HEIGHT)
                        && event.position.x > window.viewport_size().width - px(40.);
                    if !trigger {
                        this.close_menu(window, cx);
                    }
                }),
            )
            .children(rows)
            .when(!swatches.is_empty(), |menu| {
                menu.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .px(px(3.))
                        .py(px(5.))
                        .children(swatches),
                )
            });
        let surface = surface.menu_in("tab-menu");
        Some(match position {
            Some(position) => deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(4.))
                    .child(surface),
            )
            .with_priority(1)
            .into_any_element(),
            None => div()
                .absolute()
                .top(px(TITLE_HEIGHT - 1.))
                .right(px(8.))
                .child(surface)
                .into_any_element(),
        })
    }
}

#[cfg(test)]
mod tests {
    #[gpui::test]
    fn app_menu_uses_remapped_shortcuts(cx: &mut gpui::TestAppContext) {
        use crate::workspace::{OpenPalette, OpenSettings, test_support};
        use gpui::KeyBinding;
        let (harness, view, cx) = test_support::open(cx);
        view.update_in(cx, |ws, window, cx| {
            cx.bind_keys([
                KeyBinding::new("ctrl-7", OpenPalette, None),
                KeyBinding::new("ctrl-8", OpenSettings, None),
            ]);
            ws.toggle_app_menu(window, cx);
            let entries = ws.entries(window, cx);
            for (label, binding) in [
                (
                    "Command Palette",
                    KeyBinding::new("ctrl-7", OpenPalette, None),
                ),
                ("Settings", KeyBinding::new("ctrl-8", OpenSettings, None)),
            ] {
                let entry = entries
                    .iter()
                    .find(|entry| entry.label == super::t(label))
                    .unwrap();
                assert_eq!(entry.shortcut.as_ref(), crate::ui::shortcut(binding));
            }
        });
        harness.close(cx);
    }
}
