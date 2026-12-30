use super::*;

impl DatabaseView {
    pub(in crate::database) fn open_postgres_password(
        &mut self,
        profile: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.dialog.is_some() {
            return;
        }
        let Some(entry) = self.profiles.iter().find(|entry| entry.id == profile) else {
            return;
        };
        let Some(target) = entry.postgres.clone() else {
            return;
        };
        let label = entry.label.clone();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("Enter the database password"))
                .masked(true)
        });
        let events = Self::submit_on_enter(&input, window, cx);
        input.focus_handle(cx).focus(window, cx);
        self.show(
            Dialog::PostgresPassword {
                profile,
                label,
                target,
                input,
                _events: events,
                connect: None,
                remember: true,
            },
            cx,
        );
    }

    pub(in crate::database) fn start_rename(
        &mut self,
        profile: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(label) = self.label(profile) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(t("Local shop")));
        input.update(cx, |input, cx| input.insert(label, window, cx));
        let events = Self::submit_on_enter(&input, window, cx);
        input.focus_handle(cx).focus(window, cx);
        self.show(
            Dialog::Rename {
                profile,
                input,
                _events: events,
            },
            cx,
        );
    }

    pub(in crate::database) fn confirm_remove(
        &mut self,
        profile: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(label) = self.label(profile) {
            self.show_focused(Dialog::Remove { profile, label }, window, cx);
        }
    }

    pub(super) fn connecting(&self) -> bool {
        self.busy
            && matches!(
                self.dialog,
                Some(Dialog::PostgresPassword {
                    connect: Some(_),
                    ..
                })
            )
    }

    /// Install a connection the server accepted, closing the previous one.
    /// False while that one is still running something.
    pub(super) fn accept_login(
        &mut self,
        profile: i64,
        password: Arc<zeroize::Zeroizing<Vec<u8>>>,
        catalog: Catalog,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.close_other_connections(profile, cx) {
            return false;
        }
        self.postgres_passwords.insert(profile, password);
        self.collapsed.retain(|&id| id != profile);
        self.install_catalog(profile, catalog, cx);
        let tables: Vec<_> = self.tabs.iter()
            .filter(|tab| tab.profile == profile
                && matches!(&tab.content, crate::database::Content::Table(table) if !table.show_diagram && table.page.is_none()))
            .map(|tab| tab.id)
            .collect();
        for tab in tables {
            self.reload(tab, cx);
        }
        true
    }

    /// Forget a password the server stopped accepting and ask for it again.
    pub(in crate::database) fn reprompt_rejected_password(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.dialog.is_some() {
            return;
        }
        let Some((profile, error, tab)) = self.tabs.iter_mut().find_map(|tab| {
            let error = tab.error.filter(|e| postgres::authentication_failed(e))?;
            Some((tab.profile, error, tab))
        }) else {
            return;
        };
        // Replaced, so this failure is answered only once.
        tab.error = Some("Open the PostgreSQL connection before running a query.");
        self.postgres_passwords.remove(&profile);
        self.remember_password(profile, None, cx);
        self.open_postgres_password(profile, window, cx);
        self.dialog_error = Some(error);
        cx.notify();
    }

    pub(super) fn submit_postgres_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::PostgresPassword {
            profile,
            target,
            input,
            ..
        }) = &mut self.dialog
        else {
            return;
        };
        if self.busy {
            return;
        }
        let value = input.read(cx).value();
        if !postgres::valid_password(&value) {
            self.dialog_error =
                Some("Password must be at most 1023 bytes without line breaks or NUL characters.");
            cx.notify();
            return;
        }
        let profile = *profile;
        if !self
            .profiles
            .iter()
            .any(|entry| entry.id == profile && entry.postgres.as_ref() == Some(target))
        {
            input.update(cx, |input, cx| input.set_value("", window, cx));
            self.dialog_error =
                Some("The connection changed. Open it again with the latest settings.");
            cx.notify();
            return;
        }
        let target = target.clone();
        // Refused before connecting; checked again once the server answers.
        if !self.can_switch_to(profile) {
            self.dialog_error = Some(crate::database::SWITCH_BLOCKED);
            cx.notify();
            return;
        }
        let Some(Dialog::PostgresPassword {
            input,
            connect,
            remember,
            ..
        }) = &mut self.dialog
        else {
            return;
        };
        let remember = *remember;
        let Some(runtime) = crate::runtime::get() else {
            self.dialog_error = Some("Unable to start PostgreSQL connection.");
            cx.notify();
            return;
        };
        let password = Arc::new(zeroize::Zeroizing::new(value.as_bytes().to_vec()));
        let candidate = password.clone();
        input.update(cx, |input, cx| input.set_value("", window, cx));
        let input = input.clone();
        let expected = target.clone();
        let mut job = PostgresJob(runtime.spawn(async move {
            postgres::catalog(
                &target,
                (!candidate.is_empty()).then_some(candidate.as_slice()),
            )
            .await
        }));
        self.busy = true;
        self.dialog_error = None;
        // The disabled input takes no keys; Escape has to reach the dialog.
        self.dialog_focus.focus(window, cx);
        *connect = Some(cx.spawn_in(window, async move |view, cx| {
            let loaded = (&mut job.0)
                .await
                .unwrap_or(Err("Unable to read the PostgreSQL schema."));
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                match loaded {
                    Ok(catalog)
                        if view.profiles.iter().any(|entry| {
                            entry.id == profile && entry.postgres.as_ref() == Some(&expected)
                        }) =>
                    {
                        let entry = remember.then(|| (expected.clone(), password.clone()));
                        if view.accept_login(profile, password, Catalog::Postgres(catalog), cx) {
                            view.remember_password(profile, entry, cx);
                            view.close_dialog(window, cx);
                        } else {
                            view.dialog_error = Some(crate::database::SWITCH_BLOCKED);
                            cx.notify();
                        }
                    }
                    Ok(_) => {
                        view.dialog_error =
                            Some("The connection changed. Open it again with the latest settings.");
                        cx.notify();
                    }
                    Err(error) => {
                        view.dialog_error = Some(error);
                        input.focus_handle(cx).focus(window, cx);
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn password_fields(
        &self,
        target: &postgres::Target,
        input: &Entity<InputState>,
        remember: bool,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(target.engine == postgres::Engine::Postgres, |body| {
                body.child(note(
                    format!("{} · {}:{}", target.database, target.host, target.port),
                    theme,
                ))
            })
            .child(ui::form_field(
                "Password", input, self.busy, window, cx, theme,
            ))
            .child(ui::toggle_row(
                t("Remember password"),
                ui::toggle("database-remember-password", remember, theme)
                    .tab_index(0)
                    .tab_stop(!self.busy)
                    .enabled(!self.busy)
                    .when(!self.busy, |toggle| {
                        toggle.on_click(cx.listener(|view, _, _, cx| {
                            if let Some(Dialog::PostgresPassword { remember, .. }) =
                                &mut view.dialog
                            {
                                *remember = !*remember;
                                cx.notify();
                            }
                        }))
                    }),
            ))
            .into_any_element()
    }
}
