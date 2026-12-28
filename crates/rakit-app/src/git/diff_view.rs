//! The side by side diff of Git Changes. Each side holds only its own lines, and curves
//! in the middle connect the blocks that changed.

use super::diff_rows::{self, ChangeKind, Row};
use super::{GitPanel, send};
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use gpui_kit::component::ActiveTheme as _;
use rakit_core::i18n::{t, tf};
use rakit_core::theme::Theme;
use rakit_terminal::git;
use std::sync::{Arc, LazyLock, atomic::AtomicBool};
use std::{cell::Cell, collections::HashMap, ops::Range, rc::Rc};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

pub(super) const LINE: Pixels = px(20.);
const NUMBER: Pixels = px(46.);
const BRIDGE: Pixels = px(34.);
const RULER: Pixels = px(10.);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Context,
    /// The unchanged lines a patch leaves out.
    Gap,
    Change(ChangeKind),
}

/// A run of lines in scroll order. A side with fewer lines waits for the other.
#[derive(Clone, Copy, Debug)]
struct Segment {
    at: usize,
    start: [usize; 2],
    len: [usize; 2],
    kind: Kind,
}

impl Segment {
    fn height(&self) -> usize {
        self.len[0].max(self.len[1])
    }
}

#[derive(Default)]
pub(super) struct Doc {
    /// Row indexes of the original and the changed side.
    sides: [Vec<usize>; 2],
    segments: Vec<Segment>,
    total: usize,
    labels: HashMap<usize, SharedString>,
    /// The row of each hunk header, in patch order.
    hunks: Vec<usize>,
    /// Where each run of touching changes starts, in scroll lines.
    changes: Vec<usize>,
    added: usize,
    removed: usize,
}

impl Doc {
    /// `whole` says the rows already reach the end of the file.
    pub(super) fn new(rows: &[Row], whole: bool) -> Self {
        let mut doc = Doc::default();
        let mut blocks = diff_rows::blocks(rows).into_iter().peekable();
        let mut hunks = diff_rows::hunks(rows).into_iter().peekable();
        // The first changed-side line after the previous hunk.
        let mut next = 1;
        let mut index = 0;
        while index < rows.len() {
            if let Some((range, kind)) = blocks.next_if(|(range, _)| range.start == index) {
                let old = kind != ChangeKind::Insert;
                let new = kind != ChangeKind::Delete;
                let count = range.len();
                doc.push(
                    Kind::Change(kind),
                    range.clone(),
                    [if old { count } else { 0 }, if new { count } else { 0 }],
                );
                doc.removed += if old { count } else { 0 };
                doc.added += if new { count } else { 0 };
                index = range.end;
                continue;
            }
            match &rows[index] {
                Row::Hunk(text) => {
                    let label = match hunks.next_if(|(row, _)| *row == index) {
                        Some((_, hunk)) => {
                            // A side with no lines names the line before it.
                            let first = hunk.new_start + u32::from(hunk.lines == 0);
                            let skipped = first.saturating_sub(next);
                            let context = text.splitn(3, "@@").nth(2).unwrap_or_default().trim();
                            let mut label = if skipped == 0 {
                                String::new()
                            } else {
                                format!("↕  {}", tf("{0} unchanged lines", &[&skipped.to_string()]))
                            };
                            if first == 1 && context.is_empty() {
                                label.push_str(t("Start of file"));
                            }
                            if !context.is_empty() {
                                if !label.is_empty() {
                                    label.push_str("  ·  ");
                                }
                                label.push_str(context);
                            }
                            label
                        }
                        None => text.clone(),
                    };
                    if text.starts_with("@@ ") {
                        doc.hunks.push(index);
                    }
                    doc.labels.insert(index, label.into());
                    doc.push(Kind::Gap, index..index + 1, [1, 1]);
                }
                Row::Lines(_, new) => {
                    next = new.as_ref().map_or(next, |cell| cell.line + 1);
                    doc.push(Kind::Context, index..index + 1, [1, 1]);
                }
            }
            if let Row::Lines(_, Some(cell)) = &rows[index] {
                next = cell.line + 1;
            }
            index += 1;
        }
        // Git gives three lines after the last change unless the file ends first.
        let trailing = rows
            .iter()
            .rev()
            .take_while(|row| matches!(row, Row::Lines(Some(old), Some(_)) if !old.changed))
            .count();
        if !whole && trailing >= 3 {
            doc.labels.insert(
                rows.len(),
                format!("↕  {}", t("Show the rest of the file")).into(),
            );
            doc.push(Kind::Gap, rows.len()..rows.len() + 1, [1, 1]);
        }
        doc
    }

