//! PostgreSQL setup fields for the Database Vault wizard.

use super::{DatabaseView, Wizard};
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Disableable, Sizable,
    button::Button,
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
};
use rakit_core::{
    database::{self, postgres},
    i18n::t,
    theme::Theme,
};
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
    mongo: Option<postgres::MongoSettings>,
    auth_database: Entity<InputState>,
    tls: bool,
    advanced: bool,
    _changes: Vec<Subscription>,
}

impl Server {
    pub(super) fn new(window: &mut Window, cx: &mut Context<DatabaseView>) -> Self {
        let host = cx.new(|cx| InputState::new(window, cx).placeholder("localhost"));
        let port = cx.new(|cx| InputState::new(window, cx));
        let database = cx.new(|cx| InputState::new(window, cx));
        let username = cx.new(|cx| InputState::new(window, cx));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let url = cx.new(|cx| InputState::new(window, cx).masked(true));
        let ca = cx.new(|cx| TextareaState::new(window, cx));
        let auth_database = cx.new(|cx| InputState::new(window, cx).placeholder("admin"));
        let on_change =
            |view: &mut DatabaseView, event: &InputEvent, cx: &mut Context<DatabaseView>| {
                if matches!(event, InputEvent::Change) {
                    view.wizard_changed(cx);
                }
            };
        let mut changes: Vec<_> = [
            &host,
            &port,
            &database,
            &username,
            &password,
            &auth_database,
        ]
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
            mongo: None,
            auth_database,
            tls: true,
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
        self.mongo.clone_from(&target.mongo);
        if let Some(options) = &self.mongo {
            self.advanced = true;
            self.auth_database.update(cx, |input, cx| {
                input.set_value(options.auth_source.clone(), window, cx)
            });
        }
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
        let mongo = (engine == postgres::Engine::MongoDB).then(|| {
            let mut options = self.mongo.clone().unwrap_or_default();
            let auth = self.auth_database.read(cx).value();
            options.auth_source = if auth.trim().is_empty() && !options.srv {
                "admin".into()
            } else {
                auth.trim().to_owned()
            };
            options
        });
        let target = postgres::Target {
            engine,
            mongo,
            host: self.host.read(cx).value().trim().to_owned(),
            port: if port.trim().is_empty() {
                if engine == postgres::Engine::ClickHouse && self.tls {
                    8443
                } else {
                    engine.port()
                }
            } else {
                port.trim().parse().map_err(|_| ADDRESS)?
            },
            database: {
                let value = self.database.read(cx).value();
                if engine == postgres::Engine::Elasticsearch {
                    String::new()
                } else if engine.key_value() && value.trim().is_empty() {
                    "0".into()
                } else {
                    value.trim().to_owned()
                }
            },
            username: if engine == postgres::Engine::Elasticsearch {
                String::new()
            } else {
                self.username.read(cx).value().trim().to_owned()
            },
            tls: self.tls || engine.requires_tls(),
            ca_pem: (engine != postgres::Engine::MongoDB
                && (self.tls || engine.requires_tls())
                && !pem.trim().is_empty())
            .then(|| pem.trim().to_owned()),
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
            Ok((mut target, password)) => {
                if engine == postgres::Engine::OpenSearch {
                    target.username = fields.username.read(cx).value().to_string();
                    target.database = fields.database.read(cx).value().to_string();
                }
                fields.populate(&target, window, cx);
                if engine == postgres::Engine::Postgres
                    && wizard.name.read(cx).value().trim().is_empty()
                {
                    wizard.name.update(cx, |name, cx| {
                        name.set_value(target.database.clone(), window, cx)
                    });
                }
                if !engine.search() {
                    fields.password.update(cx, |input, cx| {
                        input.set_value(password.as_str(), window, cx)
                    });
                }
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

    pub(super) fn test_wizard_postgres(&mut self, cx: &mut Context<Self>) {
        let Some(wizard) = self.wizard() else { return };
        let params = wizard.server_target(cx).and_then(|target| {
            wizard
                .server
                .password(cx)
                .map(|password| (target, password))
        });
        let (target, password) = match params {
            Ok(params) => params,
            Err(error) => {
                self.dialog_error = Some(error);
                cx.notify();
                return;
            }
        };
        let Some(runtime) = crate::pane::terminal_ai_runtime() else {
            self.dialog_error = Some("Unable to start PostgreSQL connection.");
            cx.notify();
            return;
        };
        self.busy = true;
        self.dialog_error = None;
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_spawn(async move {
                    runtime
                        .block_on(postgres::catalog(
                            &target,
                            (!password.is_empty()).then_some(password.as_slice()),
                        ))
                        .map(drop)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.busy = false;
                view.dialog_error = result.err();
                if let Some(wizard) = view.wizard() {
                    wizard.tested = result.is_ok();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn save_wizard_postgres(
        &mut self,
        connect: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let Some(wizard) = self.wizard() else { return };
        let label = wizard.label(cx);
        let previous = wizard.previous.clone();
        let params = wizard.server_target(cx).and_then(|target| {
            wizard
                .server
                .password(cx)
                .map(|password| (target, password))
        });
        let (target, password) = match params {
            Ok(params) => params,
            Err(error) => {
                self.dialog_error = Some(error);
                cx.notify();
                return;
            }
        };
        let edited = previous.as_ref().map(|profile| profile.id);
        if edited.is_some_and(|id| self.query_files_block_removal(id, cx)) {
            self.dialog_error =
                Some("Finish running and saving queries before editing this connection.");
            cx.notify();
            return;
        }
        let data = self.data.clone();
        self.busy = true;
        self.dialog_error = None;
        cx.spawn_in(window, async move |view, cx| {
            let (saved, target, label) = cx
                .background_spawn(async move {
                    let saved = database::save_postgres(&data, previous.as_ref(), &label, &target);
                    (saved, target, label)
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                match saved {
                    Ok(id) => {
                        if edited.is_some() {
                            view.close_connection(id, cx);
                            view.forget_postgres_query_cache(id);
                            if let Some(profile) =
                                view.profiles.iter_mut().find(|profile| profile.id == id)
                            {
                                profile.postgres = Some(target.clone());
                                profile.label = label;
                            }
                        }
                        view.close_dialog(window, cx);
                        view.load_profiles_with_password(
                            connect.then_some(id),
                            connect.then_some((target, password)),
                            cx,
                        );
                    }
                    Err(error) => view.dialog_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn postgres_setup(
        &self,
        wizard: &Wizard,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let fields = &wizard.server;
        let label = |text| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .text_size(ui_text(11.))
                .text_color(rgb(theme.secondary))
                .child(t(text))
        };
        let input = |text, state: &Entity<InputState>| {
            label(text)
                .min_w_0()
                .flex_1()
                .child(Input::new(state).aria_label(t(text)).disabled(self.busy))
        };
        let engine = wizard.engine();
        let search = engine.is_some_and(postgres::Engine::search);
        let opensearch = engine == Some(postgres::Engine::OpenSearch);
        let mut form = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(input("Host", &fields.host))
                    .child(input("Port", &fields.port)),
            )
            .when(!search, |form| {
                form.child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(input(
                            if engine.is_some_and(postgres::Engine::key_value) {
                                "Database number"
                            } else {
                                "Database"
                            },
                            &fields.database,
                        ))
                        .child(input("Username", &fields.username)),
                )
            })
            .when(opensearch, |form| {
                form.child(input("Username", &fields.username))
            })
            .child(input(
                if engine == Some(postgres::Engine::Elasticsearch) {
                    "API key"
                } else {
                    "Password"
                },
                &fields.password,
            ))
            .child(
                Checkbox::new("database-postgres-tls")
                    .label(t("TLS"))
                    .checked(
                        fields.tls || wizard.engine().is_some_and(postgres::Engine::requires_tls),
                    )
                    .disabled(
                        self.busy || wizard.engine().is_some_and(postgres::Engine::requires_tls),
                    )
                    .on_click(cx.listener(|view, checked, _, cx| {
                        if let Some(wizard) = view.wizard() {
                            wizard.server.tls = *checked;
                        }
                        view.wizard_changed(cx);
                    })),
            )
            .child(
                Button::new("database-postgres-advanced")
                    .small()
                    .label(t("Advanced options"))
                    .disabled(self.busy)
                    .on_click(cx.listener(|view, _, _, cx| {
                        if let Some(wizard) = view.wizard() {
                            wizard.server.advanced = !wizard.server.advanced;
                        }
                        cx.notify();
                    })),
            );
        if fields.advanced {
            if opensearch {
                form = form.child(input("Index pattern", &fields.database));
            }
            if engine == Some(postgres::Engine::MongoDB) {
                form = form.child(input("Authentication database", &fields.auth_database));
            }
            form = form.child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(input("Connection URL", &fields.url))
                    .child(
                        Button::new("database-postgres-url")
                            .small()
                            .label(t("Use URL"))
                            .disabled(self.busy || fields.url.read(cx).value().trim().is_empty())
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.import_postgres_url(window, cx)
                            })),
                    ),
            );
            if fields.tls && engine != Some(postgres::Engine::MongoDB) {
                form = form.child(
                    label("CA certificate (PEM)")
                        .child(Textarea::new(&fields.ca).disabled(self.busy)),
                );
            }
        }
        form
    }
}
