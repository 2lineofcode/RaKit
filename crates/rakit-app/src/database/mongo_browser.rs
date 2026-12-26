//! MongoDB document filter, sorting, and detail controls.

use super::{Content, DatabaseView, PostgresJob, dialog::Dialog};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Sizable,
    button::Button,
    checkbox::Checkbox,
    input::{Input, InputState, Textarea, TextareaState},
};
use rakit_core::{
    database::postgres::{self, MongoChange, MongoQuery, MongoReference},
    i18n::t,
    theme::Theme,
};

enum Draft {
    Insert {
        generated_id: String,
        input: Entity<TextareaState>,
    },
    Replace {
        reference: MongoReference,
        input: Entity<TextareaState>,
    },
    Delete(MongoReference),
}

pub(super) struct Form {
    pub tab: u64,
    generation: u64,
    collection: uuid::Uuid,
    draft: Draft,
}

impl Form {
    pub fn title(&self) -> &'static str {
        match self.draft {
            Draft::Insert { .. } => "Add document",
            Draft::Replace { .. } => "Edit document",
            Draft::Delete(_) => "Delete document",
        }
    }

    pub fn deleting(&self) -> bool {
        matches!(self.draft, Draft::Delete(_))
    }

    pub fn body(&self, busy: bool) -> Div {
        let body = div().flex().flex_col().gap(px(8.));
        match &self.draft {
            Draft::Insert { input, .. } | Draft::Replace { input, .. } => body
                .child(t("Document Extended JSON"))
                .child(Textarea::new(input).disabled(busy)),
            Draft::Delete(reference) => body.child(rakit_core::i18n::tf(
                "Delete document {0}?",
                &[&(u64::from(reference.offset) + 1).to_string()],
            )),
        }
    }

    fn change(&self, cx: &App) -> MongoChange {
        match &self.draft {
            Draft::Insert {
                generated_id,
                input,
            } => MongoChange::Insert {
                generated_id: generated_id.clone(),
                document: input.read(cx).value().to_string(),
            },
            Draft::Replace { reference, input } => MongoChange::Replace {
                reference: reference.clone(),
                document: input.read(cx).value().to_string(),
            },
            Draft::Delete(reference) => MongoChange::Delete {
                reference: reference.clone(),
            },
        }
    }
}

fn source_input(
    text: String,
    window: &mut Window,
    cx: &mut Context<DatabaseView>,
) -> Entity<TextareaState> {
    cx.new(|cx| {
        let mut input = TextareaState::new(window, cx).auto_grow(5, 16);
        input.set_value(text, window, cx);
        input
    })
}

pub(super) struct Browse {
    filter: Entity<TextareaState>,
    sort: Entity<InputState>,
    descending: bool,
    detail_load: Option<Task<()>>,
    pub(super) applied: MongoQuery,
}

impl Browse {
    pub(super) fn new(window: &mut Window, cx: &mut Context<DatabaseView>) -> Self {
        Self {
            filter: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 5)
                    .placeholder("{}")
            }),
            sort: cx.new(|cx| InputState::new(window, cx).placeholder("_id")),
            descending: false,
            detail_load: None,
            applied: MongoQuery::default(),
        }
    }
}

impl DatabaseView {
    pub(super) fn mongo_controls(
        &self,
        id: u64,
        browse: &Browse,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap(px(8.))
            .p(px(8.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .child(t("Document filter"))
                    .child(Textarea::new(&browse.filter)),
            )
            .child(
                div()
                    .w(px(160.))
                    .child(t("Sort field"))
                    .child(Input::new(&browse.sort).small()),
            )
            .child(
                Checkbox::new("mongodb-sort-desc")
                    .label(t("Descending"))
                    .checked(browse.descending)
                    .on_click(cx.listener(move |view, checked, _, cx| {
                        if let Some(tab) = view.tab(id)
                            && let Content::Table(table) = &mut tab.content
                            && let Some(browse) = &mut table.mongo
                        {
                            browse.descending = *checked;
                            cx.notify();
                        }
                    })),
            )
            .child(
                Button::new("mongodb-apply-filter")
                    .small()
                    .label(t("Apply"))
                    .on_click(cx.listener(move |view, _, _, cx| view.apply_mongo_query(id, cx))),
            )
    }

    fn apply_mongo_query(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id) else { return };
        let Content::Table(table) = &mut tab.content else {
            return;
        };
        let Some(browse) = &mut table.mongo else {
            return;
        };
        match MongoQuery::parse(
            &browse.filter.read(cx).value(),
            &browse.sort.read(cx).value(),
            browse.descending,
        ) {
            Ok(query) => {
                browse.applied = query;
                table.grid.offset = 0;
                table.grid.reset_rows();
                self.reload(id, cx);
            }
            Err(error) => {
                tab.error = Some(error);
                cx.notify();
            }
        }
    }