    fn push(&mut self, kind: Kind, rows: Range<usize>, len: [usize; 2]) {
        for side in 0..2 {
            if len[side] > 0 {
                self.sides[side].extend(rows.clone());
            }
        }
        let height = len[0].max(len[1]);
        let changed = matches!(kind, Kind::Change(_));
        let touches = self
            .segments
            .last()
            .is_some_and(|last| matches!(last.kind, Kind::Change(_)));
        if changed && !touches {
            self.changes.push(self.total);
        }
        match self.segments.last_mut() {
            Some(last) if kind == Kind::Context && last.kind == Kind::Context => {
                last.len = [last.len[0] + len[0], last.len[1] + len[1]];
            }
            _ => self.segments.push(Segment {
                at: self.total,
                start: [self.sides[0].len() - len[0], self.sides[1].len() - len[1]],
                len,
                kind,
            }),
        }
        self.total += height;
    }

    /// The line of `side` that sits at scroll line `at`.
    fn line_at(&self, side: usize, at: f32) -> f32 {
        if at >= self.total as f32 {
            return self.sides[side].len() as f32 + (at - self.total as f32);
        }
        let index = self
            .segments
            .partition_point(|segment| segment.at as f32 <= at)
            .saturating_sub(1);
        self.segments.get(index).map_or(0., |segment| {
            segment.start[side] as f32 + (at - segment.at as f32).min(segment.len[side] as f32)
        })
    }

    /// Each side's pixel offset. They line up a third of the way down the view.
    fn offsets(&self, y: Pixels, height: Pixels) -> [Pixels; 2] {
        let anchor = y.min(height / 3.);
        let at = (y + anchor) / LINE;
        [0, 1].map(|side| (LINE * self.line_at(side, at) - anchor).max(px(0.)))
    }

    /// The scroll position that brings a change a third of the way down.
    fn target(&self, change: usize, height: Pixels) -> Pixels {
        let top = LINE * self.changes[change] as f32;
        if top <= height * (2. / 3.) {
            top / 2.
        } else {
            top - height / 3.
        }
    }

    fn current(&self, y: Pixels, height: Pixels) -> usize {
        let at = (y + y.min(height / 3.) + LINE / 2.) / LINE;
        self.changes
            .partition_point(|start| *start as f32 <= at)
            .saturating_sub(1)
    }
}

/// The text of hunk `index` in a patch, from its `@@` line on.
fn patch_hunk(patch: &str, index: usize) -> Option<&str> {
    let mut starts = std::iter::once(0)
        .chain(patch.match_indices('\n').map(|(at, _)| at + 1))
        .filter(|at| patch[*at..].starts_with("@@ "))
        .skip(index);
    let start = starts.next()?;
    Some(&patch[start..starts.next().unwrap_or(patch.len())])
}

/// `rows` with the unchanged lines before `at` filled in from the changed side, or
/// `None` when `text` no longer matches the diff. `at` past the end means the tail.
fn revealed(rows: &[Row], at: usize, text: &str) -> Option<Vec<Row>> {
    let lines: Vec<_> = text
        .split_terminator('\n')
        .map(|line| line.replace('\t', "    "))
        .collect();
    let mut last = [0; 2];
    for row in &rows[..at.min(rows.len())] {
        if let Row::Lines(old, new) = row {
            for (side, cell) in [old, new].into_iter().enumerate() {
                if let Some(cell) = cell {
                    last[side] = cell.line;
                }
            }
        }
    }
    for row in rows {
        if let Row::Lines(_, Some(cell)) = row
            && lines.get((cell.line as usize).checked_sub(1)?) != Some(&cell.text)
        {
            return None;
        }
    }
    // Up to the hunk that follows, or to the end of the file.
    let end = match rows.get(at) {
        Some(Row::Hunk(_)) => {
            let (_, hunk) = diff_rows::hunks(&rows[at..at + 1]).pop()?;
            (hunk.new_start + u32::from(hunk.lines == 0)).saturating_sub(1)
        }
        Some(Row::Lines(..)) => return None,
        None => lines.len() as u32,
    };
    let offset = i64::from(last[0]) - i64::from(last[1]);
    let added = (last[1] + 1..=end).map(|line| {
        let cell = |line: u32| {
            Some(diff_rows::Cell {
                line,
                text: lines.get(line as usize - 1).cloned().unwrap_or_default(),
                changed: false,
                words: Vec::new(),
            })
        };
        Row::Lines(cell((i64::from(line) + offset) as u32), cell(line))
    });
    if end as usize > lines.len() {
        return None;
    }
    let mut all = Vec::with_capacity(rows.len() + end.saturating_sub(last[1]) as usize);
    all.extend(rows[..at.min(rows.len())].iter().cloned());
    all.extend(added);
    all.extend(rows[at.min(rows.len())..].iter().cloned());
    Some(all)
}

