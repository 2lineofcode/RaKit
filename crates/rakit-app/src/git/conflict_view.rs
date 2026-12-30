//! The merge conflict resolver of Git Changes: current and incoming beside an
//! editable result. All reading, checking and writing is in
//! `rakit_terminal::git::conflict`; this keeps the drafts and draws them.

mod actions;
mod controls;
mod editor;
mod keyboard;
mod panes;
mod render;

use super::{GitPanel, SessionTarget, Source};
use crate::icons::icon_button;
use crate::prefs::{Prefs, ui_text};
use crate::ui::{self, Enabled, HandleLine, resize_handle};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{
    Editor, EditorState, InputEditsEvent, RangeDecoration, RangeDecorationCollection,
    RangeDecorationStyle, Redo, Undo,
};
use lsp_types::Position;
use rakit_core::i18n::{t, tf};
use rakit_core::theme::Theme;
use rakit_terminal::git::{
    self,
    conflict::{self, Conflict, Form, Kind, Operation, Pick, Version, Why},
    conflict_text::{Choice, Document, Region, Status, has_markers},
};
use std::{ops::Range, sync::Arc};

/// Below either size the versions and the result take turns in one editor.
const NARROW: Pixels = px(640.);
const SHORT: Pixels = px(700.);

fn compact_layout(available: Size<Pixels>) -> bool {
    available.width < NARROW || available.height < SHORT
}

/// Below this the line that names both sides is dropped.
const TIGHT: Pixels = px(500.);
const RESULT: usize = 3;

/// One conflicted file that was opened. Kept while the dialog lives, so a draft
/// survives switching files, tabs and refreshes.
pub(super) struct Resolver {
    /// The pane directory and file it was opened for.
    pub(super) key: (String, String),
    pub(super) conflict: Arc<Conflict>,
    document: Document,
    /// The text that matches the file on disk, or the one `load` offered.
    saved: String,
    /// The editors of base, current, incoming and the result.
    editors: [Option<Entity<EditorState>>; 4],
    marks: [Option<RangeDecorationCollection>; 4],
    /// Where each conflict sits in base, current and incoming.
    places: [Vec<Option<Range<usize>>>; 3],
    current: usize,
    compare: bool,
    show_base: bool,
    /// The editor on show when there is room for one.
    tab: usize,
    /// Height of the versions above the result, once dragged.
    split: Option<Pixels>,
    /// The repository moved on while there were unsaved edits.
    pub(super) stale: bool,
    /// Why the last write did not finish.
    failure: Option<String>,
    _edits: Option<Subscription>,
}

impl Resolver {
    pub(super) fn dirty(&self) -> bool {
        self.conflict.form == Form::Text && self.document.text != self.saved
    }
}

/// Where each conflict's side sits in that whole version, found by its text and
/// the line before it. A section that cannot be placed is not highlighted.
fn places(
    version: &str,
    result: &str,
    regions: &[Region],
    side: usize,
) -> Vec<Option<Range<usize>>> {
    let mut from = 0;
    let mut previous = 0;
    regions
        .iter()
        .map(|region| {
            let block = &region.block;
            let section = match side {
                0 => block.base.as_deref().unwrap_or_default(),
                1 => &block.ours,
                _ => &block.theirs,
            };
            let between = result.get(previous..region.range.start)?;
            previous = region.range.end;
            let anchor = between
                .split_inclusive('\n')
                .next_back()
                .unwrap_or_default();
            let rest = version.get(from..)?;
            let start = match rest.find(&format!("{anchor}{section}")) {
                Some(at) => from + at + anchor.len(),
                None if !section.is_empty() => from + rest.find(section)?,
                None => return None,
            };
            from = start + section.len();
            Some(start..from)
        })
        .collect()
}

impl GitPanel {
    fn resolver_key(&self) -> Option<(String, String)> {
        let Some(super::Opened {
            source: Source::Change { path, group },
            ..
        }) = &self.opened
        else {
            return None;
        };
        // Drafts are local files; an SSH pane may share the folder's name.
        if self.target.is_remote() {
            return None;
        }
        let cwd = self.target.cwd()?;
        (group == "conflicts").then(|| (cwd.to_owned(), path.clone()))
    }

    /// The resolver of the file on show.
    pub(super) fn resolver(&self) -> Option<&Resolver> {
        let key = self.resolver_key()?;
        self.resolvers.iter().find(|resolver| resolver.key == key)
    }

