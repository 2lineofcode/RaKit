//! PostgreSQL setup fields for the Database Vault wizard.

mod connection;
#[cfg(test)]
mod tests;

use super::{DatabaseView, Wizard};
use crate::icons::icon;
use crate::prefs::ui_text;
use crate::ui::{self, Enabled as _, Kind};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use rakit_core::{database::postgres, i18n::t, theme::Theme};
use std::sync::Arc;
use zeroize::Zeroizing;

pub(super) struct Server {
    host: Entity<InputState>,
    port: Entity<InputState>,
    database: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    url: Entity<InputState>,
    ca: Entity<TextareaState>,
    tls: bool,
    remember: bool,
    advanced: bool,
    _changes: Vec<Subscription>,
}

impl Server {
    pub(super) fn new(window: &mut Window, cx: &mut Context<DatabaseView>) -> Self {
        let host = cx.new(|cx| InputState::new(window, cx).placeholder("localhost"));
        let port = cx.new(|cx| {
            InputState::new(window, cx).placeholder(postgres::Engine::Postgres.port().to_string())
        });
        let database = cx.new(|cx| InputState::new(window, cx).placeholder("shop"));
        let username = cx.new(|cx| InputState::new(window, cx).placeholder("postgres"));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("Enter the database password"))
                .masked(true)
        });
        let url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("postgresql://postgres@localhost:5432/shop")
                .masked(true)
        });
        let ca = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("-----BEGIN CERTIFICATE-----\n…\n-----END CERTIFICATE-----")
        });
        let on_change =
            |view: &mut DatabaseView, event: &InputEvent, cx: &mut Context<DatabaseView>| {
                if matches!(event, InputEvent::Change) {
                    view.wizard_changed(cx);
                }
            };
        let mut changes: Vec<_> = [&host, &port, &database, &username, &password]
            .into_iter()
            .map(|field| cx.subscribe(field, move |view, _, event, cx| on_change(view, event, cx)))
            .collect();
        changes.push(cx.subscribe(&ca, move |view, _, event, cx| on_change(view, event, cx)));
        changes.push(
            cx.subscribe_in(&url, window, |view, _, event, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                } => view.import_postgres_url(window, cx),
                _ => {}
            }),
        );
        Self {
            host,
            port,
            database,
            username,
            password,
            url,
            ca,
            tls: true,
            remember: true,
            advanced: false,
            _changes: changes,
        }
    }

    pub(super) fn populate(
        &mut self,
        target: &postgres::Target,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (field, value) in [
            (&self.host, target.host.clone()),
            (&self.port, target.port.to_string()),
            (&self.database, target.database.clone()),
            (&self.username, target.username.clone()),
        ] {
            field.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.tls = target.tls;
        if let Some(pem) = &target.ca_pem {
            self.advanced = true;
            self.ca
                .update(cx, |input, cx| input.set_value(pem.clone(), window, cx));
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.host.focus_handle(cx).focus(window, cx);
    }

    pub(super) fn target(
        &self,
        engine: postgres::Engine,
        cx: &App,
    ) -> Result<postgres::Target, &'static str> {
        const ADDRESS: &str = "Enter a valid PostgreSQL host, port, database, and username.";
        let port = self.port.read(cx).value();
        let pem = self.ca.read(cx).value();
        let target = postgres::Target {
            engine,
            host: self.host.read(cx).value().trim().to_owned(),
            port: if port.trim().is_empty() {
                engine.port()
            } else {
                port.trim().parse().map_err(|_| ADDRESS)?
            },
            database: self.database.read(cx).value().trim().to_owned(),
            username: self.username.read(cx).value().trim().to_owned(),
            tls: self.tls,
            ca_pem: (self.tls && !pem.trim().is_empty()).then(|| pem.trim().to_owned()),
        };
        if !target.valid_address() {
            return Err(ADDRESS);
        }
        Ok(target)
    }

    fn password(&self, cx: &App) -> Result<Arc<Zeroizing<Vec<u8>>>, &'static str> {
        let password = self.password.read(cx).value();
        if !postgres::valid_password(&password) {
            return Err(
                "Password must be at most 1023 bytes without line breaks or NUL characters.",
            );
        }
        Ok(Arc::new(Zeroizing::new(password.as_bytes().to_vec())))
    }
}