/// Highlight names per row, for the original and the changed side.
pub(super) type Syntax = Vec<[Vec<(Range<usize>, &'static str)>; 2]>;

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

fn syntax_for(language: &str) -> Option<&'static SyntaxReference> {
    let token = match language {
        "text" => return None,
        "make" => "Makefile",
        "javascript" => "js",
        "typescript" => "ts",
        "markdown" => "md",
        other => other,
    };
    SYNTAXES.find_syntax_by_token(token)
}

fn name(scope: Scope) -> Option<&'static str> {
    let scope = scope.build_string();
    let is = |prefix: &str| scope.starts_with(prefix);
    Some(if is("punctuation.definition") {
        return None;
    } else if is("comment") {
        "comment"
    } else if is("string") {
        "string"
    } else if is("constant") {
        "number"
    } else if is("storage.type.numeric") || is("storage.type.primitive") {
        "type"
    } else if is("keyword.operator") {
        return None;
    } else if is("keyword") || is("storage") || is("variable.language") {
        "keyword"
    } else if is("entity.name.function")
        || is("support.function")
        || is("support.macro")
        || is("variable.function")
    {
        "function"
    } else if is("entity.name.tag") {
        "tag"
    } else if is("entity.other.attribute-name") {
        "attribute"
    } else if is("entity.name") || is("support.type") || is("support.class") {
        "type"
    } else {
        return None;
    })
}

struct Parser {
    state: ParseState,
    scopes: ScopeStack,
}

impl Parser {
    fn new(syntax: &SyntaxReference) -> Self {
        Self {
            state: ParseState::new(syntax),
            scopes: ScopeStack::new(),
        }
    }

