use super::{DatabaseView, postgres};
use crate::database::{Content, passwords, query::table_statement};
use gpui::{AppContext, Context, Window};
use rakit_core::database;

impl DatabaseView {
    /// Turn a table tab holding edited SQL into a query tab, so that closing
    /// the connection does not close it with the draft.
    fn keep_table_drafts(&mut self, profile: i64, cx: &mut Context<Self>) {
        let engine = self.server_engine(profile);
        for mut tab in std::mem::take(&mut self.tabs) {
            tab.content = match tab.content {
                Content::Table(table)
                    if tab.profile == profile && {
                        let (size, offset) = table.query.synced;
                        table.query.editor.read(cx).value().as_ref()
                            != table_statement(engine, &table.name, size, offset)
                    } =>
                {
                    let mut query = table.query;
                    self.next_query_number += 1;
                    query.number = self.next_query_number;
                    tab.load = None;
                    tab.error = None;
                    Content::Query(Box::new(query))
                }
                content => content,
            };
            self.tabs.push(tab);
        }
    }

    fn wizard_credentials(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(postgres::Target, passwords::Password)> {
        let wizard = self.wizard()?;
        let params = wizard.server_target(cx).and_then(|target| {
            wizard
                .server
                .password(cx)
                .map(|password| (target, password))
        });

        match params {
            Ok(params) => Some(params),
            Err(error) => {
                self.dialog_error = Some(error);
                cx.notify();
                None
            }
        }
    }

    pub(in crate::database::wizard) fn test_wizard_postgres(&mut self, cx: &mut Context<Self>) {
        let Some((target, password)) = self.wizard_credentials(cx) else {
            return;
        };
        let Some(runtime) = crate::runtime::get() else {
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

    pub(in crate::database::wizard) fn save_wizard_postgres(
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

        let remember = wizard.server.remember;
        let Some((target, password)) = self.wizard_credentials(cx) else {
            return;
        };
        let edited = previous.as_ref().map(|profile| profile.id);
        if edited.is_some_and(|id| self.query_files_block_removal(id, cx)) {
            self.dialog_error =
                Some("Finish running and saving queries before editing this connection.");
            cx.notify();
            return;
        }
        let data = self.data.clone();
        let kept = password.clone();
        self.busy = true;
        self.dialog_error = None;
        cx.spawn_in(window, async move |view, cx| {
            let (saved, target, label) = cx
                .background_spawn(async move {
                    let saved = database::save_postgres(&data, previous.as_ref(), &label, &target);
                    // An untyped password leaves what is remembered alone.
                    if let Ok(id) = saved
                        && (!remember || !kept.is_empty())
                    {
                        let entry = remember.then_some((&target, kept.as_slice()));
                        // Failing to remember only means being asked again.
                        let _ = passwords::set(&data, id, entry);
                    }
                    (saved, target, label)
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                match saved {
                    Ok(id) => {
                        if edited.is_some() {
                            view.keep_table_drafts(id, cx);
                            // Clears results; drafts stay in their query tabs.
                            view.close_connection(id, cx);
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
}
