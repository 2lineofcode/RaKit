//! The merge conflict resolver of Git Changes: current and incoming beside an
//! editable result. All reading, checking and writing is in
//! `rakit_terminal::git::conflict`; this keeps the drafts and draws them.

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

/// The `Position` of a byte offset, for moving the cursor there.
fn position(text: &str, offset: usize) -> Position {
    let before = text.get(..offset).unwrap_or(text);
    Position::new(before.matches('\n').count() as u32, 0)
}

fn operation_text(sides: &conflict::Sides) -> (&'static str, String, String) {
    let (current, incoming) = (sides.current.as_str(), sides.incoming.as_str());
    match sides.operation {
        Operation::Merge => (
            t("Merge"),
            tf("Current branch: {0}", &[current]),
            tf("Being merged: {0}", &[incoming]),
        ),
        Operation::Rebase => (
            t("Rebase"),
            tf("New base: {0}", &[current]),
            tf("Your commit being replayed: {0}", &[incoming]),
        ),
        Operation::CherryPick => (
            t("Cherry-pick"),
            tf("Current branch: {0}", &[current]),
            tf("Commit being picked: {0}", &[incoming]),
        ),
        Operation::Revert => (
            t("Revert"),
            tf("Current branch: {0}", &[current]),
            tf("Undoing commit: {0}", &[incoming]),
        ),
        Operation::Other => (
            t("Stash or manual merge"),
            tf("Current branch: {0}", &[current]),
            t("Changes being applied").to_owned(),
        ),
    }
}

fn kind_text(kind: Kind) -> &'static str {
    t(match kind {
        Kind::BothModified => "Changed on both sides",
        Kind::BothAdded => "Added on both sides",
        Kind::DeletedByCurrent => "Deleted in Current, changed in Incoming",
        Kind::DeletedByIncoming => "Changed in Current, deleted in Incoming",
        Kind::BothDeleted => "Deleted on both sides",
        Kind::AddedByCurrent => "Added only in Current",
        Kind::AddedByIncoming => "Added only in Incoming",
    })
}

