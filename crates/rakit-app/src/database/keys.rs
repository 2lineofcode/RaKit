//! Redis and Valkey key browser.

use super::PostgresJob;
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
};
use rakit_core::{
    database::postgres::{
        Target,
        key_value::{self, Collection},
    },
    i18n::t,
};
use std::sync::Arc;
use zeroize::Zeroizing;

enum Draft {
    Create {
        kind: Option<Collection>,
        key: Entity<InputState>,
        value: Entity<TextareaState>,
        ttl: Entity<InputState>,
    },
    Replace {
        kind: Option<Collection>,
        key: Vec<u8>,
        revision: String,
        value: Entity<TextareaState>,
    },
    Expiry {
        key: Vec<u8>,
        revision: String,
        ttl: Entity<InputState>,
    },
    Append {
        key: Vec<u8>,
        revision: String,
        fields: Vec<(Entity<InputState>, Entity<InputState>)>,
    },
    DeleteEntry {
        key: Vec<u8>,
        revision: String,
        id: String,
    },
    Delete {
        key: Vec<u8>,
        revision: String,
    },
}

pub(super) struct Browser {
    target: Target,
    password: Arc<Zeroizing<Vec<u8>>>,
    writable: bool,
    draft: Option<Draft>,
    saving: Option<Task<()>>,
    change_error: Option<&'static str>,
    search: Entity<InputState>,
    _events: Subscription,
    pattern: String,
    cursors: Vec<u64>,
    scan: Option<key_value::Scan>,
    selected: Option<Vec<u8>>,
    detail: Option<key_value::Detail>,
    loading: Option<Task<()>>,
    inspecting: Option<Task<()>>,
    scan_error: Option<&'static str>,
    detail_error: Option<&'static str>,
}

