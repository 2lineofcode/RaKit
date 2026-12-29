//! The Keyboard Shortcuts page: search, record, and save `keybindings.json`.

use super::{READ_ONLY, SettingsPanel, modal, overlay};
use crate::prefs::ui_text;
use crate::ui::{self, Kind, icon_button};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState};
use rakit_core::i18n::t;
use rakit_core::{
    DataDir,
    keybindings::{self, Overrides},
    theme::Theme,
};

struct Editing {
    action: String,
    label: String,
    candidate: Option<String>,
    error: Option<String>,
    /// Takes keys before any binding does.
    _keys: Subscription,
}

struct KeySearch {
    chord: Option<String>,
    /// Takes keys before any binding does.
    _keys: Subscription,
}

pub(super) struct Shortcuts {
    query: Entity<InputState>,
    /// Filtering by a pressed shortcut instead of by text.
    keys: Option<KeySearch>,
    /// The file as last read; `None` until it is read.
    text: Option<Option<String>>,
    overrides: Overrides,
    problem: Option<String>,
    editing: Option<Editing>,
    saving: bool,
    _query: Subscription,
    _load: Task<()>,
}

impl Shortcuts {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SettingsPanel>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(t("Search shortcuts")));
        let events = cx.subscribe(&query, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.scroll.set_offset(Point::default());
                cx.notify();
            }
        });
        Self {
            query,
            keys: None,
            text: None,
            overrides: Overrides::new(),
            problem: None,
            editing: None,
            saving: false,
            _query: events,
            _load: Self::load(cx),
        }
    }

    fn load(cx: &mut Context<SettingsPanel>) -> Task<()> {
        let read = cx.background_spawn(async move {
            DataDir::from_env()
                .ok()
                .and_then(|data| keybindings::read(&data))
        });
        cx.spawn(async move |this, cx| {
            let text = read.await;
            let _ = this.update(cx, |this, cx| {
                let shortcuts = &mut this.shortcuts;
                match keybindings::parse_overrides(text.as_deref()) {
                    Ok(overrides) => {
                        shortcuts.apply(overrides, cx);
                        shortcuts.text = Some(text);
                        shortcuts.problem = None;
                    }
                    // The last valid mapping stays in use.
                    Err(problem) => {
                        shortcuts.text = None;
                        shortcuts.problem = Some(problem);
                    }
                }
                cx.notify();
            });
        })
    }

    /// Take `overrides` into use at once.
    fn apply(&mut self, overrides: Overrides, cx: &mut Context<SettingsPanel>) {
        let first = self.text.is_none() && self.problem.is_none();
        let previous = std::mem::replace(&mut self.overrides, overrides);
        // The mapping read at startup is already bound.
        if !first && previous != self.overrides {
            rebind(&previous, &self.overrides, cx);
        }
    }

    pub(super) fn search(&self) -> Entity<InputState> {
        self.query.clone()
    }

    pub(super) fn label(&self, action: &str) -> String {
        keybindings::shortcut_label(&self.overrides, action)
    }

    pub(super) fn editing(&self) -> bool {
        self.editing.is_some()
    }

    pub(super) fn stop_editing(&mut self) {
        self.editing = None;
    }

    /// Read the file again, to pick up edits made outside RaKit.
    pub(super) fn reload(&mut self, cx: &mut Context<SettingsPanel>) {
        self._load = Self::load(cx);
    }

    pub(super) fn stop_key_search(&mut self) {
        self.keys = None;
    }

    fn proposal(&self, action: &str, binding: Option<Option<String>>) -> Overrides {
        let mut next = self.overrides.clone();
        match binding {
            None => next.remove(action),
            Some(chord) => next.insert(action.to_owned(), chord.map(|chord| vec![chord])),
        };
        next
    }
}

/// The chords of every action, in the form the workspace binds.
fn bound(overrides: &Overrides) -> std::collections::BTreeMap<String, Vec<String>> {
    let document: serde_json::Map<String, serde_json::Value> = overrides
        .iter()
        .map(|(action, chords)| (action.clone(), serde_json::json!(chords)))
        .collect();
    keybindings::parse(Some(&serde_json::Value::from(document).to_string()))
}

