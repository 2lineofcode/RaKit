//! Adding a connection in three steps, ported from RaKit's
//! `ConnectionEditor.tsx` and `ConnectionActions.tsx` (3cab6227).

mod server;

use super::{DatabaseView, dialog::Dialog, explorer::sqlite_logo};
use crate::icons::{icon, icon_button};
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Disableable, Icon, Sizable,
    button::{Button, ButtonVariants},
    input::{Enter, Input, InputEvent, InputState, MoveDown, MoveUp},
};
use rakit_core::{
    database::{self, postgres::Engine, sqlite},
    i18n::t,
    theme::Theme,
};
use std::path::PathBuf;

const STEPS: [&str; 3] = ["Connection type", "Setup & Test", "Review"];
const CATEGORY: &str = "Relational (SQL)";
const KEY_VALUE_CATEGORY: &str = "Key-Value Store (NoSQL)";

fn category(driver: usize) -> &'static str {
    if DRIVERS[driver] == Some(Engine::MongoDB) {
        "Document Store (NoSQL)"
    } else if DRIVERS[driver].is_some_and(Engine::search) {
        "Search Engine"
    } else if DRIVERS[driver].is_some_and(Engine::key_value) {
        KEY_VALUE_CATEGORY
    } else {
        CATEGORY
    }
}
const DRIVER: &str = "SQLite";
const SQLITE_CARD: usize = 1;
const DRIVERS: [Option<Engine>; 15] = [
    Some(Engine::Postgres),
    None,
    Some(Engine::Cockroach),
    Some(Engine::Yugabyte),
    Some(Engine::Timescale),
    Some(Engine::Redshift),
    Some(Engine::Mysql),
    Some(Engine::Mariadb),
    Some(Engine::Tidb),
    Some(Engine::Redis),
    Some(Engine::Valkey),
    Some(Engine::ClickHouse),
    Some(Engine::Elasticsearch),
    Some(Engine::OpenSearch),
    Some(Engine::MongoDB),
];

fn driver_label(index: usize) -> &'static str {
    DRIVERS[index].map_or(DRIVER, Engine::label)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

pub struct Wizard {
    previous: Option<super::Profile>,
    step: usize,
    search: Entity<InputState>,
    picked: bool,
    driver: usize,
    driver_focus: [FocusHandle; DRIVERS.len()],
    server: server::Server,
    file_focus: FocusHandle,
    review_focus: FocusHandle,
    name: Entity<InputState>,
    file_display: Entity<InputState>,
    /// The name taken from the chosen file, replaced by a later choice.
    suggested: String,
    path: Option<PathBuf>,
    tested: bool,
    _events: [Subscription; 2],
}

fn prepare_file(path: PathBuf) -> Result<(PathBuf, String), &'static str> {
    let path = path
        .canonicalize()
        .ok()
        .filter(|path| path.is_file())
        .ok_or("Database file is unavailable. Locate it again.")?;
    if !path.to_str().is_some_and(|path| path.len() <= 4096) {
        return Err("Unsupported database file path.");
    }
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|name| {
            !name.trim().is_empty() && name.len() <= 255 && !name.chars().any(char::is_control)
        })
        .unwrap_or(DRIVER)
        .to_owned();
    Ok((path, name))
}

impl Wizard {
    pub(super) fn editing(&self) -> bool {
        self.previous.is_some()
    }

    fn engine(&self) -> Option<Engine> {
        DRIVERS[self.driver]
    }