fn version_note(version: &Version) -> &'static str {
    t(match version {
        Version::Missing => "This side has no file.",
        Version::Text(_) => "",
        Version::Binary => "Binary or non-UTF-8 content.",
        Version::TooLarge => "Too large to show.",
        Version::Link => "Symbolic link.",
        Version::Submodule => "Submodule.",
    })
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

    fn build_editors(
        &mut self,
        key: &(String, String),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.resolvers.iter().position(|r| r.key == *key) else {
            return;
        };
        let name = key.1.rsplit('/').next().unwrap_or(&key.1);
        let language = crate::preview::language(name);
        let conflict = self.resolvers[index].conflict.clone();
        let mut editor = |text: &str, cx: &mut Context<Self>| {
            let editor = cx.new(|cx| {
                EditorState::new(window, cx)
                    .language(language)
                    .line_number(true)
                    .soft_wrap(false)
                    .cursor_surrounding_lines(Some(4))
                    .searchable(true)
            });
            editor.update(cx, |editor, cx| {
                editor.set_value(text.to_owned(), window, cx)
            });
            let marks = editor.update(cx, |editor, cx| {
                editor.create_range_decorations_collection(Vec::new(), cx)
            });
            (editor, marks)
        };
        let mut editors: [Option<Entity<EditorState>>; 4] = Default::default();
        let mut marks: [Option<RangeDecorationCollection>; 4] = Default::default();
        for side in 0..3 {
            if let Version::Text(text) = &conflict.versions[side] {
                let (state, collection) = editor(text, cx);
                (editors[side], marks[side]) = (Some(state), Some(collection));
            }
        }
        let mut edits = None;
        if conflict.form == Form::Text {
            let (state, collection) = editor(&self.resolvers[index].document.text, cx);
            let owner = key.clone();
            edits = Some(cx.subscribe(&state, move |panel, editor, event, cx| {
                panel.result_edited(&owner, &editor, event, cx)
            }));
            (editors[RESULT], marks[RESULT]) = (Some(state), Some(collection));
        }
        let resolver = &mut self.resolvers[index];
        resolver.editors = editors;
        resolver.marks = marks;
        resolver._edits = edits;
        self.show_compare(cx);
        self.go_to_conflict(0, window, cx);
    }

    /// Keep the conflicts in step with typing, undo and redo.
    fn result_edited(
        &mut self,
        key: &(String, String),
        editor: &Entity<EditorState>,
        event: &InputEditsEvent,
        cx: &mut Context<Self>,
    ) {
        let theme = Prefs::get(cx).theme;
        let value = editor.read(cx).value();
        let Some(resolver) = self.resolvers.iter_mut().find(|r| r.key == *key) else {
            return;
        };
        let document = &mut resolver.document;
        // Accept and Reset already changed the document.
        if document.text != *value {
            for (edit, after) in event.edits() {
                let new = after.slice(edit.start_byte..edit.new_end_byte).to_string();
                if !document.edit(edit.start_byte, edit.old_end_byte, &new) {
                    break;
                }
            }
            if document.text != *value {
                let regions = git::conflict_text::marked(&value).unwrap_or_default();
                document.load(&Document::new(value.to_string(), regions));
            }
        }
        resolver.mark(theme, cx);
        cx.notify();
    }

    /// Show current against incoming in the diff viewer, when that tab is open.
    fn show_compare(&mut self, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver() else {
            return;
        };
        if !resolver.compare {
            cx.notify();
            return;
        }
        let conflict = resolver.conflict.clone();
        self.read(
            cx,
            move |_, stop| conflict::compare(&conflict, stop),
            |panel, text: String, cx| {
                panel.show_diff(&text, cx);
                // The comparison already holds both files whole.
                panel.whole = true;
                let rows = panel.rows.as_ref().as_deref().unwrap_or_default();
                panel.diff = Arc::new(super::diff_view::Doc::new(rows, true));
            },
        );
    }

    fn go_to_conflict(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let theme = Prefs::get(cx).theme;
        let focus = self.focus.clone();
        let Some(resolver) = self.resolver_mut() else {
            return;
        };
        let count = resolver.document.regions.len();
        resolver.current = index.min(count.saturating_sub(1));
        let current = resolver.current;
        resolver.mark(theme, cx);
        for side in 0..3 {
            if let (Some(editor), Some(Some(place)), Version::Text(text)) = (
                &resolver.editors[side],
                resolver.places[side].get(current),
                &resolver.conflict.versions[side],
            ) {
                let at = position(text, place.start);
                editor.update(cx, |editor, cx| editor.set_cursor_position(at, window, cx));
            }
        }
        // The result goes last, so it keeps the focus.
        match (
            &resolver.editors[RESULT],
            resolver.document.regions.get(current),
        ) {
            (Some(editor), Some(region)) => {
                let at = position(&resolver.document.text, region.range.start);
                editor.update(cx, |editor, cx| editor.set_cursor_position(at, window, cx));
            }
            _ => focus.focus(window, cx),
        }
        cx.notify();
    }

    fn step_conflict(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver() else {
            return;
        };
        let count = resolver.document.regions.len();
        if count == 0 {
            return;
        }
        let step = if forward { 1 } else { count - 1 };
        self.go_to_conflict((resolver.current + step) % count, window, cx);
    }

    /// Put `new` in place of the current conflict, as one undo step.
    fn change_region(&mut self, new: Option<Choice>, window: &mut Window, cx: &mut Context<Self>) {
        let theme = Prefs::get(cx).theme;
        let busy = self.busy;
        let Some(resolver) = self.resolver_mut() else {
            return;
        };
        let current = resolver.current;
        let (Some(editor), Some(region), false) = (
            resolver.editors[RESULT].clone(),
            resolver.document.regions.get(current),
            busy,
        ) else {
            return;
        };
        let new = match new {
            Some(choice) => region.block.replacement(choice),
            None => region.block.text.clone(),
        };
        let Some(old) = resolver.document.replace(current, &new) else {
            return;
        };
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![(old, false)], cx);
            editor.replace(new, window, cx);
            editor.focus(window, cx);
        });
        resolver.mark(theme, cx);
        cx.notify();
    }

    /// Replace the edited file's text with the merge of the three versions.
    fn start_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver_mut() else {
            return;
        };
        let (Some(editor), Some(rebuilt)) = (
            resolver.editors[RESULT].clone(),
            resolver.conflict.rebuilt.clone(),
        ) else {
            return;
        };
        let length = resolver.document.text.len();
        resolver.document.load(&rebuilt);
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![(0..length, false)], cx);
            editor.replace(rebuilt.text.clone(), window, cx);
        });
        self.go_to_conflict(0, window, cx);
    }

    fn history(&mut self, undo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.resolver().and_then(|r| r.editors[RESULT].clone()) else {
            return;
        };
        editor.focus_handle(cx).focus(window, cx);
        let action: Box<dyn Action> = if undo { Box::new(Undo) } else { Box::new(Redo) };
        // The editor takes the action once it holds the focus.
        window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
    }

    /// Write the result, and stage it when `resolve` is set.
    fn write_result(&mut self, resolve: bool, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver() else {
            return;
        };
        let Some(editor) = &resolver.editors[RESULT] else {
            return;
        };
        if resolver.stale || self.busy {
            return;
        }
        let text = editor.read(cx).value().to_string();
        let (key, mut conflict) = (resolver.key.clone(), (*resolver.conflict).clone());
        self.write_then(
            cx,
            move |_, stop| {
                let saved = conflict::save(&mut conflict, &text, stop);
                let done = saved.and_then(|()| {
                    if resolve {
                        conflict::stage(&conflict, stop)
                    } else {
                        Ok(())
                    }
                });
                // Whatever reached the disk is in `conflict`, even after a failure.
                Ok((conflict, Some(text), done))
            },
            move |panel, (conflict, text, done), _| {
                panel.written(key, conflict, resolve, text, done)
            },
        );
    }

    /// Forget a resolved file; else keep the draft and the file on show.
    fn written(
        &mut self,
        key: (String, String),
        conflict: Conflict,
        resolving: bool,
        text: Option<String>,
        done: Result<(), String>,
    ) {
        let Some(at) = self.resolvers.iter().position(|r| r.key == key) else {
            return;
        };
        if resolving && done.is_ok() {
            self.resolvers.remove(at);
            self.notice = Some(tf(
                "Marked {0} as resolved. Nothing was committed or continued.",
                &[&key.1],
            ));
            return;
        }
        let resolver = &mut self.resolvers[at];
        // A save can succeed even when staging fails afterwards.
        let wrote = done.is_ok() || conflict.working != resolver.conflict.working;
        if wrote && let Some(text) = text {
            resolver.saved = text;
        }
        resolver.failure = done.err();
        resolver.conflict = Arc::new(conflict);
        resolver.stale = false;
        // The refresh that follows a write reads it again.
        self.opened = Some(super::Opened {
            source: Source::Change {
                path: key.1,
                group: "conflicts".into(),
            },
            files: Vec::new(),
        });
    }

    fn ask_resolve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver() else {
            return;
        };
        let Some(editor) = &resolver.editors[RESULT] else {
            return;
        };
        if resolver.stale || self.busy || resolver.document.unresolved() > 0 {
            return;
        }
        let mut detail = tf(
            "Save the result and stage {0}? Nothing is committed or continued.",
            &[&resolver.conflict.path],
        );
        if has_markers(&editor.read(cx).value()) {
            detail.push_str("\n\n");
            detail.push_str(t(
                "The result still has lines that look like conflict markers.",
            ));
        }
        self.confirm(t("Mark as Resolved"), &detail, window, cx, |panel, cx| {
            panel.write_result(true, cx)
        });
    }

    fn ask_take(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver() else {
            return;
        };
        if resolver.stale || self.busy {
            return;
        }
        let path = &resolver.conflict.path;
        let mut detail = match pick {
            Pick::Current => tf(
                "Replace {0} with the Current version and stage it?",
                &[path],
            ),
            Pick::Incoming => tf(
                "Replace {0} with the Incoming version and stage it?",
                &[path],
            ),
            Pick::Working => tf("Stage {0} as it is on disk?", &[path]),
            Pick::Delete => tf("Delete {0} and stage the deletion?", &[path]),
        };
        if pick == Pick::Working
            && resolver
                .conflict
                .working
                .as_deref()
                .is_some_and(has_markers)
        {
            detail.push_str("\n\n");
            detail.push_str(t(
                "The file still has lines that look like conflict markers.",
            ));
        }
        if pick != Pick::Working && resolver.conflict.working_is_unique() {
            detail.push_str("\n\n");
            detail.push_str(t(
                "The file on disk differs from both versions. Its content will be lost.",
            ));
        }
        self.confirm(t("Resolve file?"), &detail, window, cx, move |panel, cx| {
            panel.take(pick, cx)
        });
    }

    fn take(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver() else {
            return;
        };
        let (key, mut conflict) = (resolver.key.clone(), (*resolver.conflict).clone());
        self.write_then(
            cx,
            move |_, stop| {
                let done = conflict::take(&mut conflict, pick, stop);
                Ok((conflict, done))
            },
            move |panel, (conflict, done), _| panel.written(key, conflict, true, None, done),
        );
    }

    /// Read the file again, dropping the draft after asking.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver() else {
            return;
        };
        let (key, dirty) = (resolver.key.clone(), resolver.dirty());
        let again = move |panel: &mut Self, cx: &mut Context<Self>| {
            panel.resolvers.retain(|resolver| resolver.key != key);
            panel.open_conflict(key.1.clone(), cx);
        };
        if dirty {
            self.confirm(
                t("Discard unsaved edits?"),
                t("The result is read again from the file and the index."),
                window,
                cx,
                again,
            );
        } else {
            again(self, cx);
        }
    }

    /// Keys of the resolver. Returns whether it took the key.
    pub(super) fn resolver_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ask.is_some() || self.tab != super::Tab::Changes {
            return false;
        }
        // Not while typing a commit message or in another field of the dialog.
        let typing = self.message.focus_handle(cx).is_focused(window)
            || self.search.focus_handle(cx).is_focused(window);
        if self.resolver().is_none() || typing {
            return false;
        }
        let key = &event.keystroke;
        let alt = key.modifiers.alt && !key.modifiers.control && !key.modifiers.platform;
        let secondary = key.modifiers.secondary(cx) && !key.modifiers.alt && !key.modifiers.shift;
        let choose = key.modifiers.secondary(cx) && key.modifiers.alt && !key.modifiers.shift;
        match key.key.as_str() {
            "up" if alt => self.step_conflict(false, window, cx),
            "down" if alt => self.step_conflict(true, window, cx),
            "1" if choose => self.change_region(Some(Choice::Ours), window, cx),
            "2" if choose => self.change_region(Some(Choice::Theirs), window, cx),
            "3" if choose => self.change_region(Some(Choice::Both), window, cx),
            "0" if choose => self.change_region(None, window, cx),
            "s" if secondary => self.write_result(false, cx),
            "enter" if secondary => self.ask_resolve(window, cx),
            _ => return false,
        }
        true
    }

    fn editor_focused(&self, window: &Window, cx: &App) -> bool {
        self.resolver().is_some_and(|resolver| {
            resolver
                .editors
                .iter()
                .flatten()
                .any(|editor| editor.focus_handle(cx).is_focused(window))
        })
    }

    /// Whether Escape should only leave the editor, not close the dialog.
    pub(super) fn leave_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let inside = self.editor_focused(window, cx);
        if inside {
            self.focus.focus(window, cx);
            cx.notify();
        }
        inside
    }
}

