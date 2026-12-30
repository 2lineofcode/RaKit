//! Composer context, empty terminal shortcuts and split hints.

use super::*;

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
}

/// The keys bound to `action` in a terminal. While rendering there is no key
/// context, so this names the terminal's.
fn shortcut_of(action: &dyn Action, window: &Window) -> Option<String> {
    let context = KeyContext::parse(crate::workspace::TERMINAL_CONTEXT).ok()?;
    let binding = window.highest_precedence_binding_for_action_in_context(action, context)?;
    Some(crate::ui::shortcut(binding))
}

fn greeting() -> &'static str {
    // SAFETY: `time` accepts null, and `localtime_r` only writes into `local`.
    let hour = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut local: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut local);
        local.tm_hour
    };
    match hour {
        4..11 => "Good morning",
        11..15 => "Good day",
        15..19 => "Good afternoon",
        _ => "Good evening",
    }
}

#[derive(serde::Deserialize)]
pub(super) struct Joke {
    en: String,
    id: String,
}

static JOKES: std::sync::LazyLock<Vec<Joke>> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../rakit-core/assets/it-jokes.json"))
        .expect("invalid IT jokes")
});

pub(super) fn random_joke() -> &'static Joke {
    &JOKES[uuid::Uuid::new_v4().as_u128() as usize % JOKES.len()]
}

/// Greeting, joke and shortcut hints for an empty, unsplit terminal.
pub(super) fn empty_header(
    joke: &'static Joke,
    theme: Theme,
    window: &Window,
    cx: &Context<Pane>,
) -> Div {
    use crate::workspace::{OpenPalette, SplitDown, SplitRight, ToggleExplorer};

    let quake = crate::quake::shortcut(cx).map(|key| {
        rakit_core::keybindings::format_chord(
            &key.to_lowercase()
                .replace("super", "cmd")
                .replace("backquote", "`"),
        )
    });
    let hints = [
        ("Split Right", shortcut_of(&SplitRight, window)),
        ("Split Down", shortcut_of(&SplitDown, window)),
        ("Toggle Explorer", shortcut_of(&ToggleExplorer, window)),
        ("Ask AI", Some("??".to_owned())),
        ("Quake mode", quake),
        ("Command Palette", shortcut_of(&OpenPalette, window)),
    ];
    let shortcuts = div()
        .flex_none()
        .flex()
        .flex_col()
        .text_size(ui_text(11.))
        .text_color(rgb(theme.secondary))
        .children(hints.into_iter().map(|(name, shortcut)| {
            let row = div()
                .id(SharedString::from(format!("terminal-hint-{name}")))
                .debug_selector(move || format!("terminal-hint-{name}"))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .px(px(8.))
                .py(px(3.))
                .child(t(name))
                .children(shortcut.map(|key| crate::ui::keycap(key, theme)));
            div()
                .when(matches!(name, "Toggle Explorer" | "Quake mode"), |group| {
                    group.child(div().mx(px(8.)).my(px(4.)).h(px(1.)).bg(rgb(theme.line)))
                })
                .child(row)
        }));
    let username = std::env::var("USER")
        .ok()
        .filter(|user| !user.trim().is_empty());
    let greeting = div()
        .id("terminal-greeting")
        .debug_selector(|| "terminal-greeting".into())
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(6.))
        .py(px(3.))
        .overflow_hidden()
        .text_size(ui_text(11.))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(theme.secondary))
        .child(div().flex_none().child(t(greeting()).to_uppercase()))
        .children(username.map(|user| {
            crate::ui::keycap(user.trim().to_uppercase(), theme)
                .flex_shrink(1.)
                .min_w_0()
                .truncate()
                .text_size(ui_text(11.))
        }));
    let dismiss = crate::ui::checkbox(
        "hide-terminal-shortcuts",
        t("Don't show again"),
        false,
        theme,
    )
    .on_click(cx.listener(|pane, checked: &bool, window, cx| {
        if *checked {
            cx.global_mut::<Prefs>().settings.show_terminal_shortcuts = false;
            crate::prefs::remember(
                rakit_core::settings::SHOW_TERMINAL_SHORTCUTS,
                false.into(),
                cx,
            );
            pane.input_focus(cx).focus(window, cx);
            cx.refresh_windows();
        }
    }));
    div()
        .absolute()
        .top(px(8.))
        .left(px(16.))
        .right(px(8.))
        .bottom(px(12.))
        .opacity(0.55)
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .overflow_hidden()
                .flex()
                .items_start()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .child(greeting)
                        .child(
                            div()
                                .id("terminal-joke")
                                .debug_selector(|| "terminal-joke".into())
                                .text_size(ui_text(12.))
                                .line_height(ui_text(20.))
                                .italic()
                                .text_color(rgb(theme.secondary))
                                .opacity(0.55)
                                .child(match rakit_core::i18n::language() {
                                    rakit_core::i18n::Language::English => joke.en.as_str(),
                                    rakit_core::i18n::Language::Indonesian => joke.id.as_str(),
                                }),
                        ),
                )
                .child(shortcuts),
        )
        .child(
            div().flex().justify_end().pr(px(8.)).child(
                div()
                    .id("terminal-dismiss")
                    .debug_selector(|| "terminal-dismiss".into())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(dismiss),
            ),
        )
}

#[cfg(test)]
mod tests {
    use super::JOKES;
    #[test]
    fn jokes_are_complete_and_distinct() {
        use std::collections::HashSet;
        let mut english = HashSet::new();
        let mut indonesian = HashSet::new();
        assert!(JOKES.len() >= 100);
        for joke in JOKES.iter() {
            for (text, seen) in [(&joke.en, &mut english), (&joke.id, &mut indonesian)] {
                assert!(
                    !text.trim().is_empty() && seen.insert(text.trim()),
                    "{text}"
                );
            }
        }
    }
}
