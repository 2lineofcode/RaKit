//! The Keyboard Shortcuts page: search, record, and save `keybindings.json`.

use super::{READ_ONLY, SettingsPanel, button, field, heading, modal, overlay};
use crate::prefs::ui_text;
use crate::ui::{Enabled, primary_button};
use crate::{
    icons::{icon, icon_button},
    prefs::Prefs,
};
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

pub(super) struct Shortcuts {
    query: Entity<InputState>,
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
        let events = cx.subscribe(&query, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            query,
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
    let used: std::collections::BTreeSet<&String> = next.values().flatten().collect();
    let off: Vec<_> = previous
        .values()
        .flatten()
        .filter(|chord| !used.contains(chord))
        .filter_map(|chord| KeyBinding::load(chord, Box::new(NoAction), None, false, None, cx).ok())
        .collect();
    cx.bind_keys(off);
    // Scoped actions outrank the global NoAction, so remove their old mappings in place.
    let context = KeyBindingContextPredicate::parse(crate::pane::COMPOSER_INPUT_KEYS)
        .ok()
        .map(std::rc::Rc::new);
    let mut removed = Vec::new();
    for (name, chords) in &previous {
        if let Some(action) = crate::workspace::composer_shortcut(name) {
            for chord in chords.iter().filter(|chord| !next[name].contains(chord)) {
                removed.extend(KeyBinding::load(
                    chord,
                    Box::new(Unbind(action.name().into())),
                    context.clone(),
                    false,
                    None,
                    cx,
                ));
            }
        }
    }
    cx.bind_keys(removed);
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
            _ => Err(t("Reload keybindings before editing.").to_owned()),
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
            std::process::Command::new("/usr/bin/open")
                .arg("-t")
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

    pub(super) fn shortcuts_page(
        &mut self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = self.shortcuts.query.read(cx).value().trim().to_lowercase();
        let visible: Vec<(String, String, String)> = keybindings::actions()
            .into_iter()
            .filter_map(|(id, label, defaults)| {
                let chords = keybindings::chords(&self.shortcuts.overrides, &id, &defaults);
                let label = keybindings::action_label(&id, &label);
                let mut shown: Vec<_> = chords
                    .iter()
                    .map(|chord| keybindings::format_chord(chord))
                    .collect();
                shown.dedup();
                let shown = shown.join(", ");
                format!("{label} {id} {shown} {}", chords.join(" "))
                    .to_lowercase()
                    .contains(&query)
                    .then_some((id, label, shown))
            })
            .collect();
        let toolbar = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div().flex_1().flex().items_center().child(
                    field(
                        &self.shortcuts.query,
                        t("Search shortcuts"),
                        theme,
                        window,
                        cx,
                    )
                    .flex_1(),
                ),
            )
            .child(
                icon_button("keybindings-open", "file-code", t("Open file"), theme)
                    .on_click(cx.listener(|this, _, _, cx| this.open_keybindings(cx))),
            )
            .child(
                icon_button("keybindings-reload", "refresh", t("Reload"), theme).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.shortcuts._load = Shortcuts::load(cx);
                    }),
                ),
            );
        let groups = [
            (t("Workspace"), "workspace:", "window"),
            (t("Terminal"), "terminal:", "terminal"),
            (t("Notes"), "notes:", "file-text"),
            (t("Database"), "database:", "database"),
        ]
        .into_iter()
        .filter_map(|(title, prefix, glyph)| {
            let rows: Vec<_> = visible
                .iter()
                .filter(|(id, ..)| id.starts_with(prefix))
                .map(|(id, label, chord)| {
                    let action = id.clone();
                    let name = label.clone();
                    div()
                        .id(SharedString::from(id.clone()))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .min_h(px(29.))
                        .px(px(12.))
                        .py(px(3.))
                        .border_t_1()
                        .border_color(rgb(theme.line))
                        .cursor_pointer()
                        .hover(move |row| row.bg(rgb(theme.raised)))
                        .child(div().min_w_0().child(label.clone()))
                        .child(
                            div()
                                .flex_none()
                                .text_size(ui_text(11.))
                                .text_color(rgb(theme.muted))
                                .child(if chord.is_empty() {
                                    t("Unassigned").to_owned()
                                } else {
                                    chord.clone()
                                }),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.edit_shortcut(action.clone(), name.clone(), window, cx)
                        }))
                })
                .collect();
            (!rows.is_empty()).then(|| {
                div()
                    .flex_none()
                    .overflow_hidden()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(theme.control_border))
                    .bg(rgb(theme.control))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .px(px(12.))
                            .py(px(8.))
                            .bg(rgba((theme.accent << 8) | 0x14))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.heading))
                            .child(icon(glyph, 15., theme.accent))
                            .child(title),
                    )
                    .children(rows)
            })
        })
        .collect::<Vec<_>>();
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(toolbar)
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
        let _ = Prefs::get(cx);
        let ready = editing.candidate.is_some() && editing.error.is_none();
        let recorder = div()
            .mt(px(14.))
            .h(px(32.))
            .flex()
            .items_center()
            .px(px(9.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(if editing.error.is_some() {
                theme.error
            } else {
                theme.accent
            }))
            .bg(rgb(theme.control))
            .map(|recorder| match &editing.candidate {
                Some(chord) => recorder.child(keybindings::format_chord(chord)),
                None => recorder
                    .text_color(rgb(theme.muted))
                    .child(t("Press a shortcut")),
            });
        let dialog = modal(theme)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(heading(editing.label.clone(), theme))
                    .child(
                        icon_button("keybinding-close", "x", t("Close"), theme)
                            .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx))),
                    ),
            )
            .child(recorder)
            .children(
                editing
                    .error
                    .clone()
                    .map(|error| div().mt(px(6.)).text_color(rgb(theme.error)).child(error)),
            )
            .child(
                div()
                    .mt(px(18.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        icon_button("keybinding-clear", "minus", t("Clear shortcut"), theme)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.save_shortcut(Some(None), cx)),
                            ),
                    )
                    .child(
                        icon_button("keybinding-default", "discard", t("Use default"), theme)
                            .on_click(cx.listener(|this, _, _, cx| this.save_shortcut(None, cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        button("keybinding-cancel", t("Cancel"), theme)
                            .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx))),
                    )
                    .child(
                        primary_button("keybinding-apply", t("Apply"), theme)
                            .enabled(ready)
                            .on_click(cx.listener(|this, _, _, cx| this.apply_candidate(cx))),
                    ),
            );
        Some(overlay("keybinding-backdrop", dialog, cx))
    }
}