impl Resolver {
    /// Color every conflict, the current one stronger.
    fn mark(&self, theme: Theme, cx: &mut App) {
        let fill = |range: Range<usize>, color: u32, current: bool| {
            let alpha = if current { 0x40 } else { 0x1c };
            RangeDecoration::new(range)
                .with_style(RangeDecorationStyle::Fill)
                .with_color(rgba((color << 8) | alpha).into())
        };
        for side in 0..3 {
            let color = [theme.muted, theme.accent, theme.success][side];
            if let Some(marks) = &self.marks[side] {
                let ranges = self.places[side]
                    .iter()
                    .enumerate()
                    .filter_map(|(index, place)| {
                        Some(fill(place.clone()?, color, index == self.current))
                    })
                    .collect();
                marks.set(ranges, cx);
            }
        }
        if let Some(marks) = &self.marks[RESULT] {
            let ranges = self
                .document
                .regions
                .iter()
                .enumerate()
                .map(|(index, region)| {
                    let color = match self.document.status(index) {
                        Some(Status::Unresolved) => theme.warning,
                        _ => theme.success,
                    };
                    fill(region.range.clone(), color, index == self.current)
                })
                .collect();
            marks.set(ranges, cx);
        }
    }
}

// --- Drawing ------------------------------------------------------------------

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

