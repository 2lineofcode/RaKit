//! Composer context, empty terminal shortcuts and split hints.

use super::*;
use crate::motion::Motion as _;

/// `3409` as `3,409`, as RaKit's locale writes it.
fn grouped(number: impl ToString) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

impl Pane {
    /// The folder, branch and change chips of RaKit's composer.
    pub(super) fn context_row(
        &self,
        shell: &rakit_terminal::ShellContext,
        message: Option<&str>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let chip = |id: &'static str, color: u32| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(5.))
                .py(px(1.))
                .min_w_0()
                .rounded(px(crate::ui::CONTROL_RADIUS))
                .bg(rgb(theme.control))
                .text_color(rgb(color))
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |item| item.bg(rgb(theme.raised)))
        };
        let git = self
            .git_summary
            .as_ref()
            .filter(|_| !shell.remote || shell.remote_cwd.is_some());
        // Records the chip it is inside of, for the picker to sit on.
        let measure = |slot: usize| {
            let chips = self.chips.clone();
            canvas(move |bounds, _, _| chips[slot].set(bounds), |_, _, _, _| ())
                .absolute()
                .inset_0()
        };
        let context = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(6.))
            .min_w_0()
            .text_size(ui_text(10.))
            .line_height(ui_text(14.))
            .font_weight(FontWeight::BOLD)
            .font_family("Menlo")
            .children(
                shell
                    .remote_cwd
                    .as_ref()
                    .and_then(|_| {
                        shell
                            .remote_history_host
                            .as_ref()
                            .map(|(_, user, host)| format!("{user}@{host}"))
                            .or_else(|| self.ssh_identity.as_ref().map(|(_, at)| at.to_string()))
                    })
                    .map(|host| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .px(px(5.))
                            .py(px(1.))
                            .min_w_0()
                            .max_w(px(220.))
                            .rounded(px(crate::ui::CONTROL_RADIUS))
                            .bg(rgb(theme.accent_soft))
                            .text_color(rgb(theme.accent))
                            .whitespace_nowrap()
                            .child(icon("server", 11., theme.accent))
                            .child(div().truncate().child(host))
                    }),
            )
            .children(shell.remote_cwd.as_ref().map(|cwd| {
                chip("chip-ssh", theme.accent)
                    .max_w(px(320.))
                    // The open picker would have the hint lying across it.
                    .when(self.picker.is_none(), |chip| {
                        let full = SharedString::from(cwd.clone());
                        chip.tooltip(move |window, cx| {
                            crate::ui::tooltip(full.clone()).build(window, cx)
                        })
                    })
                    .child(icon("folder", 11., theme.accent))
                    .child(
                        div()
                            .truncate()
                            .child(short_home(cwd, &shell.remote_catalog.home)),
                    )
                    .relative()
                    .child(measure(0))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let above = this.chips[0].get().origin - point(px(0.), px(6.));
                        this.open_picker(picker::Kind::Folder, above, window, cx)
                    }))
            }))
            .children(shell.cwd.as_ref().map(|cwd| {
                chip("chip-folder", theme.accent)
                    // The open picker would have the hint lying across it.
                    .when(self.picker.is_none(), |chip| {
                        let full = SharedString::from(cwd.clone());
                        chip.tooltip(move |window, cx| {
                            crate::ui::tooltip(full.clone()).build(window, cx)
                        })
                    })
                    .child(icon("folder", 11., theme.accent))
                    .child(div().truncate().child(short_path(cwd)))
                    .relative()
                    .child(measure(0))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let above = this.chips[0].get().origin - point(px(0.), px(6.));
                        this.open_picker(picker::Kind::Folder, above, window, cx)
                    }))
            }))
            .children(git.map(|git| {
                chip("chip-branch", theme.success)
                    .max_w(px(220.))
                    .child(icon("git-branch", 11., theme.success))
                    .child(div().truncate().child(git.branch.clone()))
                    .relative()
                    .child(measure(1))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let above = this.chips[1].get().origin - point(px(0.), px(6.));
                        this.open_picker(picker::Kind::Branch, above, window, cx)
                    }))
            }))
            .children(git.map(|git| {
                let clean = git.files == 0
                    && git
                        .lines
                        .as_ref()
                        .is_some_and(|lines| lines.added == 0 && lines.removed == 0);
                // The floating window has no Git panel to open.
                let chip = chip("chip-changes", theme.secondary).when(!self.floating, |chip| {
                    chip.on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(crate::workspace::ToggleGit), cx)
                    })
                });
                if clean {
                    return chip.child("±").child("0");
                }
                chip.child(icon("file-text", 11., theme.secondary))
                    .child(git.files.to_string())
                    .child("·")
                    .map(|chip| match &git.lines {
                        Some(lines) => chip
                            .child(
                                div()
                                    .text_color(rgb(theme.success))
                                    .child(format!("+{}", grouped(lines.added))),
                            )
                            .child(
                                div()
                                    .text_color(rgb(theme.error))
                                    .child(format!("−{}", grouped(lines.removed))),
                            ),
                        None => chip.child("—"),
                    })
            }))
            .children(self.ai_chips(theme, cx))
            .children(message.map(|message| {
                div()
                    .text_color(rgb(theme.warning))
                    .child(message.to_owned())
            }));
        let Some(waiting) = self.inbox_waiting else {
            return context;
        };
        let inbox = crate::ui::action_button(
            "composer-inbox",
            "bell",
            t("Agent Inbox"),
            theme.secondary,
            theme,
        )
        .debug_selector(|| "composer-inbox".into())
        .h(px(18.))
        .relative()
        .child(measure(2))
        .when(waiting > 0, |button| {
            button.child(
                crate::ui::badge(waiting.to_string(), Some(theme.warning), theme)
                    .py_0()
                    .text_size(ui_text(10.)),
            )
        })
        .on_click(cx.listener(|this, _, _, cx| {
            let bounds = this.chips[2].get();
            cx.emit(ShowInbox(point(bounds.right(), bounds.top() - px(6.))));
        }));
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_w_0()
            .child(context.flex_1())
            .child(inbox)
    }

    pub(super) fn empty_shortcuts(
        &self,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        use crate::workspace::{OpenPalette, OpenSettings, ToggleExplorer};

        let actions: [(_, _, Box<dyn Action>); 3] = [
            ("Command Palette", "list-selection", Box::new(OpenPalette)),
            ("Toggle Explorer", "folder-open", Box::new(ToggleExplorer)),
            ("Settings", "settings", Box::new(OpenSettings)),
        ];
        let row = |name: &'static str, glyph: &'static str, shortcut: Option<String>| {
            crate::ui::list_row(name, false, theme)
                .role(Role::Button)
                .aria_label(t(name))
                .tab_index(0)
                .focus_visible(move |row| row.bg(rgb(theme.raised)))
                .flex_none()
                .h(px(crate::ui::CONTROL_HEIGHT))
                .gap(px(6.))
                .px(px(8.))
                .child(icon(glyph, 14., theme.secondary))
                .child(t(name))
                .children(shortcut.map(|shortcut| crate::ui::keycap(shortcut, theme)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        let rows = actions.into_iter().map(|(name, glyph, action)| {
            let shortcut = shortcut_of(action.as_ref(), window);
            row(name, glyph, shortcut).on_click(cx.listener(move |pane, _, window, cx| {
                pane.input_focus(cx).focus(window, cx);
                window.dispatch_action(action.boxed_clone(), cx);
            }))
        });
        let ask = self.composer_ready().then(|| {
            row("Ask AI", "sparkles", Some("??".to_owned())).on_click(cx.listener(
                |pane, _, window, cx| {
                    if !pane.composer_ready() {
                        return;
                    }
                    if pane.composer.read(cx).value().starts_with("?? ") {
                        pane.composer_focus(cx).focus(window, cx);
                    } else {
                        pane.composer
                            .update(cx, |editor, cx| editor.set_selected_range(0..0, cx));
                        pane.compose("?? ", window, cx);
                    }
                },
            ))
        });
        let dismiss = crate::ui::checkbox(
            "hide-terminal-shortcuts",
            t("Don't show again"),
            false,
            theme,
        )
        .on_click(cx.listener(|pane, checked: &bool, window, cx| {
            if *checked {
                cx.global_mut::<Prefs>().settings.show_terminal_shortcuts = false;
                crate::prefs::remember(SHOW_TERMINAL_SHORTCUTS, false.into(), cx);
                pane.input_focus(cx).focus(window, cx);
                cx.refresh_windows();
            }
        }));
        let start = self.start_cards(theme, self.area, cx);
        let shortcuts = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .text_size(ui_text(12.))
            .children(rows)
            .children(ask);
        let content = div()
            .id("terminal-shortcuts")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .min_h_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .p(px(12.))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(640.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(14.))
                            .text_size(ui_text(13.))
                            .text_color(rgb(theme.secondary))
                            .child(start)
                            .child(shortcuts)
                            .drop_in("terminal-start"),
                    ),
            );
        // The opt-out sits in its own corner, clear of the things to click.
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .child(content)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .justify_end()
                    .px(px(12.))
                    .pb(px(6.))
                    .text_size(ui_text(12.))
                    .text_color(rgb(theme.secondary))
                    .child(
                        div()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(dismiss),
                    ),
            )
    }
}