/// Bind the new mapping over the old one; a chord no longer used is switched off.
fn rebind(previous: &Overrides, next: &Overrides, cx: &mut App) {
    let previous = bound(previous);
    let next = bound(next);
    let removed = previous
        .iter()
        .map(|(action, chords)| {
            let gone = chords.iter().filter(|chord| !next[action].contains(chord));
            (action.clone(), gone.cloned().collect())
        })
        .collect();
    cx.bind_keys(crate::workspace::unbindings(&removed, cx));
    // Only actions that changed are bound again.
    let changed = next
        .into_iter()
        .filter(|(action, chords)| previous.get(action) != Some(chords))
        .collect();
    let bindings = crate::workspace::bindings(&changed, cx);
    cx.bind_keys(bindings);
}

/// A keystroke as RaKit writes it, or `None` for a key it cannot bind.
fn chord(keystroke: &Keystroke) -> Option<String> {
    let key = match keystroke.key.as_str() {
        "+" => "plus",
        key => key,
    };
    let modifiers = &keystroke.modifiers;
    let mut parts: Vec<&str> = [
        ("cmd", modifiers.platform),
        ("ctrl", modifiers.control),
        ("alt", modifiers.alt),
        ("shift", modifiers.shift),
    ]
    .into_iter()
    .filter_map(|(name, held)| held.then_some(name))
    .collect();
    if matches!(
        key,
        "" | "escape" | "shift" | "control" | "alt" | "platform" | "function"
    ) {
        return None;
    }
    parts.push(key);
    Some(parts.join("+"))
}

