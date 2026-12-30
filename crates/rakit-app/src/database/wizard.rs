//! Adding a connection in three steps, ported from RaKit's
//! `ConnectionEditor.tsx` and `ConnectionActions.tsx` (3cab6227).

mod driver;
mod render;
mod review;
mod server;
mod setup;
mod sqlite_file;

use super::{DatabaseView, dialog::Dialog, explorer::driver_logo};
use crate::icons::{icon, icon_button};
use crate::prefs::ui_text;
use crate::ui::{self, Kind};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Enter, Input, InputEvent, InputState, MoveDown, MoveUp};
use rakit_core::{
    database::{self, postgres::Engine, sqlite},
    i18n::t,
    theme::Theme,
};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    Driver,
    Setup,
    Review,
}
const STEPS: [(Step, &str); 3] = [
    (Step::Driver, "Connection type"),
    (Step::Setup, "Setup & Test"),
    (Step::Review, "Review"),
];

const CATEGORY: &str = "Relational (SQL)";

const DRIVER: &str = "SQLite";
const SQLITE_CARD: usize = 1;
const DRIVERS: [Option<Engine>; 2] = [Some(Engine::Postgres), None];

fn driver_label(index: usize) -> &'static str {
    DRIVERS[index].map_or(DRIVER, Engine::label)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

pub struct Wizard {
    previous: Option<super::Profile>,
    step: Step,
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
        let query = self.search.read(cx).value().trim().to_lowercase();
        driver_label(driver).to_lowercase().contains(&query)
            || DRIVERS[driver].is_some_and(|engine| engine.kind().contains(&query))
            || CATEGORY.to_lowercase().contains(&query)
            || t(CATEGORY).to_lowercase().contains(&query)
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
            .find(|profile| profile.id == id && profile.postgres.is_some())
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
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("Local shop"))
                .validate(|value, _| value.len() <= 255)
        });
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
            Dialog::Wizard(Box::new(Wizard {
                previous,
                step: if editing { Step::Setup } else { Step::Driver },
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
            })),
            cx,
        );
    }

    fn wizard(&mut self) -> Option<&mut Wizard> {
        match &mut self.dialog {
            Some(Dialog::Wizard(wizard)) => Some(wizard),
            _ => None,
        }
    }

    fn wizard_go(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog_error = None;
        if let Some(wizard) = self.wizard() {
            wizard.step = step;
            match step {
                Step::Driver => wizard.search.focus_handle(cx).focus(window, cx),
                Step::Setup => {
                    wizard.picked = true;
                    if wizard.engine().is_some() {
                        wizard.server.focus(window, cx);
                    } else {
                        wizard.file_focus.focus(window, cx);
                    }
                }
                Step::Review => wizard.review_focus.focus(window, cx),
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
            Step::Driver => {
                let driver = std::iter::once(wizard.driver)
                    .chain(0..DRIVERS.len())
                    .find(|&driver| wizard.matches_driver(driver, cx));
                if let Some(driver) = driver
                    && let Some(wizard) = self.wizard()
                {
                    wizard.select_driver(driver);
                    self.wizard_go(Step::Setup, window, cx);
                }
            }
            Step::Setup if wizard.engine().is_some() => match wizard.server_target(cx) {
                Ok(_) => self.wizard_go(Step::Review, window, cx),
                Err(error) => {
                    self.dialog_error = Some(error);
                    cx.notify();
                }
            },
            Step::Setup if wizard.path.is_some() => self.wizard_go(Step::Review, window, cx),
            Step::Review if wizard.engine().is_some() => {
                self.save_wizard_postgres(true, window, cx)
            }
            Step::Review => self.wizard_save(window, cx),
            _ => {}
        }
    }
}