    fn server_target(&self, cx: &App) -> Result<database::postgres::Target, &'static str> {
        self.server
            .target(self.engine().ok_or("Choose a server connector.")?, cx)
    }

    fn select_driver(&mut self, driver: usize) {
        if self.driver != driver {
            self.driver = driver;
            self.tested = false;
        }
    }

    fn matches_driver(&self, driver: usize, cx: &App) -> bool {
        if !matches!(DRIVERS[driver], None | Some(Engine::Postgres)) {
            return false;
        }
        let query = self.search.read(cx).value().trim().to_lowercase();
        driver_label(driver).to_lowercase().contains(&query)
            || DRIVERS[driver].is_some_and(|engine| engine.kind().contains(&query))
            || category(driver).to_lowercase().contains(&query)
            || t(category(driver)).to_lowercase().contains(&query)
    }

    fn label(&self, cx: &App) -> String {
        let typed = self.name.read(cx).value().trim().to_owned();
        if typed.is_empty() {
            if self.engine() == Some(database::postgres::Engine::Postgres)
                && let Ok(target) = self.server_target(cx)
            {
                return target.database;
            }
            self.engine().map_or_else(
                || self.suggested.clone(),
                |engine| engine.label().to_owned(),
            )
        } else {
            typed
        }
    }
}

