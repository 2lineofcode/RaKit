use super::{NotesView, document::Document, explorer};
use crate::ui;
use gpui::{prelude::*, *};
use rakit_core::{i18n::t, notes::Note, theme::Theme};
use std::collections::{HashMap, HashSet};

impl NotesView {
    fn path(&self, note: &Note) -> String {
        let mut path = explorer::folder_path(note.folder_id, &self.folders);
        path.push(note.title.clone());
        path.join("/")
    }

    pub(super) fn follow(&mut self, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        let id = self
            .notes
            .iter()
            .find(|note| {
                self.link_names
                    .get(&note.id)
                    .is_some_and(|name| name == title)
                    || title
                        .strip_prefix('/')
                        .is_some_and(|path| path == self.path(note))
            })
            .map(|note| note.id);
        if let Some(id) = id {
            self.open(Some(id), window, cx);
            self.focus(window, cx);
        } else {
            self.error = Some("No unique note matches this link.".into());
            cx.notify();
        }
    }

    pub(super) fn refresh_links(&mut self, cx: &mut Context<Self>) {
        self.backlinks.clear();
        self.indexing = None;
        self.link_page = 0;
        let mut counts = HashMap::new();
        for note in &self.notes {
            *counts.entry(&note.title).or_insert(0) += 1;
        }
        self.link_names = self
            .notes
            .iter()
            .map(|note| {
                let name = if counts[&note.title] > 1 {
                    format!("/{}", self.path(note))
                } else {
                    note.title.clone()
                };
                (note.id, name)
            })
            .collect();
        let mut titles: Vec<_> = self
            .link_names
            .values()
            .filter(|title| !title.contains(['[', ']']))
            .cloned()
            .collect();
        titles.sort();
        self.editor.update(cx, |editor, _| editor.titles = titles);
        let Some(note) = self.note() else { return };
        let name = self.link_names[&note.id].clone();
        let full = format!("/{}", self.path(note));
        let candidates = self
            .notes
            .iter()
            .filter(|n| n.id != note.id && n.body.contains("[["))
            .map(|n| (n.id, n.body.clone()))
            .collect::<Vec<_>>();
        if candidates.is_empty() {
            return;
        }
        let task = cx.background_spawn(async move {
            candidates
                .into_iter()
                .filter_map(|(id, body)| {
                    Document::parse(&body)
                        .wiki
                        .iter()
                        .any(|range| {
                            let target = body[range.start + 2..range.end - 2].trim();
                            target == name || target == full
                        })
                        .then_some(id)
                })
                .collect()
        });
        self.indexing = Some(cx.spawn(async move |view, cx| {
            let links = task.await;
            let _ = view.update(cx, |view, cx| {
                view.backlinks = links;
                cx.notify();
            });
        }));
    }

    pub(super) fn links(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let editor = self.editor.read(cx);
        enum Action<'a> {
            Follow(&'a str),
            Back(i64),
            Send(usize, &'a str),
        }
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for range in &editor.document.wiki {
            let target = editor.text()[range.start + 2..range.end - 2].trim();
            if seen.insert(target) {
                items.push(Action::Follow(target));
            }
        }
        items.extend(
            self.notes
                .iter()
                .filter(|note| self.backlinks.contains(&note.id))
                .map(|note| Action::Back(note.id)),
        );
        if self.reading {
            items.extend(
                editor
                    .document
                    .shells
                    .iter()
                    .enumerate()
                    .map(|(i, (_, command))| Action::Send(i, command)),
            );
        }
        if items.is_empty() {
            return None;
        }
        const PAGE: usize = 8;
        let mut row = div()
            .id("note-links")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .overflow_x_scroll();
        let pages = items.len().div_ceil(PAGE);
        let page = self.link_page.min(pages - 1);
        if pages > 1 {
            row = row.child(
                ui::button("wiki-next", format!("{} / {pages} →", page + 1), theme)
                    .tab_index(0)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.link_page = (page + 1) % pages;
                        cx.notify();
                    })),
            );
        }
        for (i, item) in items.into_iter().enumerate().skip(page * PAGE).take(PAGE) {
            let button = |label| ui::button(("note-link", i), label, theme).tab_index(0);
            row = row.child(match item {
                Action::Follow(target) => {
                    let target = target.to_owned();
                    button(format!("↗ {target}")).on_click(
                        cx.listener(move |view, _, window, cx| view.follow(&target, window, cx)),
                    )
                }
                Action::Back(id) => {
                    button(format!("{} · {}", t("Backlinks"), self.link_names[&id])).on_click(
                        cx.listener(move |view, _, window, cx| {
                            view.open(Some(id), window, cx);
                            view.focus(window, cx);
                        }),
                    )
                }
                Action::Send(index, command) => {
                    let command = command.to_owned();
                    button(format!("{} · {}", t("Send to terminal"), index + 1)).on_click(
                        cx.listener(move |_, _, _, cx| {
                            cx.emit(super::Event::Command(command.clone()))
                        }),
                    )
                }
            });
        }
        Some(row)
    }
}