    fn resolver_mut(&mut self) -> Option<&mut Resolver> {
        let key = self.resolver_key()?;
        self.resolvers
            .iter_mut()
            .find(|resolver| resolver.key == key)
    }

    /// The draft on show, when it has edits of its own.
    pub(super) fn stranded_draft(&mut self) -> Option<&mut Resolver> {
        self.resolver_mut().filter(|resolver| resolver.dirty())
    }

    pub(crate) fn has_unsaved_resolution(&self) -> bool {
        self.resolvers.iter().any(Resolver::dirty)
    }

    /// Show a conflicted file: read it, or check that the kept one still holds.
    pub(super) fn open_conflict(&mut self, path: String, cx: &mut Context<Self>) {
        self.opened = Some(super::Opened {
            source: Source::Change {
                path: path.clone(),
                group: "conflicts".into(),
            },
            files: Vec::new(),
        });
        if matches!(self.target, SessionTarget::Remote(_)) {
            self.loading = false;
            self.error =
                Some(t("Resolving conflicts is available for local repositories only.").to_owned());
            cx.notify();
            return;
        }
        let kept = self.resolver().map(|resolver| resolver.conflict.clone());
        let file = path.clone();
        self.read(
            cx,
            move |repo, stop| {
                let git::Repository::Local(cwd) = repo else {
                    return Err("Select a local repository.".into());
                };
                if let Some(kept) = &kept
                    && conflict::verify(kept, stop).is_ok()
                {
                    return Ok(None);
                }
                conflict::load(cwd, &file, stop)
                    .map(Some)
                    .map_err(|error| rakit_core::i18n::translate(&error))
            },
            |panel, loaded, cx| {
                let Some(loaded) = loaded else {
                    if let Some(resolver) = panel.resolver_mut() {
                        resolver.stale = false;
                    }
                    panel.show_compare(cx);
                    return;
                };
                match panel.resolver_mut() {
                    // Never replace edits the user has not saved.
                    Some(resolver) if resolver.dirty() => resolver.stale = true,
                    _ => panel.install_resolver(loaded, cx),
                }
            },
        );
    }

    fn install_resolver(&mut self, loaded: Conflict, cx: &mut Context<Self>) {
        let Some(key) = self.resolver_key() else {
            return;
        };
        let previous = self
            .resolvers
            .iter()
            .position(|resolver| resolver.key == key)
            .map(|at| self.resolvers.remove(at));
        let document = loaded.result.clone();
        // Editors need the window; it is free again after this update.
        let window = self.window;
        let mut resolver = Resolver {
            key,
            saved: document.text.clone(),
            document,
            conflict: Arc::new(loaded),
            editors: Default::default(),
            marks: Default::default(),
            places: Default::default(),
            current: 0,
            compare: false,
            show_base: false,
            tab: RESULT,
            split: None,
            stale: false,
            failure: None,
            _edits: None,
        };
        if let Some(previous) = previous {
            resolver.failure = previous.failure;
            resolver.compare = previous.compare;
            resolver.show_base = previous.show_base;
            resolver.split = previous.split;
        }
        let conflict = &resolver.conflict;
        let blocks = conflict.rebuilt.as_ref().unwrap_or(&conflict.result);
        for side in 0..3 {
            if let Version::Text(text) = &conflict.versions[side] {
                resolver.places[side] = places(text, &blocks.text, &blocks.regions, side);
            }
        }
        let key = resolver.key.clone();
        self.resolvers.push(resolver);
        cx.spawn(async move |this, cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |panel, cx| panel.build_editors(&key, window, cx));
            });
        })
        .detach();
    }

    pub(super) fn resize_conflict(&mut self, y: Pixels, cx: &mut Context<Self>) {
        if let (Some(offset), Some(resolver)) = (self.conflict_resizing, self.resolver_mut()) {
            resolver.split = Some(y - offset);
            cx.notify();
        }
    }
}

fn note(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .flex_none()
        .px(px(12.))
        .py(px(4.))
        .text_size(ui_text(11.))
        .text_color(rgb(color))
        .child(text.into())
}

fn bar() -> Div {
    div()
        .flex_none()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .px(px(8.))
        .py(px(4.))
}

#[cfg(test)]
#[path = "conflict_tests.rs"]
mod tests;