/// The keys bound to `action` in a terminal. While rendering there is no key
/// context, so this names the terminal's.
fn shortcut_of(action: &dyn Action, window: &Window) -> Option<String> {
    let context = KeyContext::parse(crate::workspace::TERMINAL_CONTEXT).ok()?;
    let binding = window.highest_precedence_binding_for_action_in_context(action, context)?;
    Some(crate::ui::shortcut(binding))
}

/// Terminal shortcuts, in the corner of a tab's only pane.
pub(super) fn split_hint(theme: Theme, window: &Window, cx: &Context<Pane>) -> Div {
    use crate::workspace::{OpenPalette, OpenSettings, SplitDown, SplitRight};

    let actions: [(_, Option<Box<dyn Action>>); 4] = [
        ("Split Right", Some(Box::new(SplitRight))),
        ("Split Down", Some(Box::new(SplitDown))),
        ("Quake mode", None),
        ("Command Palette", Some(Box::new(OpenPalette))),
    ];
    div()
        .absolute()
        .top(px(8.))
        .right(px(8.))
        .flex()
        .flex_col()
        .text_size(ui_text(11.))
        .text_color(rgb(theme.secondary))
        .children(actions.into_iter().map(|(name, action)| {
            let shortcut = match &action {
                Some(action) => shortcut_of(action.as_ref(), window),
                None => Some(crate::quake::shortcut(cx).map_or_else(
                    || t("Settings").to_owned(),
                    |key| {
                        rakit_core::keybindings::format_chord(
                            &key.to_lowercase()
                                .replace("super", "cmd")
                                .replace("backquote", "`"),
                        )
                    },
                )),
            };
            // Faint until the pointer is on it, so it stays out of the way.
            let faint = |content: AnyElement| {
                div()
                    .opacity(0.55)
                    .group_hover(name, |content| content.opacity(1.))
                    .child(content)
            };
            let action_is_quake = action.is_none();
            let row =
                crate::ui::list_row(name, false, theme)
                    .group(name)
                    .debug_selector(move || format!("terminal-hint-{name}"))
                    .role(Role::Button)
                    .aria_label(t(name))
                    .tab_index(0)
                    .focus_visible(move |row| row.bg(rgb(theme.raised)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(8.))
                    .py(px(3.))
                    .child(faint(t(name).into_any_element()))
                    .children(shortcut.map(|shortcut| {
                        faint(crate::ui::keycap(shortcut, theme).into_any_element())
                    }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        pane.input_focus(cx).focus(window, cx);
                        if let Some(action) = &action {
                            window.dispatch_action(action.boxed_clone(), cx);
                        } else if crate::quake::shortcut(cx).is_some() {
                            crate::quake::toggle(cx);
                        } else {
                            window.dispatch_action(Box::new(OpenSettings), cx);
                        }
                    }));
            div()
                .when(action_is_quake, |group| {
                    group.child(div().mx(px(8.)).my(px(4.)).h(px(1.)).bg(rgb(theme.line)))
                })
                .child(row)
        }))
}