    pub(super) fn open_mongo_detail(
        &mut self,
        id: u64,
        row: usize,
        number: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.read_mongo_document(id, row, number, false, window, cx);
    }

    fn read_mongo_document(
        &mut self,
        id: u64,
        row: usize,
        number: usize,
        edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() || edit && !self.writable {
            return;
        }
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let Content::Table(table) = &tab.content else {
            return;
        };
        let (Some(browse), Some(relation), Some(fingerprint)) = (
            table.mongo.as_ref(),
            table.postgres_relation.clone(),
            table
                .page
                .as_ref()
                .and_then(|page| page.mongo_fingerprints.get(row))
                .cloned()
                .flatten(),
        ) else {
            self.error = Some("Document exceeds the detail size limit.");
            cx.notify();
            return;
        };
        let target = self
            .profiles
            .iter()
            .find(|profile| profile.id == tab.profile)
            .and_then(|profile| profile.postgres.clone());
        let (Some(target), Some(password), Some(runtime)) = (
            target,
            self.postgres_passwords.get(&tab.profile).cloned(),
            crate::pane::terminal_ai_runtime(),
        ) else {
            return;
        };
        let query = browse.applied.clone();
        let generation = tab.generation;
        let offset = table.grid.offset.saturating_add(row as u32);
        let collection = table.page.as_ref().and_then(|page| page.mongo_collection);
        let replacement = if edit {
            let Some(collection) = collection else { return };
            Some((
                collection,
                MongoReference {
                    offset,
                    fingerprint: fingerprint.clone(),
                    query: query.clone(),
                },
            ))
        } else {
            None
        };
        let mut job = PostgresJob(runtime.spawn(async move {
            postgres::mongo_detail(&target, &password, &relation, offset, &fingerprint, query).await
        }));
        let task = cx.spawn_in(window, async move |view, cx| {
            let result = (&mut job.0)
                .await
                .unwrap_or(Err("Unable to read the MongoDB document."));
            let _ = view.update_in(cx, |view, window, cx| {
                if view.active != Some(id)
                    || view.dialog.is_some()
                    || !view
                        .tabs
                        .iter()
                        .any(|tab| tab.id == id && tab.generation == generation)
                {
                    return;
                }
                match result {
                    Ok(text) => {
                        if let Some((collection, reference)) = replacement {
                            let input = source_input(text, window, cx);
                            input.focus_handle(cx).focus(window, cx);
                            view.show(
                                Dialog::MongoDocument(Form {
                                    tab: id,
                                    generation,
                                    collection,
                                    draft: Draft::Replace { reference, input },
                                }),
                                cx,
                            );
                            return;
                        }
                        view.dialog_focus.focus(window, cx);
                        view.show(
                            Dialog::Details {
                                tab: id,
                                number,
                                fields: vec![(t("Document").into(), Some(text))],
                            },
                            cx,
                        );
                    }
                    Err(error) => {
                        view.error = Some(error);
                        cx.notify();
                    }
                }
            });
        });
        if let Some(tab) = self.tab(id)
            && let Content::Table(table) = &mut tab.content
            && let Some(browse) = &mut table.mongo
        {
            browse.detail_load = Some(task);
        }
    }

