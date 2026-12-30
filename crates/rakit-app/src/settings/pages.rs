//! Layout of each settings tab.

use super::*;

impl SettingsPanel {
    /// The sections of the selected tab.
    pub(super) fn page(
        &mut self,
        choices: &[Choice],
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        match (self.destination, self.tab) {
            ("Network Tools", tab) => {
                let notifications = Prefs::get(cx).settings.ping_notifications;
                let fields: &[_] = match tab {
                    "Ping" => &PING,
                    "Traceroute" => &TRACEROUTE,
                    _ => &PORT_SCAN,
                };
                let rows = fields
                    .iter()
                    .map(|&(label, field)| {
                        let control = match field {
                            NetworkControl::Toggle(path) => self.check(choices, path, theme, cx),
                            NetworkControl::Numeric(path) => disabled(
                                self.number(path, t(label), theme, window, cx),
                                path == "/ping/notificationMisses" && !notifications,
                            ),
                            NetworkControl::ClearHistory => {
                                button("clear-trace-history", t("Clear history"), theme)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_clear_trace = true;
                                        cx.notify();
                                    }))
                                    .into_any_element()
                            }
                        };
                        self.row(theme, t(label), "", control, cx)
                    })
                    .collect();
                vec![group(t(tab), rows, theme)]
            }
            ("AI", _) => self.ai_page(choices, theme, window, cx),
            #[cfg(target_os = "linux")]
            ("General", "System Tray") => self.system_tray_page(choices, theme, cx),
            ("General", "Menu Bar") => self.menu_bar_page(choices, theme, cx),
            ("General", _) => self.appearance_page(choices, theme, window, cx),
            ("Terminal", "Appearance") => self.terminal_appearance_page(choices, theme, window, cx),
            ("Terminal", "Input") => self.terminal_input_page(choices, theme, window, cx),
            ("Terminal", "Quake") => self.quake_page(choices, theme, window, cx),
            ("Terminal", "Agents") => self.agents_page(choices, theme, window, cx),
            _ => self.notifications_page(choices, theme, window, cx),
        }
    }

    #[cfg(target_os = "linux")]
    fn system_tray_page(
        &mut self,
        choices: &[Choice],
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let show_icon = Prefs::get(cx).settings.menu_bar.show_icon;
        let icon = self.check(choices, "/systray/showIcon", theme, cx);
        let close = self.check(choices, "/general/closeToTray", theme, cx);
        let hide = self.check(choices, "/general/hideFromDock", theme, cx);
        vec![group(
            t("System Tray"),
            vec![
                self.row(
                    theme,
                    t("Show tray icon"),
                    t("Requires a StatusNotifier host."),
                    icon,
                    cx,
                ),
                self.row(
                    theme,
                    t("Close to tray"),
                    "",
                    disabled(close, !show_icon),
                    cx,
                ),
                self.row(
                    theme,
                    t("Hide from taskbar"),
                    t("Requires X11."),
                    disabled(hide, !show_icon || !crate::quake::x11(cx)),
                    cx,
                ),
            ],
            theme,
        )]
    }

    fn menu_bar_page(
        &mut self,
        choices: &[Choice],
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let no_item = !Prefs::get(cx).settings.menu_bar.has_item();
        let rows = [
            ("Enable menu bar", "/systray/enabled", "", true),
            (
                "Menu bar latency",
                LATENCY_HOST,
                "Check a host independently of Network Tools.",
                false,
            ),
            ("Latency display", "", "", false),
            (
                "Network speed",
                "/systray/networkSpeed",
                "Show the combined download and upload rate in the macOS menu bar.",
                true,
            ),
            (
                "Network speed update interval",
                "/systray/networkSpeedUpdateSeconds",
                "",
                false,
            ),
            (
                "Menu bar font size",
                "/systray/fontSize",
                "Change the size of the text shown in the macOS menu bar.",
                false,
            ),
        ]
        .into_iter()
        .map(|(label, path, description, toggle)| {
            if path.is_empty() {
                let dots = [
                    (0x34c759, t("Ping below 100 ms")),
                    (0xff9500, t("Ping at least 100 ms and below 1000 ms")),
                    (0xff3b30, t("Ping at least 1000 ms")),
                    (0x8e8e93, t("Ping reply unavailable")),
                ];
                let legend = div().flex().items_center().gap(px(4.)).children(
                    dots.into_iter().enumerate().map(|(index, (color, hint))| {
                        div()
                            .id(("latency-dot", index))
                            .aria_label(hint)
                            .size(px(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(div().size(px(11.)).rounded_full().bg(rgb(color)))
                            .tooltip(move |window, cx| crate::ui::tooltip(hint).build(window, cx))
                    }),
                );
                return self.row(theme, t(label), "", legend.into_any_element(), cx);
            }
            let control = if toggle {
                self.check(choices, path, theme, cx)
            } else {
                self.select(choices, path, 166., theme, cx)
            };
            self.row(theme, t(label), t(description), control, cx)
        })
        .collect::<Vec<_>>();
        let sections = POPUP_SECTIONS
            .into_iter()
            .map(|(path, label)| {
                let toggle = self.check(choices, path, theme, cx);
                self.row(theme, t(label), "", toggle, cx)
            })
            .collect();
        // Without an item in the menu bar there is nothing to come back from.
        let close = self.check(choices, "/general/closeToTray", theme, cx);
        let close = disabled(close, no_item);
        let dock = self.check(choices, "/general/hideFromDock", theme, cx);
        let dock = disabled(dock, no_item);
        let window_rows = vec![
            self.row(
                theme,
                t("Close to menu bar"),
                t("Keep running when the window closes."),
                close,
                cx,
            ),
            self.row(
                theme,
                t("Hide from Dock"),
                t("Open RaKit from the menu bar."),
                dock,
                cx,
            ),
        ];
        #[cfg_attr(target_os = "linux", allow(unused_mut))]
        let mut menu = group(t("Menu Bar"), rows, theme);
        #[cfg(target_os = "macos")]
        if cx.has_global::<crate::menu_bar::MenuBarState>()
            && cx.global::<crate::menu_bar::MenuBarState>().failed
        {
            let retry = button("retry-menu-bar", t("Retry"), theme)
                .on_click(|_, _, cx| crate::menu_bar::refresh(cx))
                .into_any_element();
            menu = menu.child(self.row(
                theme,
                t("Settings are saved. Dock or menu bar changes could not be applied."),
                "",
                retry,
                cx,
            ));
        }
        vec![
            group(t("Window"), window_rows, theme),
            menu,
            group(t("Popup sections"), sections, theme),
        ]
    }

    fn appearance_page(
        &mut self,
        choices: &[Choice],
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let name = self.theme_name(theme.dark, cx);
        let mode = self.select(choices, "/general/theme", 166., theme, cx);
        let picker = crate::ui::value_button("color-theme", name, false, theme)
            .w(px(166.))
            .on_click(cx.listener(|this, _, window, cx| this.open_themes(window, cx)))
            .into_any_element();
        let mut rows = vec![
            self.row(theme, t("Appearance mode"), "", mode, cx),
            self.row(theme, t("Color theme"), "", picker, cx),
        ];
        if visible("Accent color", cx) {
            let swatches = self.swatches(theme, cx);
            rows.push(self.row(theme, t("Accent color"), "", swatches, cx));
        }
        let opacity = self.range(&self.opacity, "%", theme, cx);
        rows.push(self.row(theme, t("Window opacity"), "", opacity, cx));
        {
            let blur = self.range(&self.blur, " px", theme, cx);
            let opaque = Prefs::get(cx).settings.window_opacity >= 100;
            let note = if opaque {
                "Lower the window opacity to use blur."
            } else if cfg!(target_os = "linux") {
                "The compositor controls blur strength. Zero disables blur."
            } else {
                ""
            };
            let blur = disabled(blur, opaque);
            rows.push(self.row(theme, t("Window blur radius"), t(note), blur, cx));
        }
        let scale = self.number(UI_FONT_SCALE, t("UI font size"), theme, window, cx);
        rows.push(self.row(theme, t("UI font size"), "", scale, cx));
        let label = t("Code editor font size");
        let size = self.number(CODE_EDITOR_FONT_SIZE, label, theme, window, cx);
        let editor = vec![self.row(theme, label, "", size, cx)];
        let language = self.select(choices, "/general/language", 166., theme, cx);
        rows.push(self.row(theme, t("Language"), "", language, cx));
        let notes_match = self.check(choices, "/terminal/notesMatchTerminal", theme, cx);
        let notes_size = self.number(
            "/terminal/notesFontSize",
            t("Notes font size"),
            theme,
            window,
            cx,
        );
        let notes_size = disabled(notes_size, Prefs::get(cx).settings.notes_match_terminal);
        let notes = vec![
            self.row(theme, t("Match terminal font size"), "", notes_match, cx),
            self.row(theme, t("Notes font size"), "", notes_size, cx),
        ];
        vec![
            group(t("Appearance"), rows, theme),
            group(t("Code Editor"), editor, theme),
            group(t("Notes"), notes, theme),
        ]
    }

    fn terminal_appearance_page(
        &mut self,
        choices: &[Choice],
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let layout = self.select(choices, "/terminal/tabLayout", 166., theme, cx);
        let background = button(
            "background",
            background_name(&Prefs::get(cx).settings),
            theme,
        )
        .w(px(166.))
        .on_click(cx.listener(|this, _, window, cx| this.open_background(window, cx)))
        .into_any_element();
        let sticky = self.check(choices, "/terminal/stickyHeaders", theme, cx);
        let scrollback = self.number("/terminal/scrollback", t("Scrollback"), theme, window, cx);
        let shortcuts = self.check(choices, SHOW_TERMINAL_SHORTCUTS, theme, cx);
        let layout_rows = vec![
            self.row(theme, t("Terminal tab layout"), "", layout, cx),
            self.row(theme, t("Terminal Background"), "", background, cx),
        ];
        let output = vec![
            self.row(theme, t("Show sticky command headers"), "", sticky, cx),
            self.row(
                theme,
                t("Show the start screen in empty terminals"),
                "",
                shortcuts,
                cx,
            ),
            self.row(
                theme,
                t("Scrollback"),
                t("Lines of live output. Reducing this discards older lines."),
                scrollback,
                cx,
            ),
        ];
        let font = self.select(choices, "/terminal/fontFamily", 166., theme, cx);
        let weight = self.select(choices, "/terminal/fontWeight", 166., theme, cx);
        let size = self.number("/terminal/fontSize", t("Font size"), theme, window, cx);
        let height = self.number("/terminal/lineHeight", t("Line height"), theme, window, cx);
        let strokes = self.select(choices, "/terminal/thinStrokes", 166., theme, cx);
        let ligatures = self.check(choices, "/terminal/fontLigatures", theme, cx);
        let typography = vec![
            self.row(
                theme,
                t("Terminal font"),
                t(if cfg!(target_os = "linux") {
                    "Unavailable fonts use an installed monospace fallback."
                } else {
                    "Fira Code and JetBrains Mono must be installed on this Mac."
                }),
                font,
                cx,
            ),
            self.row(theme, t("Font weight"), "", weight, cx),
            self.row(theme, t("Font size"), "", size, cx),
            self.row(theme, t("Line height"), "", height, cx),
            self.row(
                theme,
                t("Thin strokes"),
                t("Uses a lighter font weight when available."),
                strokes,
                cx,
            ),
            self.row(
                theme,
                t("Show ligatures in terminal"),
                t("Requires a font with ligatures."),
                ligatures,
                cx,
            ),
        ];
        let style = self.radios(choices, "/terminal/cursorStyle", theme, cx);
        let blink = self.check(choices, "/terminal/cursorBlink", theme, cx);
        let cursor = vec![
            self.row(theme, t("Cursor type"), "", style, cx),
            self.row(theme, t("Blinking cursor"), "", blink, cx),
        ];
        vec![
            group(t("Typography"), typography, theme),
            group(t("Cursor"), cursor, theme),
            group(t("Window"), layout_rows, theme),
            group(t("Output"), output, theme),
        ]
    }

    fn terminal_input_page(
        &mut self,
        choices: &[Choice],
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let raw = Prefs::get(cx).settings.terminal_input == TerminalInput::Raw;
        let kind = self.select(choices, "/terminal/inputType", 166., theme, cx);
        let mut input = vec![self.row(
            theme,
            t("Input type"),
            t("Applies to new terminal tabs and SSH connections."),
            kind,
            cx,
        )];
        input.extend(self.input_example(theme, cx));
        let lazy_nvm = self.check(choices, "/terminal/lazyNvm", theme, cx);
        input.push(self.row(
            theme,
            t("Lazy load NVM"),
            t("Keep Node.js available and load NVM on first use in supported local Zsh sessions."),
            lazy_nvm,
            cx,
        ));
        let pair = self.check(choices, "/terminal/pairBrackets", theme, cx);
        let pair = disabled(pair, raw);
        let meta = self.select(choices, "/terminal/optionAsMeta", 166., theme, cx);
        let editing = vec![
            self.row(theme, t("Pair quotes and brackets"), "", pair, cx),
            self.row(
                theme,
                t(if cfg!(target_os = "linux") {
                    "Alt as Meta"
                } else {
                    "Option as Meta"
                }),
                t(if cfg!(target_os = "linux") {
                    "Choose which Alt keys send Meta shortcuts."
                } else {
                    "Option keys send Meta shortcuts."
                }),
                meta,
                cx,
            ),
        ];
        let suggestions = self.check(choices, "/terminal/autosuggestions", theme, cx);
        let tab = self.select(choices, "/terminal/tabBehavior", 166., theme, cx);
        let typing = self.check(choices, "/terminal/completionsWhileTyping", theme, cx);
        let completions = self.shortcuts.label("terminal:completions");
        let note = if completions.is_empty() {
            String::new()
        } else {
            tf("Open completions with {0}.", &[&completions])
        };
        let (suggestions, tab, typing) = (
            disabled(suggestions, raw),
            disabled(tab, raw),
            disabled(typing, raw),
        );
        let suggestions = vec![
            self.row(theme, t("Autosuggestions"), "", suggestions, cx),
            self.row(theme, "Tab key behavior", note, tab, cx),
            self.row(theme, t("Completions while typing"), "", typing, cx),
        ];
        let smart = self.check(choices, "/terminal/smartSelect", theme, cx);
        let words = field(&self.words, t("Word characters"), theme, window, cx)
            .flex_none()
            .w(px(166.))
            .on_mouse_down_out(self.blur_on_press(&self.words))
            .into_any_element();
        let selection = vec![
            self.row(
                theme,
                t("Smart Select"),
                t("Double-click selects whole URLs and paths."),
                smart,
                cx,
            ),
            self.row(
                theme,
                t("Word characters"),
                t("For double-click in live output, and everywhere when Smart Select is off."),
                words,
                cx,
            ),
        ];
        vec![
            group(t("Input"), input, theme),
            group(t("Editing"), editing, theme),
            group(t("Suggestions"), suggestions, theme),
            group(t("Selection"), selection, theme),
        ]
    }

    fn quake_page(
        &mut self,
        choices: &[Choice],
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let quake_enabled = Prefs::get(cx).settings.quake_enabled;
        let enabled = self.check(choices, "/terminal/quake/enabled", theme, cx);
        let hotkey = div()
            .flex()
            .flex_none()
            .gap(px(6.))
            .child(self.select(
                choices,
                "quake-modifiers",
                if cfg!(target_os = "linux") { 124. } else { 72. },
                theme,
                cx,
            ))
            .child(self.select(choices, "quake-key", 66., theme, cx))
            .into_any_element();
        let animation = self.select(choices, "/terminal/quake/animation", 166., theme, cx);
        let width = self.number(
            "/terminal/quake/widthPercent",
            t("Quake width"),
            theme,
            window,
            cx,
        );
        let height = self.number(
            "/terminal/quake/heightPercent",
            t("Quake height"),
            theme,
            window,
            cx,
        );
        let off = if cfg!(target_os = "linux") {
            !quake_enabled.unwrap_or_else(|| {
                crate::quake::x11(cx) && {
                    DataDir::from_env().is_ok_and(|data| !data.is_isolated())
                }
            })
        } else {
            quake_enabled != Some(true)
        };
        let (hotkey, animation, width, height) = (
            disabled(hotkey, off),
            disabled(animation, off),
            disabled(width, off),
            disabled(height, off),
        );
        let rows = vec![
            self.row(theme, t("Quake mode"), "", enabled, cx),
            self.row(
                theme,
                t("Global hotkey"),
                if cfg!(target_os = "linux") {
                    t("Wayland requires permission from the desktop portal.")
                } else {
                    ""
                },
                hotkey,
                cx,
            ),
            self.row(theme, t("Quake animation"), "", animation, cx),
            self.row(theme, t("Quake width"), "", width, cx),
            self.row(theme, t("Quake height"), "", height, cx),
        ];
        vec![group("Quake", rows, theme)]
    }

    fn agents_page(
        &mut self,
        choices: &[Choice],
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let development = self.data.as_ref().is_none_or(DataDir::is_isolated);
        let notify_codex = Prefs::get(cx).settings.notify_codex;
        let setup = match self.codex {
            None => t("Checking…"),
            Some(true) => t("Configured"),
            Some(false) => t("Set up locally"),
        };
        let codex = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .when(notify_codex && !development, |controls| {
                controls.child(
                    button("codex-setup", setup, theme)
                        .enabled(self.codex == Some(false))
                        .on_click(cx.listener(|this, _, _, cx| this.setup_codex(cx))),
                )
            })
            .when(notify_codex, |controls| {
                controls.child(button("codex-copy-ssh", t("Copy for SSH"), theme).on_click(
                    |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            rakit_terminal::codex::SETUP.to_owned(),
                        ));
                    },
                ))
            })
            .child(self.check(choices, "/terminal/notifications/codex", theme, cx))
            .into_any_element();
        let note = if notify_codex && self.codex == Some(true) {
            t("Restart Codex. Trust the approval hook in /hooks.")
        } else {
            ""
        };
        let tracking = self.check(choices, "/terminal/externalAgents", theme, cx);
        let notifications = self.check(choices, "/terminal/notifyExternalAgents", theme, cx);
        let bar = self.check(choices, "/terminal/agentBar", theme, cx);
        let commands = field(&self.agents, t("Extra agent commands"), theme, window, cx)
            .flex_none()
            .w(px(166.))
            .on_mouse_down_out(self.blur_on_press(&self.agents))
            .into_any_element();
        let agents = vec![
            self.row(theme, t("Show the agent bar"), "", bar, cx),
            self.row(
                theme,
                t("Extra agent commands"),
                t("Command names to treat as CLI agents, separated by spaces."),
                commands,
                cx,
            ),
            self.row(
                theme,
                t("Track agents outside RaKit"),
                if development {
                    t("Run scripts/dev-agent claude or scripts/dev-agent codex from another terminal. Hooks use a temporary configuration.")
                } else {
                    t("Install the latest hooks below and restart your local agents to see them in Agent Inbox.")
                },
                tracking,
                cx,
            ),
            self.row(
                theme,
                t("External agent notifications"),
                t("Notify when an outside agent needs input, finishes or fails."),
                notifications,
                cx,
            ),
        ];
        let mut rows = vec![
                    self.row(
                        theme,
                        t("Agent notifications"),
                        if note.is_empty() {
                            t("Applies to agents in RaKit panes.")
                        } else {
                            note
                        },
                        codex,
                        cx,
                    ),
                    self.row(
                        theme,
                        t("Status over SSH"),
                        t("Copy for SSH copies the configuration for the same path on the server. Merge it into an existing file. Works in RaKit's SSH shell with Bash 4.4 or zsh."),
                        div().into_any_element(),
                        cx,
                    ),
                ];
        for (index, (label, note)) in hooks::HOOK_ROWS.into_iter().enumerate() {
            let controls = self.hook_controls(index, theme, cx);
            rows.push(self.row(theme, label, t(note), controls, cx));
        }
        vec![
            group(t("CLI agents"), agents, theme),
            group(t("Notifications"), rows, theme),
        ]
    }

    fn notifications_page(
        &mut self,
        choices: &[Choice],
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let notify_long_commands = Prefs::get(cx).settings.notify_long_commands;
        let long = self.check(choices, "/terminal/notifications/longCommands", theme, cx);
        let seconds = self.number(
            "/terminal/notifications/longCommandSeconds",
            t("Minimum command duration"),
            theme,
            window,
            cx,
        );
        let seconds = disabled(seconds, !notify_long_commands);
        let rows = vec![
            self.row(theme, t("Long command notifications"), "", long, cx),
            self.row(theme, t("Minimum command duration"), "", seconds, cx),
        ];
        vec![group(t("Notifications"), rows, theme)]
    }
}
fn background_name(settings: &Settings) -> String {
    let key = crate::background::resolve(&settings.background);
    crate::background::choices()
        .into_iter()
        .find(|(choice, _)| *choice == key)
        .map_or_else(|| t("Off").into(), |(_, name)| t(name).into())
}