impl Browser {
    pub(super) fn new(
        target: Target,
        password: Arc<Zeroizing<Vec<u8>>>,
        writable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("Search keys")));
        let events = cx.subscribe(&search, |view, _, event, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                view.search(cx);
            }
        });
        let mut browser = Self {
            target,
            password,
            writable,
            draft: None,
            saving: None,
            change_error: None,
            search,
            _events: events,
            pattern: String::new(),
            cursors: vec![0],
            scan: None,
            selected: None,
            detail: None,
            loading: None,
            inspecting: None,
            scan_error: None,
            detail_error: None,
        };
        browser.reload(cx);
        browser
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        if self.draft.is_some() {
            return;
        }
        self.pattern = self.search.read(cx).value().to_string();
        self.cursors.truncate(1);
        self.reload(cx);
    }

    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        if self.draft.is_some() {
            return;
        }
        self.scan = None;
        self.selected = None;
        self.detail = None;
        self.inspecting = None;
        self.scan_error = None;
        self.detail_error = None;
        let Some(runtime) = crate::pane::terminal_ai_runtime() else {
            self.scan_error = Some("Unable to start the Redis worker.");
            cx.notify();
            return;
        };
        let target = self.target.clone();
        let password = self.password.clone();
        let cursor = self.cursors.last().copied().unwrap_or(0);
        let pattern = self.pattern.clone();
        let mut job = PostgresJob(runtime.spawn(async move {
            key_value::scan(&target, Some(&password), cursor, &pattern).await
        }));
        self.loading = Some(cx.spawn(async move |view, cx| {
            let result = (&mut job.0).await.unwrap_or(Err("Unable to scan keys."));
            let _ = view.update(cx, |view, cx| {
                match result {
                    Ok(scan) => view.scan = Some(scan),
                    Err(error) => view.scan_error = Some(error),
                }
                view.loading = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn inspect(&mut self, key: Vec<u8>, cx: &mut Context<Self>) {
        if self.draft.is_some() {
            return;
        }
        self.selected = Some(key.clone());
        self.detail = None;
        self.detail_error = None;
        let Some(runtime) = crate::pane::terminal_ai_runtime() else {
            self.detail_error = Some("Unable to start the Redis worker.");
            cx.notify();
            return;
        };
        let target = self.target.clone();
        let password = self.password.clone();
        let mut job = PostgresJob(
            runtime.spawn(async move { key_value::inspect(&target, Some(&password), &key).await }),
        );
        self.inspecting = Some(cx.spawn(async move |view, cx| {
            let result = (&mut job.0).await.unwrap_or(Err("Unable to read key."));
            let _ = view.update(cx, |view, cx| {
                match result {
                    Ok(detail) => view.detail = Some(detail),
                    Err(error) => view.detail_error = Some(error),
                }
                view.inspecting = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Browser {
    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.writable || self.draft.is_some() {
            return;
        }
        let key = cx.new(|cx| InputState::new(window, cx).placeholder(t("Key name")));
        key.focus_handle(cx).focus(window, cx);
        self.draft = Some(Draft::Create {
            kind: None,
            key,
            value: cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 12)),
            ttl: cx.new(|cx| InputState::new(window, cx).placeholder(t("No expiration"))),
        });
        self.change_error = None;
        cx.notify();
    }

    fn change_selected(&mut self, delete: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.writable || self.draft.is_some() {
            return;
        }
        let (Some(key), Some(detail)) = (self.selected.clone(), &self.detail) else {
            return;
        };
        let Some(revision) = detail.revision.clone() else {
            return;
        };
        self.draft = if delete {
            Some(Draft::Delete { key, revision })
        } else if let Some((kind, text)) = detail
            .string_value
            .as_ref()
            .map(|text| (None, text))
            .or_else(|| {
                detail
                    .collection_text
                    .as_ref()
                    .map(|(kind, text)| (Some(*kind), text))
            })
        {
            let value = cx.new(|cx| {
                let mut input = TextareaState::new(window, cx).auto_grow(4, 12);
                input.set_value(text.clone(), window, cx);
                input
            });
            value.focus_handle(cx).focus(window, cx);
            Some(Draft::Replace {
                kind,
                key,
                revision,
                value,
            })
        } else {
            return;
        };
        self.change_error = None;
        cx.notify();
    }

    fn expiry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.writable || self.draft.is_some() {
            return;
        }
        let (Some(key), Some(detail)) = (self.selected.clone(), self.detail.as_ref()) else {
            return;
        };
        let Some(revision) = detail.revision.clone() else {
            return;
        };
        let ttl = cx.new(|cx| InputState::new(window, cx).placeholder(t("No expiration")));
        if detail.ttl_ms >= 0 {
            let seconds = (detail.ttl_ms.saturating_add(999) / 1000).max(1);
            ttl.update(cx, |input, cx| {
                input.set_value(seconds.to_string(), window, cx)
            });
        }
        ttl.focus_handle(cx).focus(window, cx);
        self.draft = Some(Draft::Expiry { key, revision, ttl });
        self.change_error = None;
        cx.notify();
    }

    fn stream_entry(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.writable || self.draft.is_some() {
            return;
        }
        let (Some(key), Some(detail)) = (self.selected.clone(), self.detail.as_ref()) else {
            return;
        };
        let Some(revision) = detail.revision.clone() else {
            return;
        };
        if detail.kind != "stream" {
            return;
        }
        self.draft = Some(if let Some(id) = id {
            Draft::DeleteEntry { key, revision, id }
        } else {
            Draft::Append {
                key,
                revision,
                fields: vec![Self::stream_field(window, cx)],
            }
        });
        self.change_error = None;
        cx.notify();
    }

    fn stream_field(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, Entity<InputState>) {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(t("Field")));
        let value = cx.new(|cx| InputState::new(window, cx).placeholder(t("Value")));
        name.focus_handle(cx).focus(window, cx);
        (name, value)
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if !self.writable || self.saving.is_some() {
            return;
        }
        let ttl_seconds = match &self.draft {
            Some(Draft::Create { ttl, .. } | Draft::Expiry { ttl, .. }) => {
                let value = ttl.read(cx).value();
                if value.trim().is_empty() {
                    None
                } else if let Ok(seconds) = value.trim().parse::<u32>()
                    && (1..=i32::MAX as u32).contains(&seconds)
                {
                    Some(seconds)
                } else {
                    self.change_error = Some("Enter a positive expiration in seconds.");
                    cx.notify();
                    return;
                }
            }
            _ => None,
        };
        let request = match &self.draft {
            Some(Draft::Create {
                kind, key, value, ..
            }) => {
                let key = key.read(cx).value().as_bytes().to_vec();
                let value = value.read(cx).value().to_string();
                if key.is_empty() {
                    self.change_error = Some("Enter a key name.");
                    cx.notify();
                    return;
                }
                let change = match kind {
                    Some(kind) => key_value::Change::Collection {
                        kind: *kind,
                        revision: None,
                        json: value,
                        ttl_seconds,
                    },
                    None => key_value::Change::Create { value, ttl_seconds },
                };
                (key, change)
            }
            Some(Draft::Replace {
                kind,
                key,
                revision,
                value,
            }) => {
                let value = value.read(cx).value().to_string();
                let change = match kind {
                    Some(kind) => key_value::Change::Collection {
                        kind: *kind,
                        revision: Some(revision.clone()),
                        json: value,
                        ttl_seconds: None,
                    },
                    None => key_value::Change::Replace {
                        revision: revision.clone(),
                        value,
                    },
                };
                (key.clone(), change)
            }
            Some(Draft::Expiry { key, revision, .. }) => (
                key.clone(),
                key_value::Change::Expiry {
                    revision: revision.clone(),
                    ttl_seconds,
                },
            ),
            Some(Draft::Append {
                key,
                revision,
                fields,
            }) => (
                key.clone(),
                key_value::Change::Append {
                    revision: revision.clone(),
                    fields: fields
                        .iter()
                        .map(|(name, value)| {
                            (
                                name.read(cx).value().to_string(),
                                value.read(cx).value().to_string(),
                            )
                        })
                        .filter(|(name, value)| !name.is_empty() || !value.is_empty())
                        .collect(),
                },
            ),
            Some(Draft::DeleteEntry { key, revision, id }) => (
                key.clone(),
                key_value::Change::DeleteEntry {
                    revision: revision.clone(),
                    id: id.clone(),
                },
            ),
            Some(Draft::Delete { key, revision }) => (
                key.clone(),
                key_value::Change::Delete {
                    revision: revision.clone(),
                },
            ),
            None => return,
        };
        let Some(runtime) = crate::pane::terminal_ai_runtime() else {
            self.change_error = Some("Unable to start the Redis worker.");
            cx.notify();
            return;
        };
        let target = self.target.clone();
        let password = self.password.clone();
        let (key, change) = request;
        let selection = (!matches!(&change, key_value::Change::Delete { .. })).then(|| key.clone());
        let mut job =
            PostgresJob(runtime.spawn(async move {
                key_value::change(&target, Some(&password), &key, change).await
            }));
        self.change_error = None;
        self.saving = Some(cx.spawn(async move |view, cx| {
            let result = (&mut job.0).await.unwrap_or(Err(
                "Redis did not confirm the change. Reload the keys before retrying.",
            ));
            let _ = view.update(cx, |view, cx| {
                view.saving = None;
                match result {
                    Ok(()) => {
                        view.draft = None;
                        view.reload(cx);
                        if let Some(key) = selection {
                            view.inspect(key, cx);
                        }
                    }
                    Err(error) => view.change_error = Some(error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn value_label(kind: Option<Collection>) -> &'static str {
        match kind {
            None => "Value",
            Some(Collection::List | Collection::Set) => "JSON array of strings",
            Some(Collection::Hash | Collection::Stream) => "JSON array of field and value pairs",
            Some(Collection::SortedSet) => {
                "JSON array of member and score pairs, with scores as strings"
            }
        }
    }

    fn form(&self, cx: &mut Context<Self>) -> Option<Div> {
        let saving = self.saving.is_some();
        let mut form = div().flex().flex_col().gap(px(8.));
        let (title, submit) = match self.draft.as_ref()? {
            Draft::Create {
                kind,
                key,
                value,
                ttl,
            } => {
                let mut types = div().flex().flex_wrap().gap(px(6.));
                for (index, (choice, label)) in [
                    (None, "String"),
                    (Some(Collection::List), "List"),
                    (Some(Collection::Hash), "Hash"),
                    (Some(Collection::Set), "Set"),
                    (Some(Collection::SortedSet), "Sorted set"),
                    (Some(Collection::Stream), "Stream"),
                ]
                .into_iter()
                .enumerate()
                {
                    let button = Button::new(("redis-value-type", index))
                        .small()
                        .label(t(label))
                        .disabled(saving);
                    let button = if choice == *kind {
                        button.primary()
                    } else {
                        button
                    };
                    types = types.child(button.on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(Draft::Create { kind, .. }) = &mut view.draft {
                            *kind = choice;
                            view.change_error = None;
                            cx.notify();
                        }
                    })));
                }
                form = form
                    .child(types)
                    .child(t("Key name"))
                    .child(Input::new(key).disabled(saving))
                    .child(t(Self::value_label(*kind)))
                    .child(Textarea::new(value).disabled(saving))
                    .child(t("Expiration in seconds"))
                    .child(Input::new(ttl).disabled(saving));
                (
                    "Add key",
                    Button::new("redis-write").primary().label(t("Add key")),
                )
            }
            Draft::Replace { kind, value, .. } => {
                form = form
                    .child(t(Self::value_label(*kind)))
                    .child(Textarea::new(value).disabled(saving));
                (
                    "Edit key",
                    Button::new("redis-write").primary().label(t("Save")),
                )
            }
            Draft::Expiry { ttl, .. } => {
                form = form
                    .child(t("Expiration in seconds"))
                    .child(Input::new(ttl).disabled(saving));
                (
                    "Edit expiration",
                    Button::new("redis-write").primary().label(t("Save")),
                )
            }
            Draft::Append { fields, .. } => {
                for (name, value) in fields {
                    form = form.child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(div().flex_1().child(Input::new(name).disabled(saving)))
                            .child(div().flex_1().child(Input::new(value).disabled(saving))),
                    );
                }
                form = form.child(
                    Button::new("redis-stream-field")
                        .small()
                        .label(t("Add field"))
                        .disabled(saving || fields.len() >= 32)
                        .on_click(cx.listener(|view, _, window, cx| {
                            if let Some(Draft::Append { fields, .. }) = &mut view.draft
                                && fields.len() < 32
                            {
                                fields.push(Self::stream_field(window, cx));
                                cx.notify();
                            }
                        })),
                );
                (
                    "Append entry",
                    Button::new("redis-write")
                        .primary()
                        .label(t("Append entry")),
                )
            }
            Draft::DeleteEntry { id, .. } => {
                form = form.child(id.clone());
                (
                    "Delete entry",
                    Button::new("redis-write").danger().label(t("Delete entry")),
                )
            }
            Draft::Delete { key, .. } => {
                form = form.child(key_value::display(key, 4096));
                (
                    "Delete key",
                    Button::new("redis-write").danger().label(t("Delete key")),
                )
            }
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(t(title)))
                .child(form)
                .children(self.change_error.map(t))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(
                            Button::new("redis-cancel")
                                .small()
                                .label(t("Cancel"))
                                .disabled(saving)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.draft = None;
                                    view.change_error = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            submit
                                .small()
                                .disabled(saving)
                                .on_click(cx.listener(|view, _, _, cx| view.save(cx))),
                        ),
                ),
        )
    }
}

impl Render for Browser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = crate::prefs::Prefs::get(cx).theme;
        let editing = self.draft.is_some();
        let busy = self.loading.is_some() || editing;
        let next = if self.cursors.len() < 4096 {
            self.scan.as_ref().map_or(0, |scan| scan.next)
        } else {
            0
        };
        let button = |id, caption| Button::new(id).small().label(t(caption));
        let toolbar = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .p(px(8.))
            .child(
                div()
                    .w(px(200.))
                    .child(Input::new(&self.search).small().disabled(editing)),
            )
            .child(
                button("redis-search", "Search")
                    .on_click(cx.listener(|view, _, _, cx| view.search(cx))),
            )
            .child(
                button("redis-refresh", "Reload")
                    .on_click(cx.listener(|view, _, _, cx| view.reload(cx))),
            )
            .child(
                button("redis-prev", "Previous page")
                    .disabled(busy || self.cursors.len() <= 1)
                    .on_click(cx.listener(|view, _, _, cx| {
                        if view.cursors.len() > 1 {
                            view.cursors.pop();
                            view.reload(cx);
                        }
                    })),
            )
            .child(
                button("redis-next", "Next page")
                    .disabled(busy || next == 0)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if next != 0 {
                            view.cursors.push(next);
                            view.reload(cx);
                        }
                    })),
            );
        let toolbar = toolbar.when(self.writable, |toolbar| {
            toolbar.child(
                button("redis-create", "Add key")
                    .disabled(editing)
                    .on_click(cx.listener(|view, _, window, cx| view.create(window, cx))),
            )
        });
        let mut keys = div()
            .id("redis-keys")
            .w(relative(0.38))
            .min_w(px(164.))
            .h_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(rgb(theme.line))
            .p(px(6.));
        if let Some(scan) = &self.scan {
            if scan.keys.is_empty() {
                keys = keys.child(t("No keys on this page."));
            }
            for (index, key) in scan.keys.iter().enumerate() {
                let selected = self.selected.as_ref() == Some(key);
                let read = key.clone();
                keys = keys.child(
                    div()
                        .id(("redis-key", index))
                        .px(px(6.))
                        .py(px(3.))
                        .truncate()
                        .cursor_pointer()
                        .tab_index(0)
                        .when(selected, |row| row.bg(rgb(theme.accent_soft)))
                        .child(key_value::display(key, 160))
                        .on_click(
                            cx.listener(move |view, _, _, cx| view.inspect(read.clone(), cx)),
                        ),
                );
            }
            if scan.truncated {
                keys = keys.child(t("Some keys exceeded the display limit."));
            }
        } else if let Some(error) = self.scan_error {
            keys = keys.child(t(error));
        } else {
            keys = keys.child(t("Loading…"));
        }
        let mut detail = div()
            .id("redis-detail")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .p(px(12.));
        if let Some(key) = &self.selected {
            detail = detail.child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(key_value::display(key, 4096)),
            );
        }
        if let Some(value) = &self.detail {
            let ttl = match value.ttl_ms {
                -2 => t("Key no longer exists").to_owned(),
                -1 => t("No expiration").to_owned(),
                ms => format!("{ms} ms"),
            };
            detail = detail.child(
                div()
                    .text_color(rgb(theme.muted))
                    .child(format!("{} · {ttl}", value.kind)),
            );
            if self.writable && value.revision.is_some() {
                detail = detail.child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .py(px(6.))
                        .child(
                            button("redis-edit", "Edit key")
                                .disabled(
                                    editing
                                        || value.string_value.is_none()
                                            && value.collection_text.is_none(),
                                )
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.change_selected(false, window, cx)
                                })),
                        )
                        .child(
                            button("redis-expiry", "Edit expiration")
                                .disabled(editing)
                                .on_click(
                                    cx.listener(|view, _, window, cx| view.expiry(window, cx)),
                                ),
                        )
                        .when(value.kind == "stream", |actions| {
                            actions.child(
                                button("redis-append", "Append entry")
                                    .disabled(editing)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.stream_entry(None, window, cx)
                                    })),
                            )
                        })
                        .child(
                            button("redis-delete", "Delete key")
                                .disabled(editing)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.change_selected(true, window, cx)
                                })),
                        ),
                );
            }
            for (index, line) in value.lines.iter().enumerate() {
                let mut row = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .py(px(3.))
                    .child(div().min_w_0().font_family("Menlo").child(line.clone()));
                if self.writable
                    && value.revision.is_some()
                    && let Some(id) = value
                        .stream_ids
                        .get(index)
                        .filter(|id| !id.is_empty())
                        .cloned()
                {
                    row = row.child(
                        Button::new(("redis-entry-delete", index))
                            .small()
                            .label(t("Delete entry"))
                            .disabled(editing)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.stream_entry(Some(id.clone()), window, cx)
                            })),
                    );
                }
                detail = detail.child(row);
            }
        } else if let Some(error) = self.detail_error {
            detail = detail.child(t(error));
        } else if self.inspecting.is_some() {
            detail = detail.child(t("Loading…"));
        } else if self.selected.is_none() {
            detail = detail.child(t("Select a key"));
        }
        let detail = if let Some(form) = self.form(cx) {
            div()
                .id("redis-edit-form")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .p(px(12.))
                .child(form)
        } else {
            detail
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .text_size(ui_text(12.))
            .text_color(rgb(theme.text))
            .child(toolbar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .child(keys)
                    .child(detail),
            )
    }
}