    fn open_mongo_change(
        &mut self,
        id: u64,
        delete_row: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.writable || self.dialog.is_some() || self.busy {
            return;
        }
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let Content::Table(table) = &tab.content else {
            return;
        };
        let (Some(browse), Some(page)) = (table.mongo.as_ref(), table.page.as_ref()) else {
            return;
        };
        let Some(collection) = page.mongo_collection else {
            return;
        };
        let generation = tab.generation;
        let draft = match delete_row {
            Some(row) => {
                let Some(fingerprint) = page.mongo_fingerprints.get(row).cloned().flatten() else {
                    return;
                };
                Draft::Delete(MongoReference {
                    offset: table.grid.offset.saturating_add(row as u32),
                    fingerprint,
                    query: browse.applied.clone(),
                })
            }
            None => Draft::Insert {
                generated_id: postgres::new_mongo_document_id(),
                input: source_input("{\n  \n}".to_owned(), window, cx),
            },
        };
        self.dialog_focus.focus(window, cx);
        if let Draft::Insert { input, .. } = &draft {
            input.focus_handle(cx).focus(window, cx);
        }
        self.show(
            Dialog::MongoDocument(Form {
                tab: id,
                generation,
                collection,
                draft,
            }),
            cx,
        );
    }

    pub(super) fn submit_mongo_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.writable {
            return;
        }
        let Some(Dialog::MongoDocument(form)) = &self.dialog else {
            return;
        };
        let Some(tab) = self
            .tabs
            .iter()
            .find(|tab| tab.id == form.tab && tab.generation == form.generation)
        else {
            self.dialog_error =
                Some("The collection changed. Reopen the document before trying again.");
            cx.notify();
            return;
        };
        let Content::Table(table) = &tab.content else {
            return;
        };
        let target = self
            .profiles
            .iter()
            .find(|profile| profile.id == tab.profile)
            .and_then(|profile| profile.postgres.clone());
        let (Some(target), Some(password), Some(relation), Some(runtime)) = (
            target,
            self.postgres_passwords.get(&tab.profile).cloned(),
            table.postgres_relation.clone(),
            crate::pane::terminal_ai_runtime(),
        ) else {
            return;
        };
        let id = tab.id;
        let collection = form.collection;
        let change = form.change(cx);
        let mut job = PostgresJob(runtime.spawn(async move {
            postgres::change_mongo_document(&target, &password, &relation, collection, change).await
        }));
        self.busy = true;
        self.dialog_error = None;
        cx.spawn_in(window, async move |view, cx| {
            let result = (&mut job.0).await.unwrap_or(Err(
                "MongoDB did not confirm the change. Reload the collection before retrying.",
            ));
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                match result {
                    Ok(()) => {
                        view.close_dialog(window, cx);
                        view.toast("Changes applied", window, cx);
                        view.reload(id, cx);
                    }
                    Err(error) => view.dialog_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn mongo_document_actions(
        &self,
        id: u64,
        results: &super::result::View<'_>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let page = results.page?;
        if !self.writable || page.mongo_collection.is_none() {
            return None;
        }
        let chosen = results.chosen();
        let row = match chosen.as_slice() {
            [(row, _)] => Some(*row),
            [] => results.grid.active.map(|(row, _)| row),
            _ => None,
        };
        let mut actions = div().flex().gap(px(6.)).child(
            Button::new("mongodb-add-document")
                .small()
                .label(t("Add document"))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.open_mongo_change(id, None, window, cx)
                })),
        );
        if let Some(row) = row
            && page
                .mongo_fingerprints
                .get(row)
                .is_some_and(Option::is_some)
        {
            let number = results.offset as usize + row + 1;
            actions = actions
                .child(
                    Button::new("mongodb-edit-document")
                        .small()
                        .label(t("Edit document"))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.read_mongo_document(id, row, number, true, window, cx)
                        })),
                )
                .child(
                    Button::new("mongodb-delete-document")
                        .small()
                        .label(t("Delete document"))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.open_mongo_change(id, Some(row), window, cx)
                        })),
                );
        }
        Some(actions)
    }
}