impl SettingsPanel {
    fn edit_shortcut(
        &mut self,
        action: String,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = cx.entity().downgrade();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            cx.stop_propagation();
            let keystroke = event.keystroke.clone();
            let _ = panel.update(cx, |this, cx| this.record(&keystroke, window, cx));
        });
        self.shortcuts.editing = Some(Editing {
            action,
            label,
            candidate: None,
            error: None,
            _keys: keys,
        });
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn toggle_key_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll.set_offset(Point::default());
        cx.notify();
        if self.shortcuts.keys.take().is_some() {
            self.shortcuts.query.focus_handle(cx).focus(window, cx);
            return;
        }
        let panel = cx.entity().downgrade();
        let home = window.window_handle();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            // Interceptors see every window.
            if window.window_handle() != home {
                return;
            }
            let keystroke = event.keystroke.clone();
            let _ = panel.update(cx, |this, cx| {
                // The recorder dialog takes its own keys.
                if this.shortcuts.editing.is_some() {
                    return;
                }
                cx.stop_propagation();
                if keystroke.key == "escape" {
                    this.toggle_key_search(window, cx);
                } else if let Some(pressed) = chord(&keystroke)
                    && let Some(search) = &mut this.shortcuts.keys
                {
                    search.chord = Some(pressed);
                    this.scroll.set_offset(Point::default());
                    cx.notify();
                }
            });
        });
        self.shortcuts.keys = Some(KeySearch {
            chord: None,
            _keys: keys,
        });
        self.focus.focus(window, cx);
    }

    fn record(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let plain = !keystroke.modifiers.platform
            && !keystroke.modifiers.control
            && !keystroke.modifiers.alt;
        if keystroke.key == "escape" {
            self.dismiss(window, cx);
            return;
        }
        if keystroke.key == "enter" && plain && !keystroke.modifiers.shift {
            self.apply_candidate(cx);
            return;
        }
        let Some(chord) = chord(keystroke) else {
            return;
        };
        let Some(action) = self
            .shortcuts
            .editing
            .as_ref()
            .map(|edit| edit.action.clone())
        else {
            return;
        };
        let proposal = self.shortcuts.proposal(&action, Some(Some(chord.clone())));
        let error = keybindings::validate(&proposal).err();
        if let Some(editing) = &mut self.shortcuts.editing {
            editing.candidate = Some(chord);
            editing.error = error;
        }
        cx.notify();
    }

    fn apply_candidate(&mut self, cx: &mut Context<Self>) {
        let candidate = self
            .shortcuts
            .editing
            .as_ref()
            .filter(|editing| editing.error.is_none())
            .and_then(|editing| editing.candidate.clone());
        if let Some(chord) = candidate {
            self.save_shortcut(Some(Some(chord)), cx);
        }
    }

    /// `None` returns to the default, `Some(None)` leaves the action unassigned.
    fn save_shortcut(&mut self, binding: Option<Option<String>>, cx: &mut Context<Self>) {
        let Some(action) = self
            .shortcuts
            .editing
            .as_ref()
            .map(|edit| edit.action.clone())
        else {
            return;
        };
        let next = self.shortcuts.proposal(&action, binding);
        if self.shortcuts.saving {
            return;
        }
        let prepared = match (&self.data, &self.shortcuts.text) {
            (Some(data), Some(expected)) if data.is_writable() => {
                Ok((data.clone(), expected.clone(), next.clone()))
            }
            (Some(data), _) if !data.is_writable() => Err(READ_ONLY.to_owned()),
            _ => Err(t("Reopen Keyboard Shortcuts before editing.").to_owned()),
        };
        let written = prepared.and_then(|(data, expected, next)| {
            crate::settings_writer::submit(None, move || {
                keybindings::save(&data, expected.as_deref(), &next)
            })
            .ok_or_else(|| "Settings are already being saved.".to_owned())
        });
        let written = match written {
            Ok(written) => written,
            Err(error) => return self.saved_shortcut(Err(error), next, cx),
        };
        self.shortcuts.saving = true;
        cx.spawn(async move |this, cx| {
            let Ok(saved) = written.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.shortcuts.saving = false;
                this.saved_shortcut(saved, next, cx);
            });
        })
        .detach();
    }

    fn saved_shortcut(
        &mut self,
        saved: Result<String, String>,
        next: Overrides,
        cx: &mut Context<Self>,
    ) {
        match saved {
            Ok(text) => {
                self.shortcuts.apply(next, cx);
                self.shortcuts.text = Some(Some(text));
                self.shortcuts.problem = None;
                self.shortcuts.editing = None;
            }
            Err(error) => {
                if let Some(editing) = &mut self.shortcuts.editing {
                    editing.error = Some(error);
                }
            }
        }
        cx.notify();
    }

    /// Open `keybindings.json` in the user's editor, creating it first if needed.
    fn open_keybindings(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let opened = cx.background_spawn(async move {
            let path = data.root().join("keybindings.json");
            if !path.exists() {
                if !data.is_writable() {
                    return Err(READ_ONLY.to_owned());
                }
                keybindings::save(&data, None, &Overrides::new())?;
            }
            let mut command = std::process::Command::new(if cfg!(target_os = "linux") {
                "/usr/bin/xdg-open"
            } else {
                "/usr/bin/open"
            });
            #[cfg(target_os = "macos")]
            command.arg("-t");
            command
                .arg(path)
                .status()
                .ok()
                .filter(std::process::ExitStatus::success)
                .map(|_| ())
                .ok_or_else(|| "Unable to open the keybindings file.".to_owned())
        });
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            let _ = this.update(cx, |this, cx| {
                match opened {
                    Ok(()) => this.shortcuts._load = Shortcuts::load(cx),
                    Err(error) => this.shortcuts.problem = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn shortcuts_toolbar(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(20.))
            .pt(px(8.))
            .child({
                let toggle = ui::icon_toggle(
                    "keybindings-by-key",
                    "keyboard",
                    t("Search by keys"),
                    self.shortcuts.keys.is_some(),
                    theme,
                )
                .size(px(ui::COMPACT_HEIGHT))
                .tab_index(0)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_key_search(window, cx)))
                .into_any_element();
                match &self.shortcuts.keys {
                    None => ui::text_field(
                        &self.shortcuts.query,
                        t("Search shortcuts"),
                        Some("search"),
                        vec![toggle],
                        window,
                        cx,
                        theme,
                    )
                    .flex_1()
                    .min_w_0(),
                    Some(search) => div()
                        .flex_1()
                        .min_w_0()
                        .h(px(ui::CONTROL_HEIGHT))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pl(px(8.))
                        .pr(px(3.))
                        .rounded(px(ui::CONTROL_RADIUS))
                        .border_1()
                        .border_color(rgb(theme.accent))
                        .bg(rgb(theme.terminal.background))
                        .text_size(ui_text(12.))
                        .child(crate::icons::icon("search", 14., theme.muted))
                        .children(
                            search
                                .chord
                                .as_ref()
                                .map(|chord| ui::keycap(keybindings::format_chord(chord), theme)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(theme.muted))
                                .child(if search.chord.is_some() {
                                    t("Press Esc to exit.")
                                } else {
                                    t("Press a shortcut to search. Press Esc to exit.")
                                }),
                        )
                        .child(toggle),
                }
            })
            .child(
                icon_button("keybindings-open", "file-code", t("Open file"), theme)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| this.open_keybindings(cx))),
            )
    }

    pub(super) fn shortcuts_page(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let query = self.shortcuts.query.read(cx).value().trim().to_lowercase();
        // `Some` while searching by keys; `Some(None)` before the first press.
        let pressed = self
            .shortcuts
            .keys
            .as_ref()
            .map(|search| search.chord.as_deref().map(keybindings::format_chord));
        let visible: Vec<_> = keybindings::actions()
            .into_iter()
            .filter_map(|(id, label, defaults)| {
                let chords = keybindings::chords(&self.shortcuts.overrides, &id, &defaults);
                let label = keybindings::action_label(&id, &label);
                let mut shown: Vec<_> = chords
                    .iter()
                    .map(|chord| keybindings::format_chord(chord))
                    .collect();
                shown.dedup();
                let found = match &pressed {
                    Some(Some(pressed)) => shown.contains(pressed),
                    Some(None) => true,
                    None => format!("{label} {id} {} {}", shown.join(", "), chords.join(" "))
                        .to_lowercase()
                        .contains(&query),
                };
                found.then_some((id, label, shown))
            })
            .collect();
        let groups = [
            (t("Workspace"), "workspace:"),
            (t("Terminal"), "terminal:"),
            (t("Notes"), "notes:"),
            (t("Database"), "database:"),
            (t("System Monitor"), "monitor:"),
            (t("Docker"), "docker:"),
        ]
        .into_iter()
        .filter_map(|(title, prefix)| {
            let rows: Vec<_> = visible
                .iter()
                .filter(|(id, ..)| id.starts_with(prefix))
                .map(|(id, label, chords)| {
                    let action = id.clone();
                    let name = label.clone();
                    div()
                        .p(px(4.))
                        .child(
                            ui::list_row(SharedString::from(id.clone()), false, theme)
                                .role(Role::Button)
                                .tab_index(0)
                                .focus_visible(move |row| row.bg(rgb(theme.raised)))
                                .min_h(px(ui::CONTROL_HEIGHT))
                                .gap(px(12.))
                                .px(px(12.))
                                .py(px(4.))
                                .text_size(ui_text(13.))
                                .child(div().flex_1().min_w_0().child(label.clone()))
                                .child(
                                    div()
                                        .max_w(relative(0.5))
                                        .flex()
                                        .flex_wrap()
                                        .justify_end()
                                        .gap(px(4.))
                                        .children(
                                            chords
                                                .iter()
                                                .map(|chord| ui::keycap(chord.clone(), theme)),
                                        )
                                        .when(chords.is_empty(), |keys| {
                                            keys.text_size(ui_text(12.))
                                                .text_color(rgb(theme.muted))
                                                .child(t("Unassigned"))
                                        }),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.edit_shortcut(action.clone(), name.clone(), window, cx);
                                })),
                        )
                        .into_any_element()
                })
                .collect();
            (!rows.is_empty()).then(|| ui::group(title, rows, theme))
        })
        .collect::<Vec<_>>();
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(24.))
            .children(
                self.shortcuts
                    .problem
                    .clone()
                    .map(|problem| div().text_color(rgb(theme.error)).child(problem)),
            )
            .when(visible.is_empty(), |page| {
                page.child(div().text_color(rgb(theme.muted)).child(t("No results.")))
            })
            .children(groups)
            .into_any_element()
    }

    /// The recorder dialog of the action being edited.
    pub(super) fn shortcut_editor(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let editing = self.shortcuts.editing.as_ref()?;
        let saving = self.shortcuts.saving;
        let ready = editing.candidate.is_some() && editing.error.is_none() && !saving;
        let current = self.shortcuts.label(&editing.action);
        let recorder = div()
            .min_h(px(ui::CONTROL_HEIGHT * 2.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(ui::CONTROL_RADIUS))
            .border_1()
            .border_color(rgb(if editing.error.is_some() {
                theme.error
            } else {
                theme.control
            }))
            .bg(rgb(theme.control))
            .map(|recorder| match &editing.candidate {
                Some(chord) => recorder.child(
                    ui::keycap(keybindings::format_chord(chord), theme)
                        .bg(rgb(theme.surface))
                        .text_color(rgb(theme.heading)),
                ),
                None => recorder
                    .text_color(rgb(theme.secondary))
                    .child(crate::icons::icon("key", 16., theme.muted))
                    .child(t("Press a shortcut")),
            });
        let dialog = modal(theme)
            .w(px(460.))
            .child(
                ui::dialog_header("symbol-event", editing.label.clone(), theme).child(
                    ui::dialog_close("keybinding-close", theme)
                        .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx))),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .text_color(rgb(theme.secondary))
                    .child(t("Current shortcut"))
                    .when(current.is_empty(), |row| {
                        row.child(div().text_color(rgb(theme.muted)).child(t("Unassigned")))
                    })
                    .when(!current.is_empty(), |row| {
                        row.child(ui::keycap(current, theme))
                    }),
            )
            .child(
                ui::dialog_field(t("New shortcut"), recorder, theme).children(
                    editing
                        .error
                        .as_ref()
                        .map(|error| div().text_color(rgb(theme.error)).child(error.clone())),
                ),
            )
            .child(
                ui::dialog_footer(theme)
                    .child(
                        ui::dialog_button(
                            "keybinding-clear",
                            t("Clear shortcut"),
                            Kind::Plain,
                            !saving,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.save_shortcut(Some(None), cx))),
                    )
                    .child(
                        ui::dialog_button(
                            "keybinding-default",
                            t("Use default"),
                            Kind::Plain,
                            !saving,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.save_shortcut(None, cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        ui::dialog_button(
                            "keybinding-cancel",
                            t("Cancel"),
                            Kind::Plain,
                            true,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx))),
                    )
                    .child(
                        ui::dialog_button(
                            "keybinding-apply",
                            t("Apply"),
                            if ready { Kind::Primary } else { Kind::Plain },
                            ready,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.apply_candidate(cx))),
                    ),
            );
        Some(overlay("keybinding-backdrop", dialog, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{Overrides, bound, rebind};
    use gpui::{App, KeyContext, Keystroke, TestAppContext};

    fn matches(cx: &App, context: &str, chord: &'static str) -> Vec<String> {
        cx.key_bindings()
            .borrow()
            .bindings_for_input(
                &[Keystroke::parse(chord).unwrap()],
                &[KeyContext::parse(context).unwrap()],
            )
            .0
            .iter()
            .map(|binding| binding.action().name().to_owned())
            .collect()
    }

    #[gpui::test]
    fn rebinding_shared_keys_only_changes_the_selected_page(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let previous = Overrides::new();
            let next = Overrides::from([("notes:sidebar".into(), Some(vec!["cmd+j".into()]))]);
            cx.bind_keys(crate::workspace::bindings(&bound(&previous), cx));
            let terminal = matches(cx, crate::workspace::TERMINAL_CONTEXT, "cmd-b");
            let notes = matches(cx, crate::notes::CONTEXT, "cmd-b");
            let monitor = matches(cx, crate::system_monitor::CONTEXT, "cmd-b");
            assert_eq!((terminal.len(), notes.len(), monitor.len()), (1, 1, 1));
            assert_ne!(terminal, notes);
            assert_ne!(notes, monitor);
            assert_eq!(matches(cx, crate::database::CONTEXT, "cmd-b").len(), 1);
            for context in [crate::notes::CONTEXT, crate::database::CONTEXT] {
                assert_eq!(matches(cx, context, "alt-2").len(), 1);
            }
            rebind(&previous, &next, cx);
            assert!(matches(cx, crate::notes::CONTEXT, "cmd-b").is_empty());
            assert_eq!(matches(cx, crate::notes::CONTEXT, "cmd-j"), notes);
            assert_eq!(
                matches(cx, crate::workspace::TERMINAL_CONTEXT, "cmd-b"),
                terminal
            );
            assert_eq!(
                matches(cx, crate::system_monitor::CONTEXT, "cmd-b"),
                monitor
            );
            rebind(&next, &previous, cx);
            assert_eq!(matches(cx, crate::notes::CONTEXT, "cmd-b"), notes);
        });
    }
}