impl DatabaseView {
    fn wizard_changed(&mut self, cx: &mut Context<Self>) {
        self.dialog_error = None;
        if let Some(wizard) = self.wizard() {
            wizard.tested = false;
        }
        cx.notify();
    }

    fn import_postgres_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(wizard) = self.wizard() else { return };
        let Some(engine) = wizard.engine() else {
            return;
        };
        let fields = &mut wizard.server;
        let url = fields.url.read(cx).value();
        if url.trim().is_empty() {
            return;
        }
        let imported = postgres::Target::from_url(&url, engine);
        match imported {
            Ok((target, password)) => {
                fields.populate(&target, window, cx);
                if wizard.name.read(cx).value().trim().is_empty() {
                    wizard.name.update(cx, |name, cx| {
                        name.set_value(target.database.clone(), window, cx)
                    });
                }
                fields.password.update(cx, |input, cx| {
                    input.set_value(password.as_str(), window, cx)
                });
                fields
                    .url
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.wizard_changed(cx);
            }
            Err(error) => {
                self.dialog_error = Some(error);
                cx.notify();
            }
        }
    }

    pub(super) fn postgres_setup(
        &self,
        wizard: &Wizard,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let fields = &wizard.server;
        let tls = fields.tls;
        let input = |text: &'static str, state: &Entity<InputState>, cx: &App| {
            self.wizard_field(text, state, window, cx, theme).flex_1()
        };
        let mut form = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(input("Host", &fields.host, cx))
                    .child(
                        self.wizard_field("Port", &fields.port, window, cx, theme)
                            .w(px(110.))
                            .flex_none(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(input("Database", &fields.database, cx))
                    .child(input("Username", &fields.username, cx)),
            )
            .child(input("Password", &fields.password, cx));
        let locked = self.busy;
        form = form
            .child(ui::toggle_row(
                t("Remember password"),
                ui::toggle("database-wizard-remember", fields.remember, theme)
                    .tab_index(0)
                    .tab_stop(!locked)
                    .enabled(!locked)
                    .when(!locked, |toggle| {
                        toggle.on_click(cx.listener(|view, _, _, cx| {
                            if let Some(wizard) = view.wizard() {
                                wizard.server.remember = !wizard.server.remember;
                            }
                            cx.notify();
                        }))
                    }),
            ))
            .child(ui::toggle_row(
                t("TLS"),
                ui::toggle("database-postgres-tls", tls, theme)
                    .tab_index(0)
                    .tab_stop(!locked)
                    .enabled(!locked)
                    .when(!locked, |toggle| {
                        toggle.on_click(cx.listener(|view, _, _, cx| {
                            if let Some(wizard) = view.wizard() {
                                wizard.server.tls = !wizard.server.tls;
                            }
                            view.wizard_changed(cx);
                        }))
                    }),
            ));
        form = form.child(
            ui::list_row("database-postgres-advanced", false, theme)
                .role(Role::Button)
                .tab_index(0)
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(ui::CONTROL_HEIGHT))
                .text_color(rgb(theme.secondary))
                .child(icon(
                    if fields.advanced {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    12.,
                    theme.secondary,
                ))
                .child(t("Advanced options"))
                .on_click(cx.listener(|view, _, _, cx| {
                    if let Some(wizard) = view.wizard() {
                        wizard.server.advanced = !wizard.server.advanced;
                    }
                    cx.notify();
                })),
        );
        if fields.advanced {
            let empty = self.busy || fields.url.read(cx).value().trim().is_empty();
            form = form.child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(input("Connection URL", &fields.url, cx))
                    .child(
                        ui::dialog_button(
                            "database-postgres-url",
                            t("Use URL"),
                            Kind::Plain,
                            !empty,
                            theme,
                        )
                        .h(px(ui::CONTROL_HEIGHT))
                        .when(!empty, |import| {
                            import.on_click(cx.listener(|view, _, window, cx| {
                                view.import_postgres_url(window, cx)
                            }))
                        }),
                    ),
            );
            if fields.tls {
                let focused = fields.ca.focus_handle(cx).is_focused(window);
                form = form.child(ui::dialog_field(
                    t("CA certificate (PEM)"),
                    ui::text_area_control(
                        Textarea::new(&fields.ca).disabled(self.busy),
                        focused,
                        theme,
                    )
                    .text_size(ui_text(12.)),
                    theme,
                ));
            }
        }
        form
    }
}