    fn line(&mut self, text: &str) -> Vec<(Range<usize>, &'static str)> {
        let mut found: Vec<(Range<usize>, &'static str)> = Vec::new();
        // Minified lines would stall the regex engine.
        if text.len() > 2048 {
            return found;
        }
        let line = format!("{text}\n");
        let Ok(operations) = self.state.parse_line(&line, &SYNTAXES) else {
            return found;
        };
        let mut start = 0;
        let ends = operations.iter().map(|(at, op)| (*at, Some(op)));
        for (end, operation) in ends.chain([(text.len(), None)]) {
            let end = end.min(text.len());
            if start < end
                && let Some(name) = self.scopes.scopes.iter().rev().find_map(|s| name(*s))
            {
                found.push((start..end, name));
            }
            start = start.max(end);
            if let Some(operation) = operation {
                let _ = self.scopes.apply(operation);
            }
        }
        found
    }
}

/// Colors both sides of a diff. A hunk starts fresh: the lines before it are unknown.
pub(super) fn highlight(rows: &[Row], language: &str) -> Syntax {
    let Some(syntax) = syntax_for(language) else {
        return Vec::new();
    };
    let mut parsers = [Parser::new(syntax), Parser::new(syntax)];
    let mut expected = [1; 2];
    rows.iter()
        .map(|row| {
            let Row::Lines(old, new) = row else {
                return Default::default();
            };
            let mut found: [Vec<(Range<usize>, &'static str)>; 2] = Default::default();
            for (side, cell) in [old, new].into_iter().enumerate() {
                if let Some(cell) = cell {
                    if cell.line != expected[side] {
                        parsers[side] = Parser::new(syntax);
                    }
                    expected[side] = cell.line + 1;
                    found[side] = parsers[side].line(&cell.text);
                }
            }
            found
        })
        .collect()
}

/// The same for a file shown whole, on the changed side.
pub(super) fn highlight_plain(lines: &[SharedString], language: &str) -> Syntax {
    let Some(syntax) = syntax_for(language) else {
        return Vec::new();
    };
    let mut parser = Parser::new(syntax);
    lines
        .iter()
        .map(|line| [Vec::new(), parser.line(line)])
        .collect()
}

/// Theme styles for the highlight names of one line.
pub(super) fn styles(
    names: Option<&[(Range<usize>, &'static str)]>,
    cx: &App,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let theme = &cx.theme().highlight_theme;
    names
        .unwrap_or_default()
        .iter()
        .filter_map(|(range, name)| Some((range.clone(), theme.style(name)?)))
        .collect()
}

fn alpha(color: u32, alpha: u32) -> Rgba {
    rgba((color << 8) | alpha)
}

fn color(kind: Kind, theme: Theme) -> u32 {
    let (edit, addition, removal) = theme.diff_colors();
    match kind {
        Kind::Change(ChangeKind::Edit) => edit,
        Kind::Change(ChangeKind::Insert) => addition,
        Kind::Change(ChangeKind::Delete) => removal,
        Kind::Context | Kind::Gap => theme.muted,
    }
}

/// The curve from one side's block to the other's; a side with no lines is a point.
fn paint_bridge(window: &mut Window, x: Pixels, spans: [(Pixels, Pixels); 2], color: u32) {
    let right = x + BRIDGE;
    let middle = x + BRIDGE / 2.;
    let [(left_top, left_bottom), (right_top, right_bottom)] = spans;
    for fill in [true, false] {
        let mut path = if fill {
            PathBuilder::fill()
        } else {
            PathBuilder::stroke(px(1.))
        };
        path.move_to(point(x, left_top));
        path.cubic_bezier_to(
            point(right, right_top),
            point(middle, left_top),
            point(middle, right_top),
        );
        if fill {
            path.line_to(point(right, right_bottom));
        } else {
            path.move_to(point(right, right_bottom));
        }
        path.cubic_bezier_to(
            point(x, left_bottom),
            point(middle, right_bottom),
            point(middle, left_bottom),
        );
        if fill {
            path.close();
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, alpha(color, if fill { 0x26 } else { 0x90 }));
        }
    }
}

struct Frame {
    rows: Arc<Option<Vec<Row>>>,
    doc: Arc<Doc>,
    syntax: Arc<Syntax>,
    places: Vec<(usize, send::Place, bool)>,
    /// What the hunk bars offer: "Stage hunk", "Unstage hunk" or nothing.
    stage: Option<&'static str>,
    offsets: [Pixels; 2],
    height: Pixels,
    x: Pixels,
    advance: Pixels,
    widest: Rc<Cell<Pixels>>,
}

impl Frame {
    /// One side's visible lines with their number column.
    fn side(&self, side: usize, panel: &WeakEntity<GitPanel>, theme: Theme, cx: &App) -> Div {
        let rows = self.rows.as_ref().as_ref().map_or(&[][..], Vec::as_slice);
        let lines = &self.doc.sides[side];
        let offset = self.offsets[side];
        let first = ((offset / LINE) as usize).min(lines.len());
        let last = (first + (self.height / LINE) as usize + 3).min(lines.len());
        let mut kinds = self
            .doc
            .segments
            .partition_point(|segment| segment.start[side] + segment.len[side] <= first);
        let visible = (first..last).map(|line| {
            while let Some(segment) = self.doc.segments.get(kinds)
                && segment.start[side] + segment.len[side] <= line
            {
                kinds += 1;
            }
            let kind = self
                .doc
                .segments
                .get(kinds)
                .map_or(Kind::Context, |segment| segment.kind);
            let row = lines[line];
            let line_box = div()
                .absolute()
                .left_0()
                .w_full()
                .h(LINE)
                .top(LINE * line as f32 - offset)
                .flex()
                .items_center();
            match rows.get(row) {
                None | Some(Row::Hunk(_)) => self.gap(line_box, side, row, panel, theme),
                Some(Row::Lines(old, new)) => {
                    let cell = if side == 0 { old } else { new };
                    let Some(cell) = cell else {
                        return line_box;
                    };
                    let tint = color(kind, theme);
                    let changed = matches!(kind, Kind::Change(_));
                    let names = self.syntax.get(row).map(|sides| sides[side].as_slice());
                    let words = cell.words.iter().map(|range| {
                        (
                            range.clone(),
                            HighlightStyle {
                                background_color: Some(alpha(tint, 0x48).into()),
                                ..Default::default()
                            },
                        )
                    });
                    let text = StyledText::new(cell.text.clone())
                        .with_highlights(combine_highlights(styles(names, cx), words));
                    let indent = cell.text.len() - cell.text.trim_start_matches(' ').len();
                    let selector = if side == 0 { "diff-old" } else { "diff-new" };
                    let widest = self.widest.clone();
                    let code = div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .relative()
                        .overflow_hidden()
                        .flex()
                        .on_children_prepainted(move |bounds, _, _| {
                            if let Some(code) = bounds.last() {
                                widest.set(widest.get().max(code.size.width));
                            }
                        })
                        .children((1..indent.div_ceil(4).min(16)).map(|level| {
                            div()
                                .absolute()
                                .top_0()
                                .h_full()
                                .w(px(1.))
                                .left(px(10.) + self.advance * (level * 4) as f32 - self.x)
                                .bg(alpha(theme.line, 0xc0))
                        }))
                        .child(
                            div()
                                .flex_none()
                                .relative()
                                .left(-self.x)
                                .px(px(10.))
                                .whitespace_nowrap()
                                .debug_selector(move || selector.to_owned())
                                .child(text),
                        );
                    let number = div()
                        .flex_none()
                        .w(NUMBER)
                        .h_full()
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .when(side == 0, |number| number.justify_end())
                        .text_size(ui_text(11.))
                        .text_color(rgb(if changed { theme.text } else { theme.muted }))
                        .child(cell.line.to_string());
                    let line_box = line_box.when(changed, |line| line.bg(alpha(tint, 0x26)));
                    if side == 0 {
                        line_box.child(code).child(number)
                    } else {
                        line_box.child(number).child(code)
                    }
                }
            }
        });
        div()
            .flex_1()
            .w_0()
            .min_w_0()
            .h_full()
            .relative()
            .overflow_hidden()
            .children(visible.collect::<Vec<_>>())
    }

    /// The bar standing for lines left out, with the hunk's actions on the left.
    fn gap(
        &self,
        line: Div,
        side: usize,
        row: usize,
        panel: &WeakEntity<GitPanel>,
        theme: Theme,
    ) -> Div {
        let line = line
            .px(px(10.))
            .gap(px(8.))
            .overflow_hidden()
            .whitespace_nowrap()
            .bg(alpha(theme.line, 0x50))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.muted));
        // Which hunk this bar opens; none for the bar after the last one.
        let hunk = self.doc.hunks.binary_search(&row).ok();
        let line = match (self.stage, hunk) {
            (Some(label), Some(hunk)) if side == 0 => {
                let panel = panel.clone();
                line.child(
                    send::action(("hunk-stage", row), t(label).to_owned(), theme).on_click(
                        move |_, _, cx| {
                            cx.stop_propagation();
                            let _ = panel.update(cx, |panel, cx| panel.stage_hunk(hunk, cx));
                        },
                    ),
                )
            }
            _ => line,
        };
        let line = match self.places.binary_search_by_key(&row, |(row, ..)| *row) {
            Ok(at) if side == 0 => {
                let (_, place, commented) = &self.places[at];
                line.children(send::hunk_actions(row, place, *commented, panel, theme))
            }
            _ => line,
        };
        let panel = panel.clone();
        line.child(
            div()
                .id(("diff-gap", row * 2 + side))
                .flex_1()
                .min_w_0()
                .h_full()
                .truncate()
                .cursor_pointer()
                .hover(move |label| label.text_color(rgb(theme.text)))
                .on_click(move |_, _, cx| {
                    let _ = panel.update(cx, |panel, cx| panel.reveal_lines(row, cx));
                })
                .children(self.doc.labels.get(&row).cloned()),
        )
    }
}

impl GitPanel {
    /// The staging a hunk of the change on show offers.
    fn hunk_stage(&self) -> Option<&'static str> {
        let Some(super::Opened {
            source: super::Source::Change { path, group },
            ..
        }) = &self.opened
        else {
            return None;
        };
        let Some(super::Loaded::Changes(changes)) = &self.data else {
            return None;
        };
        let modified = changes.iter().any(|change| {
            change.path == *path && change.group == *group && change.status == "Modified"
        });
        match group.as_str() {
            _ if !modified || self.busy => None,
            "staged" => Some("Unstage hunk"),
            "modified" => Some("Stage hunk"),
            _ => None,
        }
    }

    fn stage_hunk(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(super::Opened {
            source: super::Source::Change { path, group },
            ..
        }) = &self.opened
        else {
            return;
        };
        let Some(hunk) = patch_hunk(&self.patch, index) else {
            return;
        };
        let (path, group, hunk) = (path.clone(), group.clone(), hunk.to_owned());
        self.keep_scroll = Some((path.clone(), group.clone(), self.diff_y));
        self.write(cx, move |repo, stop| match repo {
            git::Repository::Local(cwd) => git::staging::hunk(cwd, &path, &group, &hunk, stop),
            git::Repository::Remote(remote) => remote.stage_hunk(&path, &group, &hunk, stop),
        });
    }

    /// Show the unchanged lines behind the bar at `row`.
    fn reveal_lines(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(super::Opened {
            source: super::Source::Change { path, group },
            ..
        }) = &self.opened
        else {
            return;
        };
        let (path, group) = (path.clone(), group.clone());
        let target = self.target.clone();
        let shown = self.rows.clone();
        let stop = Arc::<AtomicBool>::default();
        let job = cx.background_spawn(async move {
            match target.repository() {
                Some(git::Repository::Local(cwd)) => git::file::contents(cwd, &path, &group, &stop),
                Some(git::Repository::Remote(remote)) => remote.git_contents(&path, &group, &stop),
                None => Err("Waiting for the shell directory.".into()),
            }
        });
        // A newer diff or click replaces this task, which drops its result.
        self.reveal_job = Some(cx.spawn(async move |this, cx| {
            let text = job.await;
            let _ = this.update(cx, |panel, cx| {
                if !Arc::ptr_eq(&panel.rows, &shown) {
                    return;
                }
                match text.and_then(|text| panel.insert_lines(row, &text)) {
                    Ok(()) => panel.color_diff(cx),
                    Err(error) => panel.error = Some(error),
                }
                cx.notify();
            });
        }));
    }

    /// Put the lines of `text`, the changed side, that are missing before `row`.
    fn insert_lines(&mut self, row: usize, text: &str) -> Result<(), String> {
        let Some(rows) = self.rows.as_ref() else {
            return Ok(());
        };
        let rows =
            revealed(rows, row, text).ok_or("Git changes have changed. Refresh the list.")?;
        self.whole |= row == self.rows.as_ref().as_ref().map_or(0, Vec::len);
        self.diff = Arc::new(Doc::new(&rows, self.whole));
        self.diff_change = None;
        self.rows = Arc::new(Some(rows));
        Ok(())
    }

    fn diff_max(&self) -> Pixels {
        (LINE * self.diff.total as f32 - self.diff_height.get()).max(px(0.))
    }

    /// The change on show, counted from 0.
    pub(super) fn diff_position(&self) -> usize {
        self.diff_change
            .unwrap_or_else(|| self.diff.current(self.diff_y, self.diff_height.get()))
    }

    pub(super) fn step_change(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.diff.changes.is_empty() {
            return;
        }
        let current = self.diff_position();
        let next = if forward {
            (current + 1).min(self.diff.changes.len() - 1)
        } else {
            current.saturating_sub(1)
        };
        self.diff_change = Some(next);
        let to = self
            .diff
            .target(next, self.diff_height.get())
            .min(self.diff_max());
        if cx.reduce_motion() {
            self.diff_y = to;
        } else {
            self.diff_glide = Some((self.diff_y, to, cx.background_executor().now()));
        }
        cx.notify();
    }

    /// Position, added and removed lines of the diff on show.
    pub(super) fn diff_counts(&self) -> (usize, usize, usize) {
        (self.diff.changes.len(), self.diff.added, self.diff.removed)
    }

    pub(super) fn diff_body(
        &mut self,
        width: Pixels,
        theme: Theme,
        family: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.diff_height.get() == px(0.) {
            self.diff_height.set(window.viewport_size().height);
        }
        let height = self.diff_height.get();
        let code = ((width - BRIDGE - RULER) / 2. - NUMBER).max(px(0.));
        self.diff_x = self.diff_x.min((self.diff_width.get() - code).max(px(0.)));
        if let Some((from, to, since)) = self.diff_glide {
            let now = cx.background_executor().now();
            let done = (now.saturating_duration_since(since).as_secs_f32() / 0.24).min(1.);
            self.diff_y = from + (to - from) * ease_out_quint()(done);
            if done < 1. {
                window.request_animation_frame();
            } else {
                self.diff_glide = None;
            }
        }
        self.diff_y = self.diff_y.min(self.diff_max());
        let size = ui_text(12.).to_pixels(window.rem_size());
        let text = window.text_system();
        let advance = text
            .advance(text.resolve_font(&font(family.clone())), size, '0')
            .map_or(size * 0.6, |advance| advance.width);
        let frame = Frame {
            rows: self.rows.clone(),
            doc: self.diff.clone(),
            syntax: self.syntax.clone(),
            places: self.hunk_places(),
            stage: self.hunk_stage(),
            offsets: self.diff.offsets(self.diff_y, height),
            height,
            x: self.diff_x,
            advance,
            widest: self.diff_width.clone(),
        };
        let panel = cx.entity().downgrade();
        let left = frame.side(0, &panel, theme, cx);
        let right = frame.side(1, &panel, theme, cx);

        let (doc, offsets, measured) = (frame.doc, frame.offsets, self.diff_height.clone());
        let measure = panel.clone();
        let links = canvas(
            move |bounds, _, cx| {
                if measured.get() != bounds.size.height {
                    measured.set(bounds.size.height);
                    let panel = measure.clone();
                    cx.defer(move |cx| {
                        let _ = panel.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            move |bounds, _, window, _| {
                let half = (bounds.size.width - BRIDGE) / 2.;
                let x = bounds.left() + half;
                for segment in &doc.segments {
                    if segment.kind == Kind::Context {
                        continue;
                    }
                    let spans = [0, 1].map(|side| {
                        let top = bounds.top() + LINE * segment.start[side] as f32 - offsets[side];
                        (top, top + LINE * segment.len[side] as f32)
                    });
                    if spans.iter().all(|span| span.1 < bounds.top())
                        || spans.iter().all(|span| span.0 > bounds.bottom())
                    {
                        continue;
                    }
                    let tint = color(segment.kind, theme);
                    paint_bridge(window, x, spans, tint);
                    if segment.kind == Kind::Gap {
                        continue;
                    }
                    for (side, (top, bottom)) in spans.into_iter().enumerate() {
                        let from = if side == 0 { bounds.left() } else { x + BRIDGE };
                        for y in [top, bottom] {
                            window.paint_quad(fill(
                                Bounds::new(point(from, y), gpui::size(half, px(1.))),
                                alpha(tint, 0x70),
                            ));
                        }
                    }
                }
            },
        )
        .absolute()
        .size_full();

        let columns = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .flex()
            .child(left)
            .child(div().flex_none().w(BRIDGE))
            .child(right)
            .child(links);
        div()
            .id("git-diff-scroll")
            .relative()
            .overflow_hidden()
            .flex_1()
            .min_h_0()
            .flex()
            .font_family(family)
            .text_size(size)
            .line_height(LINE)
            .on_scroll(cx.listener(move |panel, event: &ScrollEvent, _, cx| {
                let delta = event.delta.pixel_delta(LINE);
                let x = (panel.diff_x - delta.x)
                    .clamp(px(0.), (panel.diff_width.get() - code).max(px(0.)));
                let y = (panel.diff_y - delta.y).clamp(px(0.), panel.diff_max());
                if (x, y) != (panel.diff_x, panel.diff_y) {
                    (panel.diff_x, panel.diff_y) = (x, y);
                    panel.diff_glide = None;
                    panel.diff_change = None;
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .child(columns)
            .child(self.ruler(theme, cx))
            .into_any_element()
    }

    /// Where the changes are in the whole diff; click or drag to go there.
    fn ruler(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.diff.clone();
        let panel = cx.entity().downgrade();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let total = doc.total.max((bounds.size.height / LINE) as usize).max(1) as f32;
                for segment in &doc.segments {
                    if !matches!(segment.kind, Kind::Change(_)) {
                        continue;
                    }
                    let top = bounds.size.height * (segment.at as f32 / total);
                    let size = bounds.size.height * (segment.height() as f32 / total);
                    window.paint_quad(fill(
                        Bounds::new(
                            point(bounds.left() + px(3.), bounds.top() + top),
                            gpui::size(px(4.), size.max(px(2.))),
                        ),
                        rgb(color(segment.kind, theme)),
                    ));
                }
                window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
                let jump = move |y: Pixels, cx: &mut App| {
                    let _ = panel.update(cx, |panel, cx| {
                        let at = (y - bounds.top()) / bounds.size.height;
                        let content = LINE * panel.diff.total as f32;
                        panel.diff_y = (content * at - panel.diff_height.get() / 2.)
                            .clamp(px(0.), panel.diff_max());
                        panel.diff_glide = None;
                        panel.diff_change = None;
                        cx.notify();
                    });
                };
                let drag = jump.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                        jump(event.position.y, cx);
                    }
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.dragging()
                        && bounds.contains(&event.position)
                    {
                        drag(event.position.y, cx);
                    }
                });
            },
        )
        .flex_none()
        .w(RULER)
        .h_full()
    }
}

#[cfg(test)]
mod tests {
    use super::{Doc, LINE, Row, diff_rows, highlight, px};

    #[test]
    fn an_inserted_block_holds_the_other_side_still() {
        let rows = diff_rows::rows("@@ -5,2 +5,4 @@ fn a() {\n x\n+b\n+c\n y\n").unwrap();
        let doc = Doc::new(&rows, true);
        assert_eq!(doc.sides.clone().map(|side| side.len()), [3, 5]);
        assert_eq!(
            (doc.added, doc.removed, doc.changes.clone()),
            (2, 0, vec![2])
        );
        assert_eq!(doc.labels[&0].as_ref(), "↕  4 unchanged lines  ·  fn a() {");
        assert_eq!([doc.line_at(0, 3.), doc.line_at(1, 3.)], [2., 3.]);
        assert_eq!([doc.line_at(0, 4.), doc.line_at(1, 4.)], [2., 4.]);
        assert_eq!(doc.offsets(px(0.), LINE * 30.), [px(0.), px(0.)]);
        assert!(matches!(rows[0], Row::Hunk(_)));
    }

    #[test]
    fn reveals_the_lines_a_patch_leaves_out() {
        let file = "a\nb\nc\nd\nX\nf\ng\nh\ni\nj\n";
        let patch = "@@ -4,5 +4,5 @@\n d\n-e\n+X\n f\n g\n h\n";
        let rows = diff_rows::rows(patch).unwrap();
        assert_eq!(super::patch_hunk(patch, 0), Some(patch));
        // Three lines follow the change, so there may be more.
        assert_eq!(Doc::new(&rows, false).total, rows.len() + 1);
        let head = super::revealed(&rows, 0, file).unwrap();
        assert_eq!(head.len(), rows.len() + 3);
        assert_eq!(Doc::new(&head, false).labels[&3].as_ref(), "");
        let all = super::revealed(&head, head.len(), file).unwrap();
        assert_eq!(all.len(), head.len() + 2);
        assert!(matches!(&all[all.len() - 1],
            Row::Lines(Some(old), Some(new)) if (old.line, new.line) == (10, 10)));
        assert!(super::revealed(&rows, 0, "other\n").is_none());
    }

    #[gpui::test]
    fn the_panel_reveals_lines_and_stages_one_hunk(cx: &mut gpui::TestAppContext) {
        use crate::git::{GitPanel, Loaded, SessionTarget};
        let repo = tempfile::tempdir().unwrap();
        let cwd = repo.path().to_str().unwrap().to_owned();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("/usr/bin/git")
                .args([
                    "-C",
                    &cwd,
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@localhost",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}");
            String::from_utf8(output.stdout).unwrap()
        };
        let lines: String = (1..=30).map(|line| format!("line {line}\n")).collect();
        git(&["init", "--quiet"]);
        std::fs::write(repo.path().join("a.txt"), &lines).unwrap();
        git(&["add", "a.txt"]);
        git(&["commit", "--quiet", "--no-gpg-sign", "-m", "root"]);
        let changed = lines
            .replace("line 10\n", "ten\n")
            .replace("line 20\n", "twenty\n");
        std::fs::write(repo.path().join("a.txt"), changed).unwrap();

        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(crate::prefs::Prefs::new(Default::default()));
        });
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let mut panel = GitPanel::new(window, cx);
            panel.target = SessionTarget::Local(Some((cwd.clone(), 1)));
            let changes = rakit_terminal::git::status::snapshot(&cwd, &Default::default())
                .unwrap()
                .changes;
            panel.data = Some(Loaded::Changes(changes));
            panel.open_change("a.txt".into(), "modified".into(), cx);
            panel
        });
        cx.run_until_parked();
        let rows = |cx: &mut gpui::VisualTestContext| {
            panel.update(cx, |panel, _| {
                panel.rows.as_ref().as_ref().map_or(0, Vec::len)
            })
        };
        let shown = rows(cx);
        panel.update(cx, |panel, cx| panel.reveal_lines(0, cx));
        cx.run_until_parked();
        assert_eq!(rows(cx), shown + 6);
        panel.update(cx, |panel, cx| panel.stage_hunk(1, cx));
        cx.run_until_parked();
        assert_eq!(panel.update(cx, |panel, _| panel.error.clone()), None);
        let staged = git(&["diff", "--cached"]);
        assert!(staged.contains("+twenty") && !staged.contains("+ten"));
    }

    #[test]
    fn colors_each_side_with_its_own_text() {
        let rows = diff_rows::rows("@@ -1 +1 @@\n-let a = 1;\n+// note\n").unwrap();
        let found = highlight(&rows, "rust");
        let names = found
            .iter()
            .flat_map(|sides| sides.iter().flatten().map(|(_, name)| *name))
            .collect::<Vec<_>>();
        assert!(names.contains(&"keyword") && names.contains(&"comment"));
    }
}