/// The hover text of an action, with its key when it has one.
fn action_hint(id: &str, hint: &'static str) -> String {
    // Alt with a digit alone opens the app's pages, so these add Ctrl or ⌘.
    let key = match id {
        "accept-current" => Some("1"),
        "accept-incoming" => Some("2"),
        "accept-both" => Some("3"),
        "reset-conflict" => Some("0"),
        _ => None,
    };
    let chord = match key {
        Some(key) if cfg!(target_os = "macos") => format!(" (⌥⌘{key})"),
        Some(key) => format!(" (Ctrl+Alt+{key})"),
        None => String::new(),
    };
    format!("{}{chord}", t(hint))
}

impl GitPanel {
    /// An action on the result itself, drawn as an icon where room is short.
    #[allow(clippy::too_many_arguments)]
    fn edit_button(
        &self,
        compact: bool,
        id: &'static str,
        glyph: &'static str,
        label: &'static str,
        hint: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        if !compact {
            return self.action_button(id, label, hint, enabled, cx, run);
        }
        icon_button(id, glyph, action_hint(id, hint), Prefs::get(cx).theme)
            .size(px(ui::COMPACT_HEIGHT))
            .debug_selector(move || id.to_owned())
            .tab_index(0)
            .enabled(enabled)
            .when(enabled, |button| {
                button.on_click(cx.listener(move |panel, _, window, cx| run(panel, window, cx)))
            })
    }