impl DatabaseView {
    pub fn open_wizard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_wizard(None, window, cx);
    }

    pub(super) fn edit_postgres_connection(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self
            .profiles
            .iter()
            .find(|profile| {
                profile.id == id && profile.postgres.is_some() && !profile.has_credential
            })
            .cloned()
        else {
            return;
        };
        self.start_wizard(Some(profile), window, cx);
    }

    fn start_wizard(
        &mut self,
        previous: Option<super::Profile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.writable || self.dialog.is_some() {
            return;
        }
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("Search connection types")));
        let name = cx.new(|cx| InputState::new(window, cx).validate(|value, _| value.len() <= 255));
        let file_display =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("No file selected")));
        let driver_focus = std::array::from_fn(|_| cx.focus_handle());
        let mut server = server::Server::new(window, cx);
        if let Some(profile) = &previous
            && let Some(target) = &profile.postgres
        {
            name.update(cx, |input, cx| {
                input.set_value(profile.label.clone(), window, cx)
            });
            server.populate(target, window, cx);
        }
        let file_focus = cx.focus_handle();
        let review_focus = cx.focus_handle();
        let events = [
            cx.subscribe(&search, |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&name, window, |view, _, event, window, cx| {
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false
                    }
                ) {
                    view.wizard_next(window, cx);
                }
            }),
        ];
        let editing = previous.is_some();
        let engine = previous
            .as_ref()
            .and_then(|profile| profile.postgres.as_ref())
            .map(|target| target.engine);
        let driver = DRIVERS
            .iter()
            .position(|candidate| *candidate == engine)
            .unwrap_or(SQLITE_CARD);
        if editing {
            server.focus(window, cx);
        } else {
            search.focus_handle(cx).focus(window, cx);
        }
        self.show(
            Dialog::Wizard(Wizard {
                previous,
                step: usize::from(editing),
                search,
                picked: editing,
                driver,
                driver_focus,
                server,
                file_focus,
                review_focus,
                name,
                file_display,
                suggested: String::new(),
                path: None,
                tested: false,
                _events: events,
            }),
            cx,
        );
    }

    fn wizard(&mut self) -> Option<&mut Wizard> {
        match &mut self.dialog {
            Some(Dialog::Wizard(wizard)) => Some(wizard),
            _ => None,
        }
    }

    fn focus_wizard_driver(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(wizard) = self.wizard()
            && wizard.search.focus_handle(cx).is_focused(window)
            && !wizard.search.read(cx).is_composing()
            && let Some(first) =
                (0..DRIVERS.len()).find(|&driver| wizard.matches_driver(driver, cx))
        {
            if !wizard.matches_driver(wizard.driver, cx) {
                wizard.select_driver(first);
            }
            wizard.picked = true;
            wizard.driver_focus[wizard.driver].focus(window, cx);
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn wizard_go(&mut self, step: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog_error = None;
        if let Some(wizard) = self.wizard() {
            wizard.step = step;
            match step {
                0 => wizard.search.focus_handle(cx).focus(window, cx),
                1 => {
                    wizard.picked = true;
                    if wizard.engine().is_some() {
                        wizard.server.focus(window, cx);
                    } else {
                        wizard.file_focus.focus(window, cx);
                    }
                }
                _ => wizard.review_focus.focus(window, cx),
            }
        }
        cx.notify();
    }

    /// The primary action of the step, also run by Enter.
    pub(super) fn wizard_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(Dialog::Wizard(wizard)) = &self.dialog else {
            return;
        };
        match wizard.step {
            0 => {
                let driver = std::iter::once(wizard.driver)
                    .chain(0..DRIVERS.len())
                    .find(|&driver| wizard.matches_driver(driver, cx));
                if let Some(driver) = driver
                    && let Some(wizard) = self.wizard()
                {
                    wizard.select_driver(driver);
                    self.wizard_go(1, window, cx);
                }
            }
            1 if wizard.engine().is_some() => match wizard.server_target(cx) {
                Ok(_) => self.wizard_go(2, window, cx),
                Err(error) => {
                    self.dialog_error = Some(error);
                    cx.notify();
                }
            },
            1 if wizard.path.is_some() => self.wizard_go(2, window, cx),
            2 if wizard.engine().is_some() => self.save_wizard_postgres(true, window, cx),
            2 => self.wizard_save(window, cx),
            _ => {}
        }
    }

    fn wizard_choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !matches!(&self.dialog, Some(Dialog::Wizard(wizard)) if wizard.step == 1) {
            return;
        }
        self.busy = true;
        self.dialog_error = None;
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t("Choose SQLite file").into()),
        });
        cx.spawn_in(window, async move |view, cx| {
            let prepared = match picked.await {
                Ok(Ok(Some(paths))) => {
                    cx.background_spawn(async move {
                        paths.into_iter().next().map(prepare_file).transpose()
                    })
                    .await
                }
                _ => Ok(None),
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                view.dialog_error = prepared.as_ref().err().copied();
                let Some(wizard) = view.wizard() else { return };
                if let Ok(Some((path, stem))) = prepared {
                    let current = wizard.name.read(cx).value();
                    if current.is_empty() || current.as_ref() == wizard.suggested {
                        wizard
                            .name
                            .update(cx, |name, cx| name.set_value(stem.clone(), window, cx));
                    }
                    wizard.file_display.update(cx, |field, cx| {
                        field.set_value(path.to_string_lossy().into_owned(), window, cx);
                    });
                    wizard.suggested = stem;
                    wizard.path = Some(path);
                    wizard.tested = false;
                }
                wizard.file_focus.focus(window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn wizard_test(&mut self, cx: &mut Context<Self>) {
        self.dialog_error = None;
        let Some(wizard) = self.wizard() else { return };
        wizard.tested = false;
        let Some(path) = wizard.path.clone() else {
            self.dialog_error = Some("Choose a SQLite file first.");
            cx.notify();
            return;
        };
        self.busy = true;
        cx.spawn(async move |view, cx| {
            let tested = cx
                .background_spawn({
                    let path = path.clone();
                    async move { sqlite::catalog(&path).map(drop) }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.busy = false;
                view.dialog_error = tested.err();
                if let Some(wizard) = view.wizard()
                    && wizard.path.as_ref() == Some(&path)
                {
                    wizard.tested = tested.is_ok();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn wizard_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Wizard(wizard)) = &self.dialog else {
            return;
        };
        let (Some(path), label) = (wizard.path.clone(), wizard.label(cx)) else {
            return;
        };
        let data = self.data.clone();
        self.busy = true;
        self.dialog_error = None;
        cx.spawn_in(window, async move |view, cx| {
            let saved = cx
                .background_spawn(
                    async move { database::save_sqlite(&data, None, &path, Some(&label)) },
                )
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                match saved {
                    Ok(saved) => {
                        view.error = None;
                        view.close_dialog(window, cx);
                        view.load_profiles(Some(saved), cx);
                    }
                    Err(error) => view.dialog_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The whole dialog body, including its own footer.
    pub(super) fn wizard_body(
        &self,
        wizard: &Wizard,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut steps = div()
            .flex()
            .flex_wrap()
            .gap(px(12.))
            .pb(px(10.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.muted));
        let first = usize::from(wizard.previous.is_some());
        for (index, label) in STEPS.into_iter().enumerate().skip(first) {
            if index > first {
                steps = steps.child("›");
            }
            steps = steps.child(
                div()
                    .when(index == wizard.step, |step| {
                        step.font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                    })
                    .child(t(label)),
            );
        }
        let button = |id: &'static str, label: &'static str| {
            Button::new(id).small().label(t(label)).disabled(self.busy)
        };
        let cancel = button("database-wizard-cancel", "Cancel")
            .on_click(cx.listener(|view, _, window, cx| view.close_dialog(window, cx)));
        let back = |to: usize, cx: &mut Context<Self>| {
            button("database-wizard-back", "Back")
                .on_click(cx.listener(move |view, _, window, cx| view.wizard_go(to, window, cx)))
        };
        let footer = || {
            div()
                .flex()
                .flex_wrap()
                .justify_end()
                .gap(px(8.))
                .mt(px(4.))
        };
        let body = div().flex().flex_col().gap(px(10.)).child(steps);
        match wizard.step {
            0 => {
                let matches = (0..DRIVERS.len()).any(|driver| wizard.matches_driver(driver, cx));
                let picked = wizard.picked && wizard.matches_driver(wizard.driver, cx);
                let mut list = div()
                    .id("database-driver-list")
                    .role(Role::Group)
                    .aria_label(t("Connection type"))
                    .h((window.viewport_size().height - px(230.)).clamp(px(96.), px(350.)))
                    .bg(rgb(theme.panel))
                    .overflow_y_scroll()
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .rounded(px(6.));
                list = if matches {
                    let mut last_category = None;
                    for (index, engine) in DRIVERS.into_iter().enumerate() {
                        if !wizard.matches_driver(index, cx) {
                            continue;
                        }
                        let category = category(index);
                        if last_category != Some(category) {
                            last_category = Some(category);
                            list = list.child(
                                div()
                                    .px(px(4.))
                                    .text_size(ui_text(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.secondary))
                                    .child(t(category)),
                            );
                        }
                        let driver = driver_label(index);
                        let picked = picked && index == wizard.driver;
                        list = list.child(
                        div()
                            .id(("database-driver", index))
                            .role(Role::Button)
                            .aria_label(driver)
                            .aria_toggled(if picked { Toggled::True } else { Toggled::False })
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .w(relative(if window.viewport_size().width >= px(420.) { 0.5 } else { 1. }))
                            .min_h(px(36.))
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(if picked {
                                theme.accent
                            } else {
                                theme.control_border
                            }))
                            .bg(rgb(if picked {
                                theme.accent_soft
                            } else {
                                theme.control
                            }))
                            .cursor_pointer()
                            .track_focus(&wizard.driver_focus[index])
                            .tab_index(0)
                            .hover(|driver| {
                                if picked { driver } else { driver.bg(rgb(theme.raised)).border_color(rgb(theme.control_border)) }
                            })
                            .focus_visible(|driver| driver.border_color(rgb(theme.accent)))
                             .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                                let key = &event.keystroke;
                                if !key.modifiers.modified() && matches!(key.key.as_str(), "home" | "end" | "up" | "down" | "left" | "right")
                                    && let Some(wizard) = view.wizard()
                                {
                                    let mut matching = (0..DRIVERS.len()).filter(|&candidate| wizard.matches_driver(candidate, cx));
                                    let next = match key.key.as_str() {
                                        "home" => matching.next(),
                                        "end" => matching.next_back(),
                                        "left" | "up" => matching.rfind(|&candidate| candidate < index),
                                        _ => matching.find(|&candidate| candidate > index),
                                    };
                                    wizard.select_driver(next.unwrap_or(index));
                                    wizard.picked = true;
                                    wizard.driver_focus[wizard.driver].focus(window, cx);
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            }))
                            .when(engine.is_some(), |driver| driver.child(icon("server", 18., theme.secondary)))
                            .when(engine.is_none(), |driver| driver.child(img(sqlite_logo()).size(px(18.))))
                            .child(div().flex_1().child(driver))
                            .when(picked, |driver| {
                                driver.child(icon("check", 15., theme.accent))
                            })
                            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                                if let Some(wizard) = view.wizard() {
                                    wizard.select_driver(index);
                                    wizard.picked = true;
                                }
                                if matches!(event, ClickEvent::Keyboard(key) if key.button == KeyboardButton::Enter) || event.click_count() == 2 {
                                    view.wizard_go(1, window, cx);
                                }
                                cx.notify();
                            })),
                        );
                    }
                    list
                } else {
                    list.child(
                        div()
                            .flex()
                            .size_full()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(theme.secondary))
                            .child(t("No matching connection types")),
                    )
                };
                let mut search = Input::new(&wizard.search)
                    .small()
                    .aria_label(t("Search connection types"))
                    .prefix(icon("search", 15., theme.secondary));
                if !wizard.search.read(cx).value().is_empty() {
                    let state = wizard.search.clone();
                    search = search.suffix(
                        icon_button("database-search-clear", "x", t("Clear search"), theme)
                            .size(px(22.))
                            .role(Role::Button)
                            .aria_label(t("Clear search"))
                            .tab_index(0)
                            .on_click(cx.listener(move |_, _, window, cx| {
                                state.update(cx, |input, cx| input.set_value("", window, cx));
                                state.focus_handle(cx).focus(window, cx);
                                cx.notify();
                            })),
                    );
                }
                body.child(
                    div()
                        .child(search)
                        .capture_action(cx.listener(|view, _: &MoveDown, window, cx| {
                            view.focus_wizard_driver(window, cx);
                        }))
                        .capture_action(cx.listener(|view, _: &MoveUp, window, cx| {
                            view.focus_wizard_driver(window, cx);
                        }))
                        .capture_action(cx.listener(|view, action: &Enter, window, cx| {
                            if !action.shift && !action.secondary
                                && matches!(&view.dialog, Some(Dialog::Wizard(wizard))
                                    if wizard.search.focus_handle(cx).is_focused(window) && !wizard.search.read(cx).is_composing())
                            {
                                cx.stop_propagation();
                                view.wizard_next(window, cx);
                            }
                        })),
                )
                .child(list)
                .child(
                    footer().child(cancel).child(
                        button("database-wizard-next", "Next")
                            .primary()
                            .disabled(!picked)
                            .on_click(
                                cx.listener(|view, _, window, cx| view.wizard_go(1, window, cx)),
                            ),
                    ),
                )
            }
            step => {
                let heading = div()
                    .text_size(ui_text(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(step == 2, |heading| {
                        heading.track_focus(&wizard.review_focus)
                    })
                    .child(driver_label(wizard.driver));
                let file = wizard.path.as_ref().map(|path| path.display().to_string());
                let field = |label: &'static str| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.secondary))
                        .child(t(label))
                };
                let content = if step == 1 {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(
                            field("Connection name").child(
                                Input::new(&wizard.name)
                                    .aria_label(t("Connection name"))
                                    .disabled(self.busy),
                            ),
                        )
                        .child(if wizard.engine().is_some() {
                            self.postgres_setup(wizard, theme, cx)
                        } else {
                            div()
                                .flex()
                                .items_end()
                                .gap(px(10.))
                                .child(
                                    field("Database file").flex_1().min_w_0().child(
                                        Input::new(&wizard.file_display)
                                            .aria_label(t("Database file"))
                                            .readonly(true)
                                            .disabled(self.busy),
                                    ),
                                )
                                .child(
                                    button("database-wizard-file", "Choose File…")
                                        .icon(Icon::default().path("folder-open"))
                                        .track_focus(&wizard.file_focus)
                                        .on_click(cx.listener(|view, _, window, cx| {
                                            view.wizard_choose(window, cx)
                                        })),
                                )
                        })
                } else {
                    let fact = |label: &'static str, value: String| {
                        div()
                            .flex()
                            .gap(px(10.))
                            .py(px(6.))
                            .child(
                                div()
                                    .w(relative(0.32))
                                    .flex_none()
                                    .text_color(rgb(theme.secondary))
                                    .child(t(label)),
                            )
                            .child(div().flex_1().min_w_0().child(value))
                    };
                    div()
                        .flex()
                        .flex_col()
                        .text_size(ui_text(11.))
                        .child(fact("Connection name", wizard.label(cx)))
                        .when_some(
                            wizard.server_target(cx).ok().filter(|target| {
                                target.engine == database::postgres::Engine::Postgres
                            }),
                            |review, target| {
                                let tls = t(if target.tls {
                                    "Verify server certificate and hostname"
                                } else {
                                    "TLS disabled"
                                });
                                review.children(
                                    [
                                        fact("Host", target.host),
                                        fact("Port", target.port.to_string()),
                                        fact("Database", target.database),
                                        fact("Username", target.username),
                                        fact("TLS", tls.into()),
                                    ]
                                    .into_iter()
                                    .map(|row| row.border_t_1().border_color(rgb(theme.line))),
                                )
                            },
                        )
                        .when(
                            wizard.engine() != Some(database::postgres::Engine::Postgres),
                            |review| {
                                review.child(
                                    if wizard.engine().is_some() {
                                        let address = wizard
                                            .server_target(cx)
                                            .map(|target| {
                                                if target.engine.search() {
                                                    format!("{}:{}", target.host, target.port)
                                                } else {
                                                    format!(
                                                        "{}@{}:{}/{}",
                                                        target.username,
                                                        target.host,
                                                        target.port,
                                                        target.database
                                                    )
                                                }
                                            })
                                            .unwrap_or_default();
                                        fact(driver_label(wizard.driver), address)
                                    } else {
                                        fact("Database file", file.unwrap_or_default())
                                    }
                                    .border_t_1()
                                    .border_color(rgb(theme.line)),
                                )
                            },
                        )
                        .child(
                            div()
                                .mt(px(10.))
                                .text_color(rgb(if wizard.tested {
                                    theme.success
                                } else {
                                    theme.muted
                                }))
                                .child(t(if wizard.tested {
                                    "Connection successful."
                                } else {
                                    "Connection not verified."
                                })),
                        )
                };
                let (message, tone) = match self.dialog_error {
                    Some(error) => (t(error), theme.error),
                    None if self.busy => (t("Working…"), theme.muted),
                    None if wizard.tested && step == 1 => {
                        (t("Connection successful."), theme.success)
                    }
                    None => ("", theme.muted),
                };
                let postgres = wizard.engine().is_some();
                let ready = if postgres {
                    wizard.server_target(cx).is_ok()
                } else {
                    wizard.path.is_some()
                };
                let mut actions = footer();
                if step == 1 {
                    actions = actions.child(
                        button("database-wizard-test", "Test Connection")
                            .mr_auto()
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if postgres {
                                    view.test_wizard_postgres(cx);
                                } else {
                                    view.wizard_test(cx);
                                }
                            })),
                    );
                }
                if step > first {
                    actions = actions.child(back(step - 1, cx));
                }
                actions = actions.child(cancel);
                if postgres && step == 2 {
                    actions = actions.child(
                        button("database-wizard-save", "Save")
                            .disabled(self.busy || !ready)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.save_wizard_postgres(false, window, cx)
                            })),
                    );
                }
                actions = actions.child(
                    button(
                        "database-wizard-submit",
                        if step == 1 {
                            "Review"
                        } else if postgres {
                            "Save & Connect"
                        } else {
                            "Save & Open"
                        },
                    )
                    .disabled(self.busy || !ready)
                    .on_click(cx.listener(|view, _, window, cx| view.wizard_next(window, cx))),
                );
                body.child(heading)
                    .child(content)
                    .when(step == 1 || !message.is_empty(), |body| {
                        body.child(
                            div()
                                .flex()
                                .justify_end()
                                .min_h(px(16.))
                                .text_size(ui_text(11.))
                                .text_color(rgb(tone))
                                .child(message),
                        )
                    })
                    .child(actions)
            }
        }
    }
}
