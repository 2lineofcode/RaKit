//! Document forms for Elasticsearch and OpenSearch.

use super::{Content, DatabaseView, PostgresJob, dialog::Dialog};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Disableable, Sizable,
    button::Button,
    input::{Input, InputState, Textarea, TextareaState},
};
use rakit_core::{
    database::postgres::{self, SearchChange, SearchDocument},
    i18n::t,
};

enum Action {
    Create {
        id: Entity<InputState>,
        routing: Entity<InputState>,
    },
    Replace(SearchDocument),
    Delete(SearchDocument),
}

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Create,
    Replace(usize),
    Delete(usize),
}

pub(super) struct Form {
    pub tab: u64,
    generation: u64,
    index: String,
    uuid: String,
    action: Action,
    source: Option<Entity<TextareaState>>,
}

impl Form {
    pub fn title(&self) -> &'static str {
        match self.action {
            Action::Create { .. } => "Add document",
            Action::Replace(_) => "Edit document",
            Action::Delete(_) => "Delete document",
        }
    }

    pub fn deleting(&self) -> bool {
        matches!(self.action, Action::Delete(_))
    }

    fn change(&self, cx: &App) -> Option<SearchChange> {
        let draft = || {
            self.source
                .as_ref()
                .map(|input| input.read(cx).value().to_string())
        };
        let optional = |input: &Entity<InputState>| {
            let value = input.read(cx).value();
            (!value.trim().is_empty()).then(|| value.to_string())
        };
        Some(match &self.action {
            Action::Create { id, routing } => SearchChange::Create {
                id: optional(id),
                routing: optional(routing),
                source: draft()?,
            },
            Action::Replace(document) => SearchChange::Replace {
                document: document.clone(),
                source: draft()?,
            },
            Action::Delete(document) => SearchChange::Delete(document.clone()),
        })
    }

    pub fn body(&self, busy: bool) -> Div {
        let mut form = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(self.index.clone());
        match &self.action {
            Action::Create { id, routing } => {
                form = form
                    .child(t("Document ID (optional)"))
                    .child(Input::new(id).small().disabled(busy))
                    .child(t("Routing (optional)"))
                    .child(Input::new(routing).small().disabled(busy));
            }
            Action::Replace(document) | Action::Delete(document) => {
                form = form.child(document.id.clone());
            }
        }
        if let Some(source) = &self.source {
            form = form
                .child(t("Document JSON"))
                .child(Textarea::new(source).disabled(busy));
        }
        form
    }
}

impl DatabaseView {
    pub(super) fn open_search_document(
        &mut self,
        id: u64,
        mode: Mode,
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
        let (Some(relation), Some(documents)) = (
            table.postgres_relation.as_ref(),
            table
                .page
                .as_ref()
                .and_then(|page| page.search_documents.as_ref()),
        ) else {
            return;
        };
        let index = relation.name.clone();
        let uuid = documents.uuid.clone();
        let generation = tab.generation;
        let (action, text) = match mode {
            Mode::Create => (
                Action::Create {
                    id: cx.new(|cx| InputState::new(window, cx)),
                    routing: cx.new(|cx| InputState::new(window, cx)),
                },
                Some("{\n  \n}".to_owned()),
            ),
            Mode::Replace(row) | Mode::Delete(row) => {
                let Some(document) = documents.rows.get(row).and_then(|row| row.clone()) else {
                    return;
                };
                if matches!(mode, Mode::Delete(_)) {
                    (Action::Delete(document), None)
                } else {
                    let Some(text) = document.source.clone() else {
                        return;
                    };
                    (Action::Replace(document), Some(text))
                }
            }
        };
        let source = text.map(|text| {
            cx.new(|cx| {
                let mut input = TextareaState::new(window, cx).auto_grow(5, 14);
                input.set_value(text, window, cx);
                input
            })
        });
        self.dialog_focus.focus(window, cx);
        if let Some(source) = &source {
            source.focus_handle(cx).focus(window, cx);
        }
        self.show(
            Dialog::SearchDocument(Form {
                tab: id,
                generation,
                index,
                uuid,
                action,
                source,
            }),
            cx,
        );
    }

    pub(super) fn submit_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.writable {
            return;
        }
        let Some(Dialog::SearchDocument(form)) = &self.dialog else {
            return;
        };
        let Some(tab) = self
            .tabs
            .iter()
            .find(|tab| tab.id == form.tab && tab.generation == form.generation)
        else {
            self.dialog_error =
                Some("The index data changed. Reopen the document before trying again.");
            cx.notify();
            return;
        };
        let target = self
            .profiles
            .iter()
            .find(|profile| profile.id == tab.profile)
            .and_then(|profile| profile.postgres.clone());
        let (Some(target), Some(password), Some(change), Some(runtime)) = (
            target,
            self.postgres_passwords.get(&tab.profile).cloned(),
            form.change(cx),
            crate::pane::terminal_ai_runtime(),
        ) else {
            self.dialog_error = Some("Unable to start the document change.");
            cx.notify();
            return;
        };
        let id = tab.id;
        let index = form.index.clone();
        let uuid = form.uuid.clone();
        let mut job = PostgresJob(runtime.spawn(async move {
            postgres::change_document(&target, &password, &index, &uuid, change).await
        }));
        self.busy = true;
        self.dialog_error = None;
        cx.spawn_in(window, async move |view, cx| {
            let result = (&mut job.0).await.unwrap_or(Err(
                "The search server did not confirm the change. Reload the index before retrying.",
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

    pub(super) fn document_actions(
        &self,
        id: u64,
        results: &super::result::View<'_>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let documents = results.page?.search_documents.as_ref()?;
        if !self.writable {
            return None;
        }
        let chosen = results.chosen();
        let row = match chosen.as_slice() {
            [(row, _)] => Some(*row),
            [] => results.grid.active.map(|(row, _)| row),
            _ => None,
        };
        let mut actions = div().flex().gap(px(6.)).child(
            Button::new("search-document-add")
                .small()
                .label(t("Add document"))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.open_search_document(id, Mode::Create, window, cx)
                })),
        );
        if let Some(row) = row
            && let Some(document) = documents.rows.get(row).and_then(Option::as_ref)
        {
            actions = actions
                .child(
                    Button::new("search-document-edit")
                        .small()
                        .label(t("Edit document"))
                        .disabled(document.source.is_none())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.open_search_document(id, Mode::Replace(row), window, cx)
                        })),
                )
                .child(
                    Button::new("search-document-delete")
                        .small()
                        .label(t("Delete document"))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.open_search_document(id, Mode::Delete(row), window, cx)
                        })),
                );
        }
        Some(actions)
    }
}