    fn action_button(
        &self,
        id: &'static str,
        label: &'static str,
        hint: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let hint = action_hint(id, hint);
        ui::button(id, t(label), Prefs::get(cx).theme)
            .flex_none()
            .tooltip(move |window, cx| ui::tooltip(hint.clone()).build(window, cx))
            .debug_selector(move || id.to_owned())
            .tab_index(0)
            .enabled(enabled)
            .when(enabled, |button| {
                button.on_click(cx.listener(move |panel, _, window, cx| run(panel, window, cx)))
            })
    }

    fn version_pane(
        &self,
        resolver: &Resolver,
        side: usize,
        sides: &(&'static str, String, String),
        theme: Theme,
    ) -> Div {
        let title = [t("Base"), t("Current (Ours)"), t("Incoming (Theirs)")][side];
        let detail = match side {
            0 => String::new(),
            1 => sides.1.clone(),
            _ => sides.2.clone(),
        };
        let selector = ["conflict-base", "conflict-current", "conflict-incoming"][side];
        let body = match &resolver.editors[side] {
            Some(editor) => Editor::new(editor)
                .appearance(false)
                .bordered(false)
                .readonly(true)
                .h(relative(1.))
                .aria_label(title)
                .into_any_element(),
            None => note(version_note(&resolver.conflict.versions[side]), theme.muted)
                .into_any_element(),
        };
        div()
            .debug_selector(move || selector.to_owned())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(10.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .text_size(ui_text(11.))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.heading))
                            .child(title),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme.muted))
                            .child(detail),
                    ),
            )
            .child(div().flex_1().min_h_0().child(body))
    }

    fn result_pane(&self, resolver: &Resolver, theme: Theme, titled: bool) -> Div {
        let body = match &resolver.editors[RESULT] {
            Some(editor) => Editor::new(editor)
                .appearance(false)
                .bordered(false)
                .readonly(self.busy)
                .h(relative(1.))
                .aria_label(t("Result"))
                .into_any_element(),
            None => note(t("Loading…"), theme.muted).into_any_element(),
        };
        div()
            .debug_selector(|| "conflict-result".into())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(titled, |pane| {
                pane.child(
                    div()
                        .flex_none()
                        .px(px(10.))
                        .py(px(4.))
                        .border_b_1()
                        .border_color(rgb(theme.line))
                        .text_size(ui_text(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.heading))
                        .child(t("Result")),
                )
            })
            .child(div().flex_1().min_h_0().child(body))
    }

    /// The right side of Changes while a conflicted file is open.
    pub(super) fn conflict_view(
        &mut self,
        width: Pixels,
        theme: Theme,
        family: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let column = div().flex_1().min_w_0().min_h_0().flex().flex_col();
        let compare = self.resolver().is_some_and(|resolver| resolver.compare);
        let diff = compare.then(|| self.diff_body(width, theme, family.clone(), window, cx));
        let Some(resolver) = self.resolver() else {
            let waiting = if self.loading {
                t("Loading…")
            } else {
                t("This conflict cannot be shown.")
            };
            return column.child(note(waiting, theme.muted));
        };
        let conflict = resolver.conflict.clone();
        let sides = operation_text(&conflict.sides);
        let total = resolver.document.regions.len();
        let left = resolver.document.unresolved();
        let text = conflict.form == Form::Text;
        let ready = !self.busy && !resolver.stale;
        let editing = ready && text && resolver.editors[RESULT].is_some();
        let detached = resolver
            .document
            .regions
            .get(resolver.current)
            .is_some_and(|region| region.detached);
        let choosing = editing && total > 0 && !detached;
        let compact = width < NARROW || window.viewport_size().height < SHORT;
        let current = resolver.current;

        let unreadable = total == 0
            && resolver.editors[RESULT]
                .as_ref()
                .is_some_and(|editor| has_markers(&editor.read(cx).value()));
        let counter = if unreadable {
            t("The result still has lines that look like conflict markers.").to_owned()
        } else if total == 0 {
            t("No marked conflicts").to_owned()
        } else {
            tf(
                "Conflict {0} of {1} · {2} unresolved",
                &[
                    &(current + 1).to_string(),
                    &total.to_string(),
                    &left.to_string(),
                ],
            )
        };
        let small = |id: &'static str, glyph, label: &'static str| {
            icon_button(id, glyph, label, theme)
                .size(px(ui::COMPACT_HEIGHT))
                .debug_selector(move || id.to_owned())
        };
        let context = format!(
            "{} · {} · {} · {}",
            sides.0,
            kind_text(conflict.kind),
            sides.1,
            sides.2
        );
        // The shortest windows have no line to spare: the path carries it.
        let tight = window.viewport_size().height < TIGHT;
        let about = context.clone();
        let mut header = bar().border_b_1().border_color(rgb(theme.line)).child(
            div()
                .id("conflict-path")
                .flex_1()
                .min_w(px(60.))
                .truncate()
                .text_color(rgb(theme.heading))
                .when(tight, |path| {
                    path.tooltip(move |window, cx| ui::tooltip(about.clone()).build(window, cx))
                })
                .child(conflict.path.clone()),
        );
        if text {
            header = header
                .child(
                    div()
                        .flex_none()
                        .text_size(ui_text(11.))
                        .text_color(rgb(if left > 0 {
                            theme.warning
                        } else {
                            theme.success
                        }))
                        .child(counter),
                )
                .child(
                    small(
                        "conflict-previous",
                        "chevron-up",
                        t("Previous conflict (Alt+Up)"),
                    )
                    .enabled(total > 1)
                    .on_click(
                        cx.listener(|panel, _, window, cx| panel.step_conflict(false, window, cx)),
                    ),
                )
                .child(
                    small(
                        "conflict-next",
                        "chevron-down",
                        t("Next conflict (Alt+Down)"),
                    )
                    .enabled(total > 1)
                    .on_click(
                        cx.listener(|panel, _, window, cx| panel.step_conflict(true, window, cx)),
                    ),
                );
            let modes = [t("Resolve"), t("Compare")];
            header = header.child(ui::segmented(theme).flex_none().children(
                modes.into_iter().enumerate().map(|(index, label)| {
                    let on = (index == 1) == compare;
                    ui::segment(("conflict-mode", index), label, on, theme)
                        .debug_selector(move || format!("conflict-mode-{index}"))
                        .on_click(cx.listener(move |panel, _, _, cx| {
                            if let Some(resolver) = panel.resolver_mut() {
                                resolver.compare = index == 1;
                            }
                            panel.show_compare(cx);
                        }))
                }),
            ));
        }

        let hint = context.clone();
        let mut column = column.child(header).when(!tight, |column| {
            column.child(
                note("", theme.secondary)
                    .id("conflict-context")
                    .truncate()
                    .tooltip(move |window, cx| ui::tooltip(hint.clone()).build(window, cx))
                    .child(context),
            )
        });
        if resolver.stale {
            column = column.child(note(t(conflict::STALE), theme.error));
        } else if let Some(failure) = &resolver.failure {
            column = column.child(note(rakit_core::i18n::translate(failure), theme.error));
        }
        if conflict.driver {
            column = column.child(note(
                t("This path has a custom merge driver. RaKit does not run it."),
                theme.warning,
            ));
        }
        if let Some(diff) = diff {
            return column.child(div().flex_1().min_h_0().flex().flex_col().child(diff));
        }

        let pick_label = |pick| match pick {
            Pick::Working => ("pick-working", "Stage the file as it is"),
            Pick::Current => ("pick-current", "Use Current"),
            Pick::Incoming => ("pick-incoming", "Use Incoming"),
            Pick::Delete => ("pick-delete", "Delete file"),
        };

        if !text {
            let explanation = match conflict.form {
                Form::Unsupported(Why::Submodule) => {
                    "Submodule conflicts are not supported. Resolve this one in the terminal."
                }
                Form::Unsupported(Why::Link) => {
                    "Symbolic link conflicts are not supported. Resolve this one in the terminal."
                }
                Form::Unsupported(Why::NotAFile) => {
                    "The path is a folder, a link or goes through one. Resolve this one in the terminal."
                }
                Form::Unsupported(Why::TooLarge) => {
                    "The file is too large to resolve here. Resolve this one in the terminal."
                }
                _ => "This conflict cannot be merged line by line. Choose what to keep.",
            };
            column = column.child(note(t(explanation), theme.text));
            let mut actions = bar();
            for pick in conflict.picks() {
                let (id, label) = pick_label(pick);
                actions = actions.child(self.action_button(
                    id,
                    label,
                    label,
                    ready,
                    cx,
                    move |panel, window, cx| panel.ask_take(pick, window, cx),
                ));
            }
            column = column.child(actions);
            let shown = if matches!(conflict.form, Form::Unsupported(_)) {
                None
            } else {
                Some(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .when(compact, |panes| panes.flex_col())
                        .child(self.version_pane(resolver, 1, &sides, theme))
                        .child(self.version_pane(resolver, 2, &sides, theme)),
                )
            };
            return column
                .font_family(".SystemUIFont")
                .children(shown.map(|panes| panes.font_family(family)))
                .child(self.reload_bar(theme, cx));
        }

        // A small window wraps the row, so that no action ends up out of sight.
        let mut actions = bar()
            .child(self.action_button(
                "accept-current",
                "Accept Current",
                "Accept Current",
                choosing,
                cx,
                |panel, window, cx| panel.change_region(Some(Choice::Ours), window, cx),
            ))
            .child(self.action_button(
                "accept-incoming",
                "Accept Incoming",
                "Accept Incoming",
                choosing,
                cx,
                |panel, window, cx| panel.change_region(Some(Choice::Theirs), window, cx),
            ))
            .child(self.action_button(
                "accept-both",
                "Accept Both",
                "Current, then Incoming",
                choosing,
                cx,
                |panel, window, cx| panel.change_region(Some(Choice::Both), window, cx),
            ))
            .child(self.action_button(
                "accept-reversed",
                "Incoming First",
                "Incoming, then Current",
                choosing,
                cx,
                |panel, window, cx| panel.change_region(Some(Choice::Reversed), window, cx),
            ))
            .child(self.edit_button(
                compact,
                "reset-conflict",
                "debug-restart",
                "Reset",
                "Reset this conflict",
                choosing,
                cx,
                |panel, window, cx| panel.change_region(None, window, cx),
            ))
            .child(self.edit_button(
                compact,
                "conflict-undo",
                "discard",
                "Undo",
                "Undo the last change to the result",
                editing,
                cx,
                |panel, window, cx| panel.history(true, window, cx),
            ))
            .child(self.edit_button(
                compact,
                "conflict-redo",
                "redo",
                "Redo",
                "Redo the last undone change",
                editing,
                cx,
                |panel, window, cx| panel.history(false, window, cx),
            ));
        if !compact && conflict.versions[0] != Version::Missing {
            actions = actions.child(
                ui::checkbox(
                    "conflict-show-base",
                    t("Show Base"),
                    resolver.show_base,
                    theme,
                )
                .on_click(cx.listener(|panel, checked: &bool, _, cx| {
                    if let Some(resolver) = panel.resolver_mut() {
                        resolver.show_base = *checked;
                        cx.notify();
                    }
                })),
            );
        }
        column = column.child(actions);
        if detached {
            column = column.child(note(
                t("Your edit reaches beyond this conflict. Edit it by hand, or use Undo."),
                theme.warning,
            ));
        }
        if conflict.rebuilt.is_some() {
            column = column.child(
                bar()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.warning))
                            .child(t(
                                "The file differs from Git's merge. The result starts from your file.",
                            )),
                    )
                    .child(self.action_button(
                        "start-over",
                        "Start from versions",
                        "Merge the versions again. Undo brings your file back.",
                        editing,
                        cx,
                        |panel, window, cx| panel.start_over(window, cx),
                    )),
            );
        }

        let resolver = self.resolver();
        let Some(resolver) = resolver else {
            return column;
        };
        let panes = if compact {
            let tab = resolver.tab;
            let mut tabs = vec![
                (RESULT, "Result"),
                (1, "Current (Ours)"),
                (2, "Incoming (Theirs)"),
            ];
            if conflict.versions[0] != Version::Missing {
                tabs.push((0, "Base"));
            }
            let switch =
                ui::segmented(theme)
                    .flex_none()
                    .mx(px(8.))
                    .children(tabs.into_iter().map(|(index, label)| {
                        ui::segment(("conflict-tab", index), t(label), tab == index, theme)
                            .debug_selector(move || format!("conflict-tab-{index}"))
                            .on_click(cx.listener(move |panel, _, _, cx| {
                                if let Some(resolver) = panel.resolver_mut() {
                                    resolver.tab = index;
                                    cx.notify();
                                }
                            }))
                    }));
            let Some(resolver) = self.resolver() else {
                return column;
            };
            let pane = if tab == RESULT {
                self.result_pane(resolver, theme, false)
            } else {
                self.version_pane(resolver, tab, &sides, theme)
            };
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(switch)
                .child(pane.font_family(family))
        } else {
            let height = window.viewport_size().height * 0.8;
            let split = resolver
                .split
                .unwrap_or(height * 0.22)
                .clamp(px(80.), (height - px(330.)).max(px(80.)));
            let base = resolver.show_base && conflict.versions[0] != Version::Missing;
            let line = || div().flex_none().w(px(1.)).h_full().bg(rgb(theme.line));
            let versions = div()
                .flex_none()
                .h(split)
                .flex()
                .child(self.version_pane(resolver, 1, &sides, theme))
                .child(line())
                .when(base, |row| {
                    row.child(self.version_pane(resolver, 0, &sides, theme))
                        .child(line())
                })
                .child(self.version_pane(resolver, 2, &sides, theme));
            let result = self.result_pane(resolver, theme, true);
            let handle = resize_handle(
                "git-conflict-resize",
                Axis::Vertical,
                HandleLine::Middle,
                self.conflict_resizing.is_some(),
                theme,
            )
            .w_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |panel, event: &MouseDownEvent, _, cx| {
                    panel.conflict_resizing = Some(event.position.y - split);
                    cx.notify();
                }),
            );
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .font_family(family)
                .child(versions)
                .child(handle)
                .child(result)
        };
        let unresolved = left > 0;
        column.child(panes.text_size(ui_text(12.))).child(
            self.reload_bar(theme, cx)
                .child(self.action_button(
                    "save-result",
                    "Save Result",
                    "Write the result without staging it (Ctrl/Cmd+S)",
                    editing,
                    cx,
                    |panel, _, cx| panel.write_result(false, cx),
                ))
                .child({
                    let enabled = editing && !unresolved;
                    ui::primary_button("mark-resolved", t("Mark as Resolved"), theme)
                        .debug_selector(|| "mark-resolved".into())
                        .tab_index(0)
                        .enabled(enabled)
                        .when(enabled, |button| {
                            button.on_click(
                                cx.listener(|panel, _, window, cx| panel.ask_resolve(window, cx)),
                            )
                        })
                }),
        )
    }

    pub(super) fn resize_conflict(&mut self, y: Pixels, cx: &mut Context<Self>) {
        if let (Some(offset), Some(resolver)) = (self.conflict_resizing, self.resolver_mut()) {
            resolver.split = Some(y - offset);
            cx.notify();
        }
    }

    fn reload_bar(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        bar()
            .justify_end()
            .border_t_1()
            .border_color(rgb(theme.line))
            .child(self.action_button(
                "reload-conflict",
                "Reload",
                "Read the file and the index again",
                !self.busy,
                cx,
                |panel, window, cx| panel.reload(window, cx),
            ))
            .child(div().flex_1())
    }
}

#[cfg(test)]
#[path = "conflict_tests.rs"]
mod tests;
