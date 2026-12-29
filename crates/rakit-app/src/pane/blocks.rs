//! Command blocks as one virtual list. While a command runs, its heading ends
//! the list and the live grid continues it below, so output never moves views.

use super::{
    PAD, Pane,
    block_tools::{Filter, FilterFields, Status},
    find::Match,
    select::{Found, Pos, Selection, links},
};
use crate::motion::{Motion, timing};
use crate::prefs::ui_text;
use crate::ui::floating_pill;
use crate::{
    icons::{icon, icon_button, short_home, short_path},
    prefs::Prefs,
};
use gpui::{ease_out_quint, prelude::*, *};
use rakit_core::i18n::t;
use rakit_core::theme::Theme;
use rakit_terminal::{Block, OutputLine};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

fn runbook_command(command: &str) -> bool {
    static CREDENTIAL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)(?:pass(?:word|phrase|wd)?|token|secret|api[_-]?key|authorization)(?:\s*[=:]|\s+\S)|://[^/\s]+:[^/\s]+@|\b(?:sshpass|bearer)\s|BEGIN [A-Z ]*PRIVATE KEY")
            .expect("credential pattern")
    });
    rakit_core::history::storable(command) && !CREDENTIAL.is_match(command)
}

/// Find matches of one line, and which of them is current.
type Marks = Vec<(Range<usize>, bool)>;
type OutputLinks = HashMap<(u64, usize), Vec<Range<usize>>>;

#[derive(Clone, Copy)]
enum Row {
    Meta(usize),
    /// A question to the AI and its answer.
    Ask(usize),
    /// Block, line, and the byte where this screen row starts.
    Command(usize, usize, usize),
    /// Room the block filter bar is drawn over.
    Filter(usize),
    /// Lines the filter left out.
    FilterGap(usize),
    Output(usize, usize, usize),
    OutputGap(usize),
    Gap(usize),
    /// The bottom padding of a block that no other block or command follows.
    Tail(usize),
    LiveGap,
    LiveMeta,
    LiveOutputGap,
    LiveCommand(usize),
}

impl Row {
    fn height(self, line: Pixels, sticky: bool) -> Pixels {
        match self {
            // Bottom padding, space, divider, space, top padding.
            Self::Gap(block) => px(if block == 0 { 13. } else { 25. }),
            Self::LiveGap => px(21.),
            Self::Tail(_) => px(PAD_Y),
            Self::OutputGap(_) | Self::LiveOutputGap => px(if sticky { 10. } else { 8. }),
            _ => line,
        }
    }

    /// The finished block this row belongs to; none for the running command.
    fn block(self) -> Option<usize> {
        match self {
            Self::Meta(b)
            | Self::Command(b, _, _)
            | Self::Filter(b)
            | Self::FilterGap(b)
            | Self::Output(b, _, _)
            | Self::OutputGap(b)
            | Self::Gap(b)
            | Self::Tail(b) => Some(b),
            Self::Ask(_)
            | Self::LiveGap
            | Self::LiveMeta
            | Self::LiveOutputGap
            | Self::LiveCommand(_) => None,
        }
    }
}

/// How long a block takes to fold or open.
const FOLD: Duration = Duration::from_millis(220);

/// A block on its way between folded and open.
#[derive(Clone, Copy)]
struct Fold {
    id: u64,
    opening: bool,
    /// Counts the toggles, so each turns the chevron afresh.
    turn: usize,
    since: std::time::Instant,
}

impl Fold {
    /// How much of the output shows, from 0 to 1.
    fn shown(&self) -> f32 {
        let progress = (self.since.elapsed().as_secs_f32() / FOLD.as_secs_f32()).min(1.);
        let eased = 1. - (1. - progress).powi(3);
        if self.opening { eased } else { 1. - eased }
    }
}

/// Padding above and below a block's text, inside its highlight.
const PAD_Y: f32 = 8.;
/// Space between a block's highlight and the pane edge.
const INSET: f32 = 6.;

/// The soft background that groups a command with its output.
fn card_fill(theme: Theme, hovered: bool) -> Rgba {
    rgba((theme.heading << 8) | if hovered { 0x12 } else { 0x0a })
}

/// The top or bottom padding of a block, which rounds its highlight.
fn block_end(top: bool, edge: Rgba, fill: Option<Rgba>) -> Div {
    let radius = px(crate::ui::CARD_RADIUS);
    div()
        .relative()
        .w_full()
        .h(px(PAD_Y))
        .children(fill.map(|fill| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(INSET))
                .right(px(INSET))
                .map(|half| match top {
                    true => half.rounded_t(radius),
                    false => half.rounded_b(radius),
                })
                .bg(fill)
        }))
        .child(edge_bar(edge))
}

/// The mark of a failed or picked block, along the pane edge.
fn edge_bar(edge: Rgba) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .w(px(2.))
        .bg(edge)
}

/// The open block menu.
#[derive(Clone)]
pub(super) struct Menu {
    pub(super) block: u64,
    position: Point<Pixels>,
    /// A path's own menu, which replaces the block actions.
    path: Option<Found>,
    live: Option<LiveMenu>,
    /// The row the arrow keys are on.
    cursor: usize,
    restore: Option<FocusHandle>,
}

#[derive(Clone)]
struct LiveMenu {
    url: Option<String>,
    selection: Option<Arc<str>>,
    paste: bool,
}

struct BlockScroll {
    list: ListState,
    bounds: RefCell<Vec<Pixels>>,
    layout: Cell<Option<(u64, Pixels, bool)>>,
    pending: Cell<Option<(usize, ScrollStrategy)>>,
}

impl Default for BlockScroll {
    fn default() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Bottom, px(180.)),
            bounds: RefCell::new(vec![px(0.)]),
            layout: Cell::default(),
            pending: Cell::default(),
        }
    }
}

impl BlockScroll {
    fn sync(
        &self,
        rows: &[Row],
        asks: &[super::ai::Entry],
        short: &HashMap<usize, f32>,
        revision: u64,
        line: Pixels,
        sticky: bool,
    ) {
        let key = (revision, line, sticky);
        if self.layout.replace(Some(key)) != Some(key) {
            let mut bounds = self.bounds.borrow_mut();
            bounds.clear();
            bounds.push(px(0.));
            let mut y = px(0.);
            bounds.extend(rows.iter().enumerate().map(|(at, row)| {
                let height = match row {
                    Row::Ask(index) => asks
                        .get(*index)
                        .map(|ask| ask.height)
                        .filter(|height| *height > px(0.))
                        .unwrap_or(line * 4.),
                    _ => row.height(line, sticky),
                };
                y += height * short.get(&at).copied().unwrap_or(1.);
                y
            }));
            let count = self.list.item_count();
            if count != rows.len() {
                let anchor = self.list.logical_scroll_top();
                self.list.reset(rows.len());
                self.list.scroll_to(anchor);
            } else {
                self.list.remeasure();
            }
        }
        if let Some((row, strategy)) = self.pending.take() {
            let (start, end) = self.span(row, row);
            let viewport = self.list.viewport_bounds().size.height;
            let top = match strategy {
                ScrollStrategy::Bottom => end - viewport,
                ScrollStrategy::Center => (start + end - viewport) / 2.,
                _ => start,
            };
            self.scroll_to(top);
        }
    }

    fn span(&self, start: usize, end: usize) -> (Pixels, Pixels) {
        let bounds = self.bounds.borrow();
        let total = *bounds.last().unwrap_or(&px(0.));
        (
            bounds.get(start).copied().unwrap_or(total),
            bounds.get(end.saturating_add(1)).copied().unwrap_or(total),
        )
    }

    fn content_height(&self) -> Pixels {
        self.bounds.borrow().last().copied().unwrap_or_default()
    }

    fn max_top(&self) -> Pixels {
        (self.content_height() - self.list.viewport_bounds().size.height).max(px(0.))
    }

    fn top(&self) -> Pixels {
        let offset = self.list.logical_scroll_top();
        (self.span(offset.item_ix, offset.item_ix).0 + offset.offset_in_item).min(self.max_top())
    }

    fn row_at(&self, top: Pixels) -> ListOffset {
        let bounds = self.bounds.borrow();
        let item_ix = bounds.partition_point(|&y| y <= top).saturating_sub(1);
        ListOffset {
            item_ix,
            offset_in_item: top - bounds[item_ix],
        }
    }

    fn scroll_to(&self, top: Pixels) {
        self.list
            .scroll_to(self.row_at(top.clamp(px(0.), self.max_top())));
    }

    fn scroll_to_item(&self, row: usize, strategy: ScrollStrategy) {
        self.pending.set(Some((row, strategy)));
    }

    fn scroll_to_bottom(&self) {
        self.pending.set(None);
        self.list.scroll_to_end();
    }

    fn at_bottom(&self) -> bool {
        self.top() + self.list.viewport_bounds().size.height + px(1.) >= self.content_height()
    }
}

/// A click on a jump button scrolls there instead of cutting to it.
#[derive(Clone, Copy)]
struct Glide {
    /// The block to put at the top, or the bottom of the list.
    to: Option<u64>,
    /// Where it started, taken from the first frame.
    from: Option<Pixels>,
    since: std::time::Instant,
}

const GLIDE: std::time::Duration = std::time::Duration::from_millis(280);

#[derive(Default)]
pub(super) struct BlockList {
    glide: Option<Glide>,
    /// The pointer is on the pinned header, or on the button under it.
    pin_hover: [bool; 2],
    pin_peek: crate::motion::Peek,
    bottom_peek: crate::motion::Peek,
    pub(super) blocks: Vec<Arc<Block>>,
    revision: u64,
    pub(super) asks: Vec<super::ai::Entry>,
    collapsed: HashSet<u64>,
    /// The block opened last and when, so only its fresh rows slide in.
    fold: Option<Fold>,
    /// Rows drawn short while a block folds, with the share of their height.
    short: HashMap<usize, f32>,
    /// Screen rows the list can show, which is all a fold needs to animate.
    seen_rows: usize,
    rows: Vec<Row>,
    /// The running command and its context line.
    pub(super) live: Option<(String, String)>,
    scroll: BlockScroll,
    row_revision: u64,
    /// Find matches by block, command or output, and line.
    marks: HashMap<(u64, bool, usize), Marks>,
    links: RefCell<OutputLinks>,
    /// The word under the pointer, and whether it named a file or folder.
    pub(super) hovered_path: Option<HoveredPath>,
    /// The wait before asking the server about the hovered word.
    pub(super) hover_probe: Option<Task<()>>,
    /// Cancels the server request of the previous hovered word.
    pub(super) hover_stop: Arc<std::sync::atomic::AtomicBool>,
    /// The home folder of each SSH connection seen, and of each block's.
    session_homes: HashMap<u64, String>,
    pub(super) homes: HashMap<u64, String>,
    pub(super) menu: Option<Menu>,
    /// Text selected across the finished blocks.
    pub(super) selection: Option<Selection>,
    /// The block whose output was just copied.
    copied: Option<u64>,
    /// The block the keyboard is on.
    selected: Option<u64>,
    /// Every selected block, and where a range starts.
    picked: BTreeSet<u64>,
    anchor: Option<u64>,
    /// The block under the pointer, which shows its actions.
    hovered: Option<u64>,
    /// The block whose heading is under the pointer.
    heading: Option<u64>,
    bookmarks: HashSet<u64>,
    /// Each block's filter; a closed one keeps its options and query.
    pub(super) filters: HashMap<u64, Filter>,
    /// The inputs of the filter bars that are open.
    pub(super) filter_fields: HashMap<u64, FilterFields>,
    pub(super) sticky_off: bool,
    pub(super) status: Status,
    /// The timeline row the arrow keys are on.
    pub(super) timeline_cursor: Option<usize>,
    /// Scrolled up, so new output leaves the view where it is.
    away: Cell<bool>,
    line: Cell<Pixels>,
    /// Where the hovered block's menu button ends.
    menu_button: Rc<Cell<Point<Pixels>>>,
    /// Screen columns; zero until the pane is measured.
    cols: usize,
}

#[derive(PartialEq)]
pub(super) struct HoveredPath {
    pub block: u64,
    pub line: usize,
    pub word: Range<usize>,
    /// Set once the disk check found it.
    pub exists: bool,
}

impl BlockList {
    /// Returns whether the finished blocks changed.
    pub(super) fn update(
        &mut self,
        revision: u64,
        blocks: impl FnOnce() -> Vec<Arc<Block>>,
    ) -> bool {
        let changed = revision != self.revision;
        if changed {
            self.revision = revision;
            let first = self.blocks.first().map(|block| block.id);
            self.blocks = blocks();
            let blocks = &self.blocks;
            let kept = |id: &u64| blocks.iter().any(|b| b.id == *id);
            // Questions leave with the output they followed, or with a clear.
            let trimmed = first.is_some_and(|id| !kept(&id));
            self.asks
                .retain(|ask| !blocks.is_empty() && ask.after.map_or(!trimmed, |id| kept(&id)));
            self.collapsed.retain(kept);
            self.bookmarks.retain(kept);
            self.selected = self.selected.filter(kept);
            self.picked.retain(kept);
            self.anchor = self.anchor.filter(kept);
            self.filters.retain(|id, _| kept(id));
            self.filter_fields.retain(|id, _| kept(id));
            self.homes.retain(|id, _| kept(id));
            // A block keeps the home it first had, whatever the shell does next.
            for block in blocks {
                if let Some(home) = self.session_homes.get(&block.remote_session) {
                    self.homes.entry(block.id).or_insert_with(|| home.clone());
                }
            }
            self.marks.clear();
            self.links.get_mut().clear();
            self.hovered_path = None;
            self.menu = None;
            self.rebuild();
            self.follow();
        }
        changed
    }

    /// Remember where `~` is on an SSH connection, before its blocks arrive.
    pub(super) fn note_home(&mut self, session: u64, home: &str) {
        if session != 0
            && !home.is_empty()
            && self
                .session_homes
                .get(&session)
                .is_none_or(|old| old != home)
        {
            self.session_homes.insert(session, home.to_owned());
        }
    }

    /// A new terminal numbers its connections afresh.
    pub(super) fn forget_sessions(&mut self) {
        self.session_homes.clear();
    }

    /// The server home folder of a block, when it is known.
    pub(super) fn home(&self, block: u64) -> Option<&String> {
        self.homes.get(&block)
    }

    /// Wrap to `cols` columns; true when the rows changed.
    pub(super) fn wrap(&mut self, cols: usize) -> bool {
        if cols == self.cols {
            return false;
        }
        self.cols = cols;
        self.rebuild();
        true
    }

    pub(super) fn rebuild(&mut self) {
        let cols = self.cols;
        self.row_revision = self.row_revision.wrapping_add(1);
        self.rows.clear();
        self.short.clear();
        let asks = &self.asks;
        let asked = |after: Option<u64>| {
            asks.iter()
                .enumerate()
                .filter(move |(_, ask)| ask.after == after)
                .map(|(index, _)| Row::Ask(index))
        };
        self.rows.extend(asked(None));
        for (index, block) in self.blocks.iter().enumerate() {
            self.rows.push(Row::Gap(index));
            self.rows.push(Row::Meta(index));
            if block.command.is_empty() {
                self.rows.push(Row::Command(index, 0, 0));
            }
            for (line, text) in block.command.lines().enumerate() {
                self.rows
                    .extend(breaks(text, cols).map(|start| Row::Command(index, line, start)));
            }
            let filter = self.filters.get(&block.id).filter(|filter| filter.enabled);
            if filter.is_some() {
                // The bar is 50px, or 86px once a narrow pane wraps it.
                let height = if cols > 0 && cols < 66 { 86. } else { 50. };
                let line = self.line.get().max(px(12.));
                let count = (px(height) / line).ceil() as usize;
                self.rows.extend((0..count).map(|_| Row::Filter(index)));
            }
            let fold = self.fold.filter(|fold| fold.id == block.id);
            if fold.is_some() || !self.collapsed.contains(&block.id) {
                let start = self.rows.len();
                let lines = match filter {
                    Some(filter) => filter.lines(block),
                    None => (0..block.lines.len()).collect(),
                };
                if !lines.is_empty() {
                    self.rows.push(Row::OutputGap(index));
                }
                let mut next = 0;
                for line in lines {
                    if line != next {
                        self.rows.push(Row::FilterGap(index));
                    }
                    next = line + 1;
                    let text = &block.lines[line].text;
                    self.rows
                        .extend(breaks(text, cols).map(|start| Row::Output(index, line, start)));
                }
                if let Some(fold) = fold {
                    // Only what fits on screen moves; the rest is out of sight.
                    let whole = self.rows.len() - start;
                    let moving = match self.seen_rows {
                        0 => whole,
                        seen => whole.min(seen),
                    };
                    let shown = fold.shown() * moving as f32;
                    let keep = shown.ceil() as usize;
                    // Following the newest output, its end is what stays in view.
                    if self.away.get() {
                        self.rows.truncate(start + keep);
                    } else {
                        let gap = usize::from(keep > 0 && whole > keep);
                        self.rows.drain(start + gap..start + gap + whole - keep);
                    }
                    let part = shown.fract();
                    if part > 0. && keep > 0 {
                        self.short.insert(self.rows.len() - 1, part);
                    }
                }
            }
            let followed = index + 1 < self.blocks.len() || self.live.is_some();
            if !followed || asked(Some(block.id)).next().is_some() {
                self.rows.push(Row::Tail(index));
            }
            self.rows.extend(asked(Some(block.id)));
        }
        if let Some((command, _)) = &self.live {
            self.rows.push(Row::LiveGap);
            self.rows.push(Row::LiveMeta);
            self.rows
                .extend((0..command.lines().count()).map(Row::LiveCommand));
            self.rows.push(Row::LiveOutputGap);
        }
    }

    pub(super) fn set_live(&mut self, live: Option<(String, String)>) {
        let command = |live: &Option<(String, String)>| live.as_ref().map(|l| l.0.clone());
        let changed = command(&self.live) != command(&live);
        self.live = live;
        if changed {
            self.rebuild();
            self.follow();
        }
    }

    /// Keep the newest output in view.
    pub(super) fn follow(&self) {
        if !self.away.get() {
            self.scroll.scroll_to_bottom();
        }
    }

    /// Scroll smoothly to a block's first line, or to the bottom.
    fn glide(&mut self, to: Option<u64>, still: bool) {
        match (still, to) {
            (true, Some(id)) => self.scroll_to(id),
            (true, None) => self.jump_to_bottom(),
            (false, _) => {
                // Following the output would cut the movement short.
                self.away.set(true);
                self.glide = Some(Glide {
                    to,
                    from: None,
                    since: std::time::Instant::now(),
                });
            }
        }
    }

    /// Move one frame along the glide. Returns whether another is due.
    fn advance_glide(&mut self) -> bool {
        let Some(mut glide) = self.glide else {
            return false;
        };
        let row = match glide.to {
            Some(id) => self
                .rows
                .iter()
                .position(|row| matches!(row, Row::Meta(block) if self.blocks[*block].id == id)),
            None => None,
        };
        if glide.to.is_some() && row.is_none() {
            self.glide = None;
            return false;
        }
        let max = self.scroll.max_top();
        let target = row.map_or(max, |row| self.scroll.span(row, row).0.min(max));
        // A long way is mostly skipped, so the glide stays readable.
        let reach = self.scroll.list.viewport_bounds().size.height * 1.5;
        let from = *glide
            .from
            .get_or_insert_with(|| self.scroll.top().clamp(target - reach, target + reach));
        let delta = glide.since.elapsed().as_secs_f32() / GLIDE.as_secs_f32();
        if delta < 1. {
            self.scroll
                .scroll_to(from + (target - from) * ease_out_quint()(delta));
            self.glide = Some(glide);
            return true;
        }
        self.glide = None;
        match row {
            Some(row) => self.scroll.scroll_to_item(row, ScrollStrategy::Top),
            None => self.jump_to_bottom(),
        }
        true
    }

    #[cfg(test)]
    pub(super) fn scroll_position(&self) -> (Pixels, Pixels) {
        (self.scroll.top(), self.scroll.max_top())
    }

    #[cfg(test)]
    pub(super) fn viewport(&self) -> Bounds<Pixels> {
        self.scroll.list.viewport_bounds()
    }

    /// Move the list as a linked pane moved, stopping at either end.
    pub(super) fn scroll_by(&mut self, delta: Pixels) {
        self.glide = None;
        let top = self.scroll.top() + delta;
        if top >= self.scroll.max_top() {
            self.jump_to_bottom();
        } else {
            self.away.set(true);
            self.scroll.scroll_to(top);
        }
    }

    pub(super) fn jump_to_bottom(&self) {
        self.away.set(false);
        self.scroll.scroll_to_bottom();
    }

    fn at_bottom(&self) -> bool {
        self.scroll.at_bottom()
    }

    /// The filter narrowing a block, if its bar is open.
    pub(super) fn filter(&self, id: u64) -> Option<&Filter> {
        self.filters.get(&id).filter(|filter| filter.enabled)
    }

    pub(super) fn set_filter(&mut self, id: u64, filter: Filter) {
        let enabled = filter.enabled;
        self.filters.insert(id, filter);
        self.rebuild();
        if enabled {
            self.scroll_to(id);
        }
    }

    pub(super) fn filtered_text(&self, id: u64) -> Option<String> {
        let filter = self.filter(id)?;
        let block = self.blocks.iter().find(|b| b.id == id)?;
        let lines = filter.lines(block);
        Some(
            lines
                .into_iter()
                .map(|line| block.lines[line].text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    /// The selected block, or the newest one.
    pub(super) fn current(&self) -> Option<u64> {
        self.selected.or_else(|| self.blocks.last().map(|b| b.id))
    }

    /// Put the block's first line at the top.
    fn scroll_to(&self, id: u64) {
        let row = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::Meta(block) if self.blocks[*block].id == id));
        if let Some(row) = row {
            self.away.set(true);
            self.scroll.scroll_to_item(row, ScrollStrategy::Top);
        }
    }

    /// Scroll no further than it takes to show the block.
    fn reveal(&self, id: u64) {
        let belongs = |row: &Row| row.block().is_some_and(|b| self.blocks[b].id == id);
        let (Some(first), Some(last)) = (
            self.rows.iter().position(belongs),
            self.rows.iter().rposition(belongs),
        ) else {
            return;
        };
        let top = self.scroll.top();
        let height = self.scroll.list.viewport_bounds().size.height;
        let (start, end) = self.scroll.span(first, last);
        if start >= top && end <= top + height {
            return;
        }
        self.away.set(true);
        if start < top || end - start > height {
            self.scroll.scroll_to_item(first, ScrollStrategy::Top);
        } else {
            self.scroll.scroll_to_item(last, ScrollStrategy::Bottom);
        }
    }

    pub(super) fn select(&mut self, id: u64) {
        self.pick(id);
        self.scroll_to(id);
    }

    /// Make `id` the only selected block.
    pub(super) fn pick(&mut self, id: u64) {
        self.selected = Some(id);
        self.anchor = Some(id);
        self.picked.clear();
        self.picked.insert(id);
    }

    /// A click on a block: Shift takes the range, Cmd adds or removes.
    fn click_block(&mut self, id: u64, modifiers: Modifiers) {
        if modifiers.shift {
            self.extend_to(id);
        } else if modifiers.platform {
            if !self.picked.remove(&id) {
                self.picked.insert(id);
            }
            self.anchor = Some(id);
            self.selected = Some(id);
        } else {
            self.pick(id);
        }
    }

    fn extend_to(&mut self, id: u64) {
        let anchor = self.anchor.unwrap_or(id);
        let (from, to) = (anchor.min(id), anchor.max(id));
        self.picked = self
            .blocks
            .iter()
            .map(|block| block.id)
            .filter(|id| (from..=to).contains(id))
            .collect();
        self.anchor = Some(anchor);
        self.selected = Some(id);
    }

    pub(super) fn pick_all(&mut self) {
        self.picked = self.blocks.iter().map(|block| block.id).collect();
        self.anchor = self.blocks.first().map(|block| block.id);
        self.selected = self.blocks.last().map(|block| block.id);
    }

    pub(super) fn picked(&self) -> &BTreeSet<u64> {
        &self.picked
    }

    pub(super) fn deselect(&mut self) {
        self.selected = None;
        self.picked.clear();
    }

    fn selection_style(
        &self,
        block: u64,
        part: u8,
        line: usize,
        len: usize,
        theme: Theme,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let style = HighlightStyle {
            background_color: Some(rgba((theme.accent << 8) | 0x40).into()),
            ..Default::default()
        };
        self.selection
            .and_then(|selection| selection.range(block, part, line, len))
            .map(|range| (range, style))
            .into_iter()
            .collect()
    }

    pub(super) fn selected(&self) -> Option<u64> {
        self.selected
    }

    /// Output lines on show, which a filter narrows.
    pub(super) fn visible_lines(&self, block: &Block) -> Vec<usize> {
        match self.filter(block.id) {
            Some(filter) => filter.lines(block),
            None => (0..block.lines.len()).collect(),
        }
    }

    /// A new command: nothing selected, and follow its output.
    pub(super) fn clear_selection(&mut self) {
        self.deselect();
        self.away.set(false);
    }

    /// Cmd+Up: the previous block, starting from the newest.
    pub(super) fn select_previous(&mut self) {
        let older = self
            .blocks
            .iter()
            .map(|block| block.id)
            .rfind(|id| self.selected.is_none_or(|selected| *id < selected));
        if let Some(id) = older.or(self.selected) {
            self.pick(id);
            self.reveal(id);
        }
    }

    /// Arrow keys on a block; false once they run past the newest one.
    fn arrow(&mut self, up: bool, extend: bool) -> bool {
        let ids = self.blocks.iter().map(|block| block.id);
        let current = self.selected.unwrap_or(u64::MAX);
        let next = if up {
            ids.filter(|id| *id < current).max().or(self.selected)
        } else {
            ids.filter(|id| *id > current).min()
        };
        let Some(id) = next else {
            return false;
        };
        if extend {
            self.extend_to(id);
        } else {
            self.pick(id);
        }
        self.reveal(id);
        true
    }

    pub(super) fn scroll_to_edge(&mut self, end: bool) {
        let Some(id) = self.current() else {
            return;
        };
        let belongs = |row: &Row| row.block().is_some_and(|b| self.blocks[b].id == id);
        let row = if end {
            self.rows.iter().rposition(belongs)
        } else {
            self.rows.iter().position(belongs)
        };
        if let Some(row) = row {
            let strategy = if end {
                ScrollStrategy::Bottom
            } else {
                ScrollStrategy::Top
            };
            self.away.set(true);
            self.scroll.scroll_to_item(row, strategy);
        }
    }

    pub(super) fn bookmarked(&self, id: u64) -> bool {
        self.bookmarks.contains(&id)
    }

    fn toggle_bookmark(&mut self, id: u64) {
        if !self.bookmarks.remove(&id) {
            self.bookmarks.insert(id);
        }
    }

    pub(super) fn jump_bookmark(&mut self, forward: bool) {
        // Block ids grow with time, so they order the bookmarks.
        let from = self.selected.unwrap_or(u64::MAX);
        let ids = self.bookmarks.iter().copied();
        let next = if forward {
            ids.filter(|id| *id > from).min()
        } else {
            ids.filter(|id| *id < from).max()
        };
        if let Some(id) = next {
            self.select(id);
        }
    }

    pub(super) fn expand(&mut self, id: u64) {
        self.fold = None;
        if self.collapsed.remove(&id) {
            self.rebuild();
        }
    }

    fn toggle(&mut self, id: u64, animate: bool) {
        let opening = self.collapsed.remove(&id);
        if !opening {
            self.collapsed.insert(id);
        }
        let turn = self.fold.map_or(0, |fold| fold.turn + 1);
        self.fold = animate.then(|| Fold {
            id,
            opening,
            turn,
            since: std::time::Instant::now(),
        });
        self.rebuild();
    }

    /// Move a folding block on by a frame; true while it is still moving.
    fn advance_fold(&mut self) -> bool {
        let Some(fold) = self.fold else {
            return false;
        };
        let moving = fold.since.elapsed() < FOLD;
        if !moving {
            self.fold = None;
        }
        self.rebuild();
        moving
    }

    /// Put the running command's heading at the top.
    pub(super) fn scroll_to_live(&self) {
        let row = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::LiveMeta));
        if let Some(row) = row {
            self.away.set(true);
            self.scroll.scroll_to_item(row, ScrollStrategy::Top);
        }
    }

    pub(super) fn clear_search(&mut self) {
        self.marks.clear();
    }

    pub(super) fn set_marks(&mut self, matches: &[Match], current: usize, reveal: bool) {
        self.marks.clear();
        for (index, found) in matches.iter().enumerate() {
            self.marks
                .entry((found.block, found.command, found.line))
                .or_default()
                .push((found.range.clone(), index == current));
        }
        for marks in self.marks.values_mut() {
            marks.sort_by_key(|(range, _)| range.start);
        }
        let Some(found) = matches.get(current).filter(|_| reveal) else {
            return;
        };
        if self.collapsed.remove(&found.block) {
            self.rebuild();
        }
        let row = match_row(&self.rows, &self.blocks, found);
        if let Some(row) = row {
            self.away.set(true);
            self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
    }
}

fn match_row(rows: &[Row], blocks: &[Arc<Block>], found: &Match) -> Option<usize> {
    rows.iter().rposition(|row| match *row {
        Row::Command(b, l, start) if found.command => {
            l == found.line && blocks[b].id == found.block && start <= found.range.start
        }
        Row::Output(b, l, start) if !found.command => {
            l == found.line && blocks[b].id == found.block && start <= found.range.start
        }
        _ => false,
    })
}

/// The folder of a block for its heading, with `~` of the machine it ran on.
pub(super) fn block_place(block: &Block, homes: &HashMap<u64, String>) -> Option<String> {
    let cwd = block.cwd.as_deref()?;
    Some(if block.remote_session == 0 {
        short_path(cwd)
    } else {
        short_home(cwd, homes.get(&block.id).map_or("", String::as_str))
    })
}

/// `0.055s` or `2s`: up to three decimals, without trailing zeros.
pub(super) fn duration(seconds: f64) -> String {
    let text = format!("{seconds:.3}");
    format!("{}s", text.trim_end_matches('0').trim_end_matches('.'))
}

/// `(0.055s)`, with the exit code spelled out when the command failed.
fn status(block: &Block) -> String {
    let time = block
        .seconds
        .map_or_else(String::new, |s| format!(" ({})", duration(s)));
    match block.exit_status {
        Some(code) if code != 0 => format!("{time} · Exit {code}"),
        _ => time,
    }
}

fn mark_styles(
    marks: Option<&Marks>,
    theme: Theme,
) -> impl Iterator<Item = (Range<usize>, HighlightStyle)> {
    marks.into_iter().flatten().map(move |(range, current)| {
        let style = if *current {
            HighlightStyle {
                color: Some(rgb(theme.terminal.background).into()),
                background_color: Some(rgb(theme.accent).into()),
                ..Default::default()
            }
        } else {
            HighlightStyle {
                background_color: Some(rgba((theme.accent << 8) | 0x4d).into()),
                ..Default::default()
            }
        };
        (range.clone(), style)
    })
}

fn output_highlights(
    line: &OutputLine,
    marks: Option<&Marks>,
    chosen: Vec<(Range<usize>, HighlightStyle)>,
    links: &[Range<usize>],
    row: &Range<usize>,
    theme: Theme,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let intersects = |range: &Range<usize>| range.start < row.end && range.end > row.start;
    let first = line
        .spans
        .partition_point(|span| span.range.end <= row.start);
    let spans = line.spans[first..]
        .iter()
        .take_while(|span| span.range.start < row.end)
        .map(|span| {
            (
                span.range.clone(),
                HighlightStyle {
                    color: span.fg.map(|c| rgb(c).into()),
                    background_color: span.bg.map(|c| rgb(c).into()),
                    font_weight: span.bold.then_some(FontWeight::BOLD),
                    font_style: span.italic.then_some(FontStyle::Italic),
                    underline: span.underline.then_some(UnderlineStyle {
                        thickness: px(1.),
                        color: None,
                        wavy: false,
                    }),
                    fade_out: span.dim.then_some(0.35),
                    ..Default::default()
                },
            )
        });
    let first_link = links.partition_point(|link| link.end <= row.start);
    let linked = links[first_link..]
        .iter()
        .take_while(|link| link.start < row.end)
        .map(|range| {
            let underline = UnderlineStyle {
                thickness: px(1.),
                color: None,
                wavy: false,
            };
            let style = HighlightStyle {
                underline: Some(underline),
                ..Default::default()
            };
            (range.clone(), style)
        });
    let shown = combine_highlights(
        spans.collect::<Vec<_>>(),
        mark_styles(marks, theme)
            .filter(|(range, _)| intersects(range))
            .collect::<Vec<_>>(),
    )
    .collect::<Vec<_>>();
    let shown = combine_highlights(shown, linked.collect::<Vec<_>>()).collect::<Vec<_>>();
    combine_highlights(shown, chosen).collect()
}

/// Columns a character takes on screen; an approximation of East Asian width.
fn columns(c: char) -> usize {
    match u32::from(c) {
        0x300..=0x36f | 0x200b..=0x200f | 0xfe00..=0xfe0f => 0,
        0x1100..=0x115f
        | 0x2e80..=0xa4cf
        | 0xac00..=0xd7a3
        | 0xf900..=0xfaff
        | 0xfe30..=0xfe4f
        | 0xff00..=0xff60
        | 0xffe0..=0xffe6
        | 0x1f300..=0x1faff
        | 0x20000..=0x3fffd => 2,
        _ => 1,
    }
}

/// Where the screen row that starts at byte `start` ends.
fn row_end(text: &str, start: usize, cols: usize) -> usize {
    let mut used = 0;
    // No character is wider in columns than it is long in bytes, so most lines
    // are known to fit without being read.
    if cols > 0 && text.len() - start > cols {
        for (at, c) in text[start..].char_indices() {
            used += columns(c);
            if used > cols && at > 0 {
                return start + at;
            }
        }
    }
    text.len()
}

/// The start of every screen row of `text`; an empty line still takes one.
fn breaks(text: &str, cols: usize) -> impl Iterator<Item = usize> {
    std::iter::successors(Some(0), move |&start| {
        let end = row_end(text, start, cols);
        (end < text.len()).then_some(end)
    })
}

/// The highlights of one screen row, relative to its start.
fn within(
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    row: &Range<usize>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    highlights
        .into_iter()
        .filter_map(|(range, style)| {
            let start = range.start.max(row.start);
            let end = range.end.min(row.end);
            (start < end).then(|| (start - row.start..end - row.start, style))
        })
        .collect()
}

impl Pane {
    fn block_header(&self, index: usize, pinned: bool, cx: &mut Context<Self>) -> Div {
        let theme = Prefs::get(cx).theme;
        let sticky_enabled = Prefs::get(cx).settings.sticky_headers;
        let block = self.history.blocks[index].clone();
        let id = block.id;
        let place = block_place(&block, &self.history.homes).unwrap_or_default();
        let meta = format!("{place}{}", status(&block));
        // Only the exit code is colored.
        let failure = meta.find("· Exit").map(|at| {
            (
                at..meta.len(),
                HighlightStyle {
                    color: Some(rgb(theme.error).into()),
                    ..Default::default()
                },
            )
        });
        let shown = self.history.hovered == Some(id) || self.history.selected == Some(id);
        let filtering = self.history.filter(id).is_some();
        let sticky_off = self.history.sticky_off;
        let copied = self.history.copied == Some(id);
        let menu_button = self.history.menu_button.clone();
        let action = |name: &'static str, glyph: &'static str, label: &'static str| {
            icon_button((name, id as usize), glyph, label, theme).size(px(20.))
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .pr(px(10.))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.muted))
            .child(
                div()
                    .id(("block-fold", id as usize))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .child(StyledText::new(meta).with_highlights(failure))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.press_block(id, event.modifiers(), window, cx);
                        this.press_heading(id, pinned, cx);
                    })),
            )
            .children(
                self.history
                    .bookmarked(id)
                    .then(|| div().text_color(rgb(theme.accent)).child("◆")),
            )
            .when(shown && sticky_enabled, |row| {
                let label = if sticky_off {
                    t("Show sticky header in pane")
                } else {
                    t("Hide sticky header in pane")
                };
                row.child(
                    action("block-sticky", "pin", label)
                        .when(!sticky_off, |button| button.bg(rgb(theme.control)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.history.sticky_off = !this.history.sticky_off;
                            cx.notify();
                        })),
                )
            })
            .when(
                shown && block.exit_status.is_some_and(|code| code != 0),
                |row| {
                    let block = block.clone();
                    row.child(
                        action("block-explain", "lightbulb", t("Explain error")).on_click(
                            cx.listener(move |pane, _, window, cx| {
                                cx.stop_propagation();
                                pane.explain_ai(&block, window, cx);
                            }),
                        ),
                    )
                },
            )
            .when(
                shown && self.can_rerun(&block, cx) && self.broadcast_target().is_some(),
                |row| {
                    row.child(
                        action("block-rerun", "debug-restart", t("Rerun command")).on_click(
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.rerun(id, window, cx);
                            }),
                        ),
                    )
                },
            )
            .when(shown || filtering, |row| {
                row.child(
                    action("block-filter", "filter", t("Filter block output"))
                        .when(filtering, |button| button.bg(rgb(theme.accent_soft)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.toggle_filter(id, window, cx)
                        })),
                )
            })
            .when(shown, |row| {
                let corner = menu_button.clone();
                row.child(
                    action("block-menu", "ellipsis", t("Block actions"))
                        .relative()
                        .child(
                            canvas(
                                move |bounds, _, _| corner.set(bounds.bottom_right()),
                                |_, _, _, _| (),
                            )
                            .absolute()
                            .size_full(),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            let at = this.history.menu_button.get();
                            this.open_block_menu(id, at, None, window, cx);
                        })),
                )
                .child(
                    action(
                        "block-copy",
                        if copied { "check" } else { "copy" },
                        if copied {
                            t("Output copied")
                        } else {
                            t("Copy output")
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.copy_block(id, block.output(), cx)
                    })),
                )
            })
    }

    /// Select a block and give the output the keyboard.
    fn press_block(
        &mut self,
        id: u64,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.history.click_block(id, modifiers);
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// A click on a heading folds the block; on a pinned one it goes to the start.
    fn press_heading(&mut self, id: u64, pinned: bool, cx: &mut Context<Self>) {
        if pinned {
            self.history.scroll_to(id);
        } else {
            let animate = !cx.reduce_motion();
            self.history.toggle(id, animate);
        }
        cx.notify();
    }

    /// Copy text of a block and tick its copy button for a moment.
    pub(super) fn copy_block(&mut self, id: u64, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.history.copied = Some(id);
        cx.notify();
        cx.spawn(async move |pane, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = pane.update(cx, |pane, cx| {
                if pane.history.copied == Some(id) {
                    pane.history.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn open_block_menu(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        path: Option<Found>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.history.picked.contains(&id) {
            self.history.pick(id);
        }
        self.history.selected = Some(id);
        self.history.menu = Some(Menu {
            block: id,
            position,
            path,
            live: None,
            cursor: 0,
            restore: window.focused(cx),
        });
        // The arrows and Escape work the menu.
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// The menu of a path clicked in the output.
    pub(super) fn open_path_menu(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        path: Found,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_block_menu(id, position, Some(path), window, cx);
    }

    pub(super) fn open_live_menu(
        &mut self,
        url: Option<String>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let live = LiveMenu {
            url,
            selection: self.terminal.copy().map(Into::into),
            paste: self.terminal.bracketed_paste(),
        };
        if live.url.is_none() && live.selection.is_none() && !live.paste {
            return false;
        }
        self.history.menu = Some(Menu {
            block: 0,
            position,
            path: None,
            live: Some(live),
            cursor: 0,
            restore: window.focused(cx),
        });
        self.focus.focus(window, cx);
        cx.notify();
        true
    }

    fn close_block_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.history.menu.take() {
            if let Some(focus) = menu.restore {
                focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    /// The rows of the open menu: label, enabled, separator above, action.
    fn menu_items(&self, menu: &Menu, cx: &App) -> Vec<Item> {
        let mut items = Vec::new();
        let mut item = |label, enabled, separated, run: Run| {
            items.push(Item {
                label,
                enabled,
                separated,
                run,
            });
        };
        if let Some(live) = &menu.live {
            if let Some(url) = live.url.clone() {
                item(
                    t("Open link in browser"),
                    true,
                    false,
                    Box::new(move |_, _, cx| cx.open_url(&url)),
                );
            }
            if let Some(text) = &live.selection {
                let text = text.clone();
                item(
                    t("Copy selection"),
                    true,
                    false,
                    Box::new(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                    }),
                );
            }
            if live.paste {
                item(
                    t("Paste"),
                    true,
                    false,
                    Box::new(|pane, _, cx| pane.paste_clipboard(cx)),
                );
            }
            return items;
        }
        if let Some(Found {
            path,
            folder,
            session,
        }) = menu.path.clone()
        {
            let shown = path.clone();
            // A server path is only good on the connection that has it, and its
            // preview only reads under the current folder.
            let remote = session != 0;
            let target = remote
                .then(|| self.remote_tools())
                .flatten()
                .filter(|_| self.terminal.shell_context().remote_session == session);
            if remote && target.is_none() {
                return items;
            }
            if !folder && let Some(file) = path.to_str().map(str::to_owned) {
                item(
                    t("Preview file"),
                    target.is_none_or(|target| path.starts_with(target.cwd())),
                    false,
                    Box::new(move |_, window, cx| {
                        window.dispatch_action(
                            Box::new(crate::workspace::PreviewPath(file.clone())),
                            cx,
                        )
                    }),
                );
            }
            if folder && let Some(target) = path.to_str().map(str::to_owned) {
                item(
                    t("cd folder"),
                    self.composer_ready(),
                    false,
                    Box::new(move |pane, window, cx| pane.change_directory(&target, window, cx)),
                );
            } else if !remote {
                item(
                    t("Open file"),
                    true,
                    false,
                    Box::new(move |_, _, cx| cx.open_with_system(&path)),
                );
            }
            if !remote {
                item(
                    t(if cfg!(target_os = "linux") {
                        "Show in file manager"
                    } else {
                        "Show in Finder"
                    }),
                    true,
                    false,
                    Box::new(move |_, _, cx| cx.reveal_path(&shown)),
                );
            }
            return items;
        }
        let id = menu.block;
        let chosen: Vec<&Arc<Block>> = self
            .history
            .blocks
            .iter()
            .filter(|block| self.history.picked.contains(&block.id) || block.id == id)
            .collect();
        let many = chosen.len() > 1;
        let join = |text: &dyn Fn(&Block) -> String| {
            chosen
                .iter()
                .map(|block| text(block))
                .collect::<Vec<_>>()
                .join("\n")
        };
        if let Some(block) = chosen
            .first()
            .filter(|block| !many && block.exit_status.is_some_and(|exit| exit != 0))
        {
            let block = (*block).clone();
            item(
                t("Explain error"),
                true,
                false,
                Box::new(move |this, window, cx| this.explain_ai(&block, window, cx)),
            );
        }
        let commands = join(&|block| block.command.clone());
        let can_save = !chosen.is_empty()
            && commands.len() <= 65536
            && chosen.iter().all(|block| {
                runbook_command(&block.command)
                    && !block
                        .command
                        .split_whitespace()
                        .any(|word| super::attach::agent_named(word, None).is_some())
                    && super::attach::custom_agent(
                        &block.command,
                        &Prefs::get(cx).settings.agent_commands,
                    )
                    .is_none()
            });
        let runbook = can_save.then(|| chosen.iter().map(|block| block.command.clone()).collect());
        let outputs = join(&Block::output);
        let both = join(&|block| format!("{}\n{}", block.command, block.output()));
        let reusable = chosen
            .iter()
            .map(|block| block.command.as_str())
            .filter(|command| !command.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let copy = |text: String| -> Run {
            Box::new(move |this, _, cx| this.copy_block(id, text.clone(), cx))
        };
        let selected = self.selected_text();
        item(
            t("Copy selection"),
            selected.is_some(),
            false,
            copy(selected.unwrap_or_default()),
        );
        item(
            t("Copy command"),
            chosen.iter().all(|block| !block.command.is_empty()),
            false,
            copy(commands),
        );
        item(t("Copy output"), true, false, copy(outputs));
        item(t("Copy command and output"), true, false, copy(both));
        item(
            if self.history.sticky_off {
                t("Show sticky header in pane")
            } else {
                t("Hide sticky header in pane")
            },
            // Filled in by the view, which knows the setting.
            true,
            true,
            Box::new(|this, _, _| this.history.sticky_off = !this.history.sticky_off),
        );
        item(
            t("Jump to command start"),
            true,
            false,
            Box::new(move |this, _, cx| this.history.glide(Some(id), cx.reduce_motion())),
        );
        let saved = chosen
            .first()
            .map(|block| block.command.clone())
            .filter(|command| !many && !command.is_empty());
        item(
            t("Save command"),
            saved.is_some(),
            false,
            Box::new(move |_, window, cx| {
                if let Some(command) = saved.clone() {
                    window
                        .dispatch_action(Box::new(crate::workspace::SaveBlockCommand(command)), cx)
                }
            }),
        );
        item(
            t("Save commands as note…"),
            can_save,
            false,
            Box::new(move |_, window, cx| {
                if let Some(commands) = runbook {
                    window.dispatch_action(Box::new(crate::workspace::SaveRunbook(commands)), cx);
                }
            }),
        );
        let rerun = !many
            && chosen
                .first()
                .is_some_and(|block| self.can_rerun(block, cx));
        item(
            t("Rerun command"),
            rerun && self.broadcast_target().is_some(),
            true,
            Box::new(move |this, window, cx| this.rerun(id, window, cx)),
        );
        item(
            if many {
                t("Reuse selected commands")
            } else {
                t("Reuse command")
            },
            self.composer_ready() && !reusable.is_empty(),
            false,
            Box::new(move |this, window, cx| {
                this.set_draft(&reusable, window, cx);
                this.composer.focus_handle(cx).focus(window, cx);
            }),
        );
        item(
            if self.history.bookmarked(id) {
                t("Remove block bookmark")
            } else {
                t("Bookmark block")
            },
            true,
            false,
            Box::new(move |this, _, _| this.history.toggle_bookmark(id)),
        );
        let filtering = self.history.filter(id).is_some();
        item(
            if filtering {
                t("Hide block filter")
            } else {
                t("Filter block output")
            },
            true,
            true,
            Box::new(move |this, window, cx| this.toggle_filter(id, window, cx)),
        );
        item(
            if many {
                t("Find in selected blocks")
            } else {
                t("Find in block")
            },
            true,
            false,
            Box::new(move |this, window, cx| this.find_in_block(id, window, cx)),
        );
        items
    }

    fn enabled_items(&self, menu: &Menu, cx: &App) -> Vec<Item> {
        let mut items = self.menu_items(menu, cx);
        if !Prefs::get(cx).settings.sticky_headers {
            for item in &mut items {
                if item.label.ends_with("sticky header in pane") {
                    item.enabled = false;
                }
            }
        }
        items
    }

    fn run_menu_item(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.history.menu.clone() else {
            return;
        };
        let mut items = self.enabled_items(&menu, cx);
        if items.get(index).is_some_and(|item| item.enabled) {
            let item = items.swap_remove(index);
            self.close_block_menu(window, cx);
            (item.run)(self, window, cx);
            cx.notify();
        }
    }

    /// Keys the output handles before the shell does; true when taken.
    pub(super) fn block_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        let held = key.modifiers;
        let plain = !held.platform && !held.control && !held.alt;
        if let Some(menu) = self.history.menu.clone() {
            let items = self.enabled_items(&menu, cx);
            let enabled: Vec<usize> = (0..items.len()).filter(|i| items[*i].enabled).collect();
            let at = enabled.iter().position(|i| *i == menu.cursor).unwrap_or(0);
            match key.key.as_str() {
                "up" | "down" if !enabled.is_empty() => {
                    let step = if key.key == "up" {
                        enabled.len() - 1
                    } else {
                        1
                    };
                    let cursor = enabled[(at + step) % enabled.len()];
                    if let Some(menu) = &mut self.history.menu {
                        menu.cursor = cursor;
                    }
                    cx.notify();
                }
                "enter" | "space" => {
                    if let Some(index) = enabled.get(at) {
                        self.run_menu_item(*index, window, cx);
                    }
                }
                "escape" | "tab" => self.close_block_menu(window, cx),
                _ => {}
            }
            return true;
        }
        if !self.showing_blocks() {
            return false;
        }
        if self.history.picked.is_empty() {
            // Enter on the output goes to the newest output and the composer.
            if key.key == "enter" && !held.modified() {
                self.history.jump_to_bottom();
            }
            return false;
        }
        match key.key.as_str() {
            "up" | "down" if plain => {
                if !self.history.arrow(key.key == "up", held.shift) {
                    self.leave_blocks(window, cx);
                }
            }
            "escape" if plain => self.leave_blocks(window, cx),
            "c" if held.platform && self.selected_text().is_none() => {
                let text = self
                    .history
                    .blocks
                    .iter()
                    .filter(|block| self.history.picked.contains(&block.id))
                    .map(|block| block.output().trim_end_matches('\n').to_owned())
                    .collect::<Vec<_>>()
                    .join("\n");
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            "enter" if !held.modified() && self.composer_ready() => {
                self.leave_blocks(window, cx);
                self.history.jump_to_bottom();
            }
            // Typing goes to the composer.
            _ if plain && self.composer_ready() => {
                let Some(typed) = key.key_char.clone().filter(|_| key.key != "enter") else {
                    return false;
                };
                if typed.chars().any(char::is_control) {
                    return false;
                }
                self.leave_blocks(window, cx);
                self.history.jump_to_bottom();
                self.compose(&typed, window, cx);
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn leave_blocks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history.deselect();
        if self.composer_ready() {
            self.composer.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn block_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.history.menu.clone()?;
        let theme = Prefs::get(cx).theme;
        let items = self.enabled_items(&menu, cx);
        let cursor = if items.get(menu.cursor).is_some_and(|item| item.enabled) {
            menu.cursor
        } else {
            items.iter().position(|item| item.enabled).unwrap_or(0)
        };
        let rows = items
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                div()
                    .flex()
                    .flex_col()
                    .when(item.separated, |group| {
                        group.child(div().h(px(1.)).mx(px(3.)).my(px(4.)).bg(rgb(theme.line)))
                    })
                    .child(
                        div()
                            .id(("block-menu-item", index))
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(4.))
                            .when(!item.enabled, |row| row.opacity(0.4))
                            .when(item.enabled && index == cursor, |row| {
                                row.bg(rgb(theme.accent_soft))
                            })
                            .when(item.enabled, |row| {
                                row.cursor_pointer()
                                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                        if let Some(menu) = &mut this.history.menu
                                            && menu.cursor != index
                                        {
                                            menu.cursor = index;
                                            cx.notify();
                                        }
                                    }))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.run_menu_item(index, window, cx);
                                    }))
                            })
                            .child(item.label),
                    )
            })
            .collect::<Vec<_>>();
        let panel = div()
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(170.))
            .p(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .shadow(vec![BoxShadow {
                color: rgba(0x00000066).into(),
                offset: point(px(0.), px(8.)),
                blur_radius: px(32.),
                spread_radius: px(0.),
                inset: false,
            }])
            .font_family(".SystemUIFont")
            .text_size(ui_text(12.))
            .line_height(ui_text(17.))
            .text_color(rgb(theme.text))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.history.menu = None;
                cx.notify();
            }))
            .children(rows);
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(px(4.))
                    .child(panel.menu_in("block-menu")),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// Mouse selection over one line of text.
    fn text_row(
        &self,
        row: Stateful<Div>,
        at: Pos,
        layout: TextLayout,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let spot = move |layout: &TextLayout, position: Point<Pixels>| {
            let byte = match layout.index_for_position(position) {
                Ok(byte) | Err(byte) => byte,
            };
            Pos {
                byte: at.byte + byte,
                ..at
            }
        };
        let (moved, released, menu) = (layout.clone(), layout.clone(), layout.clone());
        // The pointer is on a glyph only when the layout finds it exactly.
        let over = move |layout: &TextLayout, position: Point<Pixels>| {
            let byte = layout.index_for_position(position).ok()?;
            Some(Pos {
                byte: at.byte + byte,
                ..at
            })
        };
        let pointed = self
            .history
            .hovered_path
            .as_ref()
            .is_some_and(|path| path.exists && path.block == at.block && path.line == at.line);
        let (id, row_byte) = (at.block, at.byte);
        row.cursor_text()
            .when(at.part == 1 && pointed, |row| row.cursor_pointer())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.press_text(spot(&layout, event.position), event, cx)
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    this.drag_text(spot(&moved, event.position), cx);
                } else if at.part == 1 {
                    this.hover_path(over(&moved, event.position), cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                    let at = spot(&released, event.position);
                    // A path's menu hangs under its first character.
                    let anchor = over(&released, event.position)
                        .and_then(|over| this.path_word(over))
                        .and_then(|word| {
                            // A wrapped path starts on an earlier row; hang from this one.
                            released.position_for_index(word.start.saturating_sub(row_byte))
                        })
                        .map(|start| point(start.x, start.y + released.line_height()));
                    this.release_text(at, anchor, event, window, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let position = event.position;
                    this.open_block_menu(id, position, None, window, cx);
                    // A path under the pointer gets its own menu once it is found.
                    if this.selected_text().is_none()
                        && let Some(at) = over(&menu, position)
                    {
                        this.with_path(at, Default::default(), cx, move |this, path, cx| {
                            if let Some(open) = &mut this.history.menu {
                                open.path = Some(path);
                                open.cursor = 0;
                                cx.notify();
                            }
                        });
                    }
                }),
            )
    }

    /// The edge color and fill of a block's rows.
    fn block_paint(&self, index: usize, theme: Theme) -> (Rgba, Option<Rgba>) {
        let block = &self.history.blocks[index];
        let picked = self.history.picked.contains(&block.id);
        let edge = if block.exit_status.is_some_and(|code| code != 0) {
            rgb(theme.error)
        } else if picked {
            rgb(theme.accent)
        } else {
            rgba(0)
        };
        // A light wash: the edge bar already marks the block.
        let fill = if picked {
            rgba((theme.accent << 8) | 0x1f)
        } else {
            card_fill(theme, false)
        };
        (edge, Some(fill))
    }

    /// `block_paint`, with the soft fill of the block under the pointer.
    fn block_fill(&self, index: usize, theme: Theme) -> (Rgba, Option<Rgba>) {
        let (edge, fill) = self.block_paint(index, theme);
        let hovered = self.history.hovered == Some(self.history.blocks[index].id);
        if hovered && !self.history.picked.contains(&self.history.blocks[index].id) {
            return (edge, Some(card_fill(theme, true)));
        }
        (edge, fill)
    }

    /// A card sizes itself; its height is reported back for the scroll math.
    fn ask_row(&self, row: usize, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let ask = &self.history.asks[index];
        let (id, known) = (ask.id, ask.height);
        let pane = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, _, cx| {
                let height = bounds.size.height;
                if (height - known).abs() < px(0.5) {
                    return;
                }
                cx.defer(move |cx| {
                    let _ = pane.update(cx, |pane, cx| {
                        if let Some(ask) = pane.history.asks.iter_mut().find(|ask| ask.id == id) {
                            ask.height = height;
                            pane.history.row_revision = pane.history.row_revision.wrapping_add(1);
                            cx.notify();
                        }
                    });
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div()
            .id(("block-row", row))
            .w_full()
            .relative()
            .py(px(10.))
            .child(
                div()
                    .absolute()
                    .top(px(4.))
                    .bottom(px(4.))
                    .left(px(INSET))
                    .right(px(INSET))
                    .rounded(px(crate::ui::CARD_RADIUS))
                    .border_1()
                    .border_color(rgba((Prefs::get(cx).theme.accent << 8) | 0x33))
                    .bg(card_fill(Prefs::get(cx).theme, false)),
            )
            .child(self.ai_card(index, cx))
            .child(measure)
    }

    fn block_row(&self, index: usize, height: Pixels, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Prefs::get(cx).theme;
        let row = self.history.rows[index];
        if let Row::Ask(ask) = row {
            return self.ask_row(index, ask, cx);
        }
        let Some(position) = row.block() else {
            return self.live_row(index, row, height, cx);
        };
        let id = self.history.blocks[position].id;
        let base = div()
            .id(("block-row", index))
            .relative()
            .h(height)
            .w_full()
            .whitespace_nowrap()
            .overflow_hidden();
        // The gap is the end of one block, the divider, and the start of the next.
        if matches!(row, Row::Gap(_)) {
            let previous = index
                .checked_sub(1)
                .and_then(|at| self.history.rows[at].block());
            let (edge, fill) = self.block_fill(position, theme);
            return base
                .flex()
                .flex_col()
                .justify_end()
                .children(previous.map(|previous| {
                    let (edge, fill) = self.block_fill(previous, theme);
                    block_end(false, edge, fill).absolute().top_0().left_0()
                }))
                .child(block_end(true, edge, fill));
        }
        let (edge, fill) = self.block_fill(position, theme);
        if matches!(row, Row::Tail(_)) {
            return base.child(block_end(false, edge, fill));
        }
        let element = base
            .px(PAD)
            .children(fill.map(|fill| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(INSET))
                    .right(px(INSET))
                    .bg(fill)
            }))
            .child(edge_bar(edge));
        // The filter bar lies over these rows, so they take no clicks.
        if matches!(row, Row::Filter(_) | Row::OutputGap(_)) {
            return element;
        }
        let element = element
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.press_block(id, event.modifiers(), window, cx)
            }))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                let heading = matches!(row, Row::Meta(_) | Row::Command(..)).then_some(id);
                if !matches!(row, Row::Output(..)) {
                    this.hover_path(None, cx);
                }
                if this.history.hovered != Some(id) || this.history.heading != heading {
                    this.history.hovered = Some(id);
                    this.history.heading = heading;
                    cx.notify();
                }
            }));
        match row {
            Row::Meta(block) => element.child(self.block_header(block, false, cx)),
            Row::Command(block, line, start) => {
                let block = &self.history.blocks[block];
                if block.command.is_empty() {
                    return element
                        .text_color(rgb(theme.muted))
                        .child(t("Background output"));
                }
                let text = block
                    .command
                    .lines()
                    .nth(line)
                    .unwrap_or_default()
                    .to_owned();
                let shown = start..row_end(&text, start, self.history.cols);
                let marks = self.history.marks.get(&(id, true, line));
                let chosen = self.history.selection_style(id, 0, line, text.len(), theme);
                let highlights =
                    combine_highlights(mark_styles(marks, theme).collect::<Vec<_>>(), chosen)
                        .collect::<Vec<_>>();
                let styled = StyledText::new(text[shown.clone()].to_owned())
                    .with_highlights(within(highlights, &shown));
                let at = Pos {
                    block: id,
                    part: 0,
                    line,
                    byte: start,
                };
                let element = self.text_row(element, at, styled.layout().clone(), cx);
                let foldable = line == 0 && start == 0 && !block.lines.is_empty();
                let folded = self.history.collapsed.contains(&id);
                let glyph = if folded {
                    "chevron-right"
                } else {
                    "chevron-down"
                };
                element.child(
                    div()
                        .id(("block-command", index))
                        .relative()
                        .font_weight(FontWeight::SEMIBOLD)
                        .size_full()
                        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                            // A drag or a modified click selects; only a plain one folds.
                            if event.click_count() == 1
                                && !event.modifiers().modified()
                                && this.selected_text().is_none()
                            {
                                this.press_heading(id, false, cx);
                            }
                        }))
                        .children(foldable.then(|| {
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .h_full()
                                .flex()
                                .items_center()
                                .child(match self.history.fold.filter(|fold| fold.id == id) {
                                    Some(fold) => icon(glyph, 14., theme.secondary)
                                        .with_animation(
                                            ("fold-turn", fold.turn),
                                            timing(FOLD.as_millis() as u64),
                                            move |svg, delta| {
                                                // From where it pointed before.
                                                let from = if fold.opening { -1. } else { 1. };
                                                svg.with_transformation(Transformation::rotate(
                                                    radians(
                                                        from * std::f32::consts::FRAC_PI_2
                                                            * (1. - delta),
                                                    ),
                                                ))
                                            },
                                        )
                                        .into_any_element(),
                                    None => icon(glyph, 14., theme.secondary).into_any_element(),
                                })
                        }))
                        .child(div().when(foldable, |text| text.pl(px(18.))).child(styled)),
                )
            }
            Row::FilterGap(_) => element.text_color(rgb(theme.muted)).child("⋯"),
            Row::Output(block, line, start) => {
                let value = &self.history.blocks[block].lines[line];
                let shown = start..row_end(&value.text, start, self.history.cols);
                let chosen = self
                    .history
                    .selection_style(id, 1, line, value.text.len(), theme);
                let mut cached = self.history.links.borrow_mut();
                let links = cached
                    .entry((id, line))
                    .or_insert_with(|| links(&value.text));
                // A path under the pointer is underlined like a link.
                let mut links = links.clone();
                if let Some(path) = &self.history.hovered_path
                    && path.exists
                    && path.block == id
                    && path.line == line
                {
                    let index = links.partition_point(|link| link.start < path.word.start);
                    links.insert(index, path.word.clone());
                }
                let highlights = output_highlights(
                    value,
                    self.history.marks.get(&(id, false, line)),
                    chosen,
                    &links,
                    &shown,
                    theme,
                );
                drop(cached);
                let styled = StyledText::new(value.text[shown.clone()].to_owned())
                    .with_highlights(within(highlights, &shown));
                let at = Pos {
                    block: id,
                    part: 1,
                    line,
                    byte: start,
                };
                let row = self.text_row(element, at, styled.layout().clone(), cx);
                row.child(styled)
            }
            _ => element,
        }
    }

    fn live_row(
        &self,
        index: usize,
        row: Row,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = Prefs::get(cx).theme;
        let element = div()
            .id(("block-row", index))
            .h(height)
            .w_full()
            .px(px(14.))
            .whitespace_nowrap()
            .overflow_hidden();
        let Some((command, meta)) = &self.history.live else {
            return element;
        };
        let jump = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| {
            this.history.scroll_to_live();
            cx.notify();
        });
        match row {
            Row::LiveGap => {
                let last = self.history.blocks.len().checked_sub(1);
                let after_block = index
                    .checked_sub(1)
                    .and_then(|at| self.history.rows[at].block())
                    == last;
                element
                    .px_0()
                    .relative()
                    .children(last.filter(|_| after_block).map(|block| {
                        let (edge, fill) = self.block_fill(block, theme);
                        block_end(false, edge, fill)
                    }))
                    .child(
                        div()
                            .absolute()
                            .left(PAD)
                            .right(PAD)
                            .top(px(PAD_Y + 4.))
                            .h(px(1.))
                            .bg(rgb(theme.line)),
                    )
            }
            Row::LiveMeta => element
                .cursor_pointer()
                .on_click(jump)
                .text_size(ui_text(11.))
                .text_color(rgb(theme.muted))
                .child(meta.clone()),
            Row::LiveCommand(line) => element
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .on_click(jump)
                .child(command.lines().nth(line).unwrap_or_default().to_owned()),
            _ => element,
        }
    }

    /// The header pinned over the list once its own has scrolled away.
    fn pinned_header(
        &self,
        first: usize,
        line_height: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let theme = Prefs::get(cx).theme;
        let panel = div()
            .id("pinned-panel")
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.history.pin_hover[0] = *hovered;
                cx.notify();
            }))
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .pb(px(6.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.terminal.background));
        let Some(block) = self.history.rows.get(first)?.block() else {
            let (command, meta) = self.history.live.clone()?;
            return Some(
                panel.child(
                    div()
                        .id("pinned-live")
                        .px(px(14.))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.history.scroll_to_live();
                            cx.notify();
                        }))
                        .child(
                            div()
                                .h(line_height)
                                .text_size(ui_text(11.))
                                .text_color(rgb(theme.muted))
                                .child(meta),
                        )
                        .child(
                            div()
                                .h(line_height)
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(command.lines().next().unwrap_or_default().to_owned()),
                        ),
                ),
            );
        };
        let id = self.history.blocks[block].id;
        let open = !self.history.collapsed.contains(&id);
        let jumpable = open && !self.history.blocks[block].lines.is_empty();
        let command = self.history.blocks[block]
            .command
            .lines()
            .next()
            .unwrap_or(t("Background output"))
            .to_owned();
        let filtering = self.history.filter(id).is_some();
        let (edge, fill) = self.block_paint(block, theme);
        Some(
            panel
                .child(
                    div()
                        .id("pinned-block")
                        .pl(px(12.))
                        .pr(px(14.))
                        .border_l_2()
                        .border_color(edge)
                        .when_some(fill, |header, fill| header.bg(fill))
                        .on_mouse_move(cx.listener(move |this, _, _, cx| {
                            if this.history.hovered != Some(id) {
                                this.history.hovered = Some(id);
                                cx.notify();
                            }
                        }))
                        .child(
                            div()
                                .h(line_height)
                                .child(self.block_header(block, true, cx)),
                        )
                        .child(
                            div()
                                .id("pinned-command")
                                .h(line_height)
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .cursor_pointer()
                                .child(command)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.press_block(id, Modifiers::default(), window, cx);
                                    this.press_heading(id, true, cx);
                                })),
                        )
                        .children(filtering.then(|| self.render_filter(id, cx)).flatten()),
                )
                .children((jumpable && self.history.pin_peek.present()).then(|| {
                    let pill = floating_pill(
                        "block-jump",
                        "chevron-up",
                        t("Jump to command start"),
                        theme,
                    )
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        this.history.pin_hover[1] = *hovered;
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history.glide(Some(id), cx.reduce_motion());
                        cx.notify();
                    }));
                    // The pill comes out from under the header's edge.
                    div()
                        .absolute()
                        .bottom(px(-34.))
                        .left_0()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .h(px(34.))
                                .px(px(8.))
                                .pt(px(4.))
                                .overflow_hidden()
                                .child(self.history.pin_peek.wrap(pill, px(-34.))),
                        )
                })),
        )
    }

    /// `below` is the height of the live grid under the list while a command runs.
    pub(super) fn render_blocks(
        &mut self,
        line_height: Pixels,
        below: Option<Pixels>,
        // The live grid's font, so finished output keeps its weight and ligatures.
        font: Font,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let prefs = Prefs::get(cx);
        let theme = prefs.theme;
        let sticky_headers = prefs.settings.sticky_headers;
        let size = prefs.font_size();
        let count = self.history.rows.len();
        self.history.line.set(line_height);
        let pin = sticky_headers && !self.history.sticky_off;
        let viewport = self.history.scroll.list.viewport_bounds().size.height;
        self.history.seen_rows = (viewport / line_height).ceil() as usize;
        if self.history.advance_fold() {
            window.request_animation_frame();
        }
        let scroll = &self.history.scroll;
        scroll.sync(
            &self.history.rows,
            &self.history.asks,
            &self.history.short,
            self.history.row_revision,
            line_height,
            pin,
        );
        if !self.history.away.get() {
            scroll.scroll_to_bottom();
        }
        if self.history.advance_glide() {
            window.request_animation_frame();
        }
        let scroll = &self.history.scroll;
        let top = scroll.top();
        let offset = scroll.row_at(top);
        let first = offset.item_ix.min(count.saturating_sub(1));
        let jump = self.history.away.get()
            && !scroll.at_bottom()
            && self.history.glide.is_none_or(|glide| glide.to.is_some());
        self.history.bottom_peek.set(jump);
        let hover = self.history.pin_hover;
        self.history.pin_peek.set(hover[0] || hover[1]);
        let header_above = match self.history.rows.get(first) {
            None | Some(Row::Gap(_) | Row::Ask(_) | Row::LiveGap) => false,
            Some(Row::Meta(_) | Row::LiveMeta) => offset.offset_in_item > px(0.),
            _ => true,
        };
        let sticky = (pin && top > px(0.) && header_above)
            .then(|| self.pinned_header(first, line_height, cx))
            .flatten();
        if sticky.is_none() {
            self.history.pin_hover = [false; 2];
        }
        let scroll = &self.history.scroll;
        // Unless pinned, the filter bar lies over the rows kept for it.
        let pinned_block = sticky
            .is_some()
            .then(|| self.history.rows.get(first).and_then(|row| row.block()))
            .flatten();
        let bars: Vec<(usize, u64)> = if self.history.filter_fields.is_empty() {
            Vec::new()
        } else {
            let rows = &self.history.rows;
            (0..rows.len())
                .filter(|&at| {
                    matches!(rows[at], Row::Filter(_))
                        && (at == 0 || !matches!(rows[at - 1], Row::Filter(_)))
                })
                .filter_map(|at| Some((at, self.history.blocks.get(rows[at].block()?)?.id)))
                .filter(|(at, _)| self.history.rows[*at].block() != pinned_block)
                .collect()
        };
        let filters: Vec<Div> = bars
            .into_iter()
            .filter_map(|(at, id)| {
                Some(
                    div()
                        .absolute()
                        .top(scroll.span(at, at).0 - top)
                        .left_0()
                        .w_full()
                        .pl(px(14.))
                        .pr(px(14.))
                        .child(self.render_filter(id, cx)?),
                )
            })
            .collect();
        let pane = cx.entity().downgrade();
        scroll.list.set_scroll_handler(move |_, _, cx| {
            let pane = pane.clone();
            // The list's scroll state becomes readable after this callback returns.
            cx.defer(move |cx| {
                let _ = pane.update(cx, |pane, cx| {
                    // Scrolling by hand takes over from a glide.
                    pane.history.glide = None;
                    pane.history.away.set(!pane.history.at_bottom());
                    cx.notify();
                });
            });
        });
        let pane = cx.entity();
        let list = list(scroll.list.clone(), move |index, _, cx| {
            pane.update(cx, |pane, cx| {
                let height = pane.history.rows[index].height(line_height, pin)
                    * pane.history.short.get(&index).copied().unwrap_or(1.);
                pane.block_row(index, height, cx).into_any_element()
            })
        })
        .w_full()
        .h(scroll.content_height())
        .max_h_full()
        .min_h_0();
        let list = div()
            .relative()
            .w_full()
            .min_h_0()
            .max_h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(list)
            .children(filters);
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom(below.unwrap_or_default())
            .occlude()
            .flex()
            .flex_col()
            .justify_end()
            .map(|area| match below {
                // The pane's own background shows through above the live grid.
                Some(_) => area.overflow_hidden(),
                None => area.pb(px(4.)),
            })
            .id("block-list")
            .on_scroll(cx.listener(|this, event, _, cx| this.blocks_wheel(event, cx)))
            // A click on the empty space around the blocks drops the selection.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    let rows = this.history.scroll.list.viewport_bounds();
                    if event.position.y < rows.top() || event.position.y >= rows.bottom() {
                        this.history.deselect();
                        this.history.selection = None;
                        cx.notify();
                    }
                }),
            )
            // Also hidden from the pane: a click anywhere here moves focus to it.
            // Runs after the rows, so focus they already took stays.
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                if !this.focus.contains_focused(window, cx) {
                    this.input_focus(cx).focus(window, cx);
                }
            }))
            // The list hides the pane behind it from the mouse, so it takes drops itself.
            .on_drop(cx.listener(Self::drop_external))
            .on_drop(cx.listener(Self::drop_explorer))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let dragging = this.history.selection.is_some_and(|s| s.dragging)
                    && event.pressed_button == Some(MouseButton::Left);
                if !dragging {
                    return;
                }
                let scroll = &this.history.scroll;
                let bounds = scroll.list.viewport_bounds();
                let step = if event.position.y < bounds.top() + line_height {
                    -line_height
                } else if event.position.y > bounds.bottom() - line_height {
                    line_height
                } else {
                    return;
                };
                scroll.scroll_to(scroll.top() + step);
                this.history.away.set(!scroll.at_bottom());
                cx.notify();
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered {
                    this.hover_path(None, cx);
                }
                if !hovered && this.history.hovered.take().is_some() {
                    this.history.heading = None;
                    cx.notify();
                }
            }))
            .text_color(rgb(theme.terminal.foreground))
            .font(font)
            .text_size(size)
            .line_height(line_height)
            .child(list)
            .children(sticky)
            .children(self.history.bottom_peek.present().then(|| {
                let pill = floating_pill("jump-bottom", "chevron-down", t("Jump to bottom"), theme)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.history.glide(None, cx.reduce_motion());
                        cx.notify();
                    }));
                // Clipped at the bottom edge, which it slides out of.
                div()
                    .absolute()
                    .right(px(8.))
                    .bottom_0()
                    .px(px(8.))
                    .pt(px(6.))
                    .pb(px(10.))
                    .overflow_hidden()
                    .child(self.history.bottom_peek.wrap(pill, px(40.)))
            }))
            .into_any_element()
    }
}

type Run = Box<dyn FnOnce(&mut Pane, &mut Window, &mut Context<Pane>)>;

struct Item {
    label: &'static str,
    enabled: bool,
    separated: bool,
    run: Run,
}

#[cfg(test)]
mod tests {
    // Not `*`: GPUI's prelude has its own `test`.
    use super::{Arc, Block, Match, Row, breaks, match_row, row_end};

    #[test]
    fn runbook_omits_private_commands_and_credential_arguments() {
        assert!(super::runbook_command("make test"));
        for command in [
            " hidden",
            "API_KEY=example curl host",
            "psql postgres://user:test@db",
            "tool --password example",
            "curl -H 'Authorization: Bearer test'",
        ] {
            assert!(!super::runbook_command(command));
        }
    }

    #[test]
    fn block_spacing_keeps_the_scroll_anchor_in_the_same_logical_row() {
        let rows = [
            Row::Gap(0),
            Row::Meta(0),
            Row::Command(0, 0, 0),
            Row::OutputGap(0),
            Row::Output(0, 0, 0),
        ];
        let scroll = super::BlockScroll::default();
        let line = gpui::px(18.);
        scroll.sync(&rows, &[], &Default::default(), 1, line, true);
        let (start, end) = scroll.span(4, 4);
        assert_eq!((start, end), (gpui::px(59.), gpui::px(77.)));
        assert_eq!(scroll.row_at(start + gpui::px(3.)).item_ix, 4);
        scroll.sync(&rows, &[], &Default::default(), 1, line, false);
        assert_eq!(scroll.span(4, 4).0, gpui::px(57.));
    }

    #[test]
    fn wraps_by_screen_columns() {
        assert_eq!(breaks("", 4).collect::<Vec<_>>(), [0]);
        assert_eq!(breaks("abcdefghij", 4).collect::<Vec<_>>(), [0, 4, 8]);
        // A wide character never straddles two rows.
        assert_eq!(row_end("abc漢d", 0, 4), 3);
        assert_eq!(breaks("abcd", 0).collect::<Vec<_>>(), [0]);
    }

    #[test]
    fn find_reveals_the_screen_row_containing_the_match() {
        let blocks = [Arc::new(Block {
            id: 1,
            command: String::new(),
            cwd: None,
            remote_session: 0,
            exit_status: None,
            seconds: None,
            lines: Vec::new(),
        })];
        let rows = [
            Row::Output(0, 0, 0),
            Row::Output(0, 0, 40),
            Row::Output(0, 0, 80),
            Row::Output(0, 1, 0),
        ];
        let found = Match {
            block: 1,
            command: false,
            line: 0,
            range: 60..85,
        };
        assert_eq!(match_row(&rows, &blocks, &found), Some(1));
    }

    #[test]
    fn bookmarks_jump_from_the_selection_and_leave_with_their_blocks() {
        let blocks = |ids: &[u64]| -> Vec<Arc<Block>> {
            ids.iter()
                .map(|&id| {
                    Arc::new(Block {
                        id,
                        command: format!("echo {id}"),
                        cwd: None,
                        remote_session: 0,
                        exit_status: Some(0),
                        seconds: None,
                        lines: Vec::new(),
                    })
                })
                .collect()
        };
        let mut list = super::BlockList::default();
        list.update(1, || blocks(&[1, 2, 3, 4]));
        list.toggle_bookmark(1);
        list.toggle_bookmark(3);
        // With nothing selected, up starts from the newest bookmark.
        list.jump_bookmark(false);
        assert_eq!(list.selected, Some(3));
        list.jump_bookmark(false);
        assert_eq!(list.selected, Some(1));
        list.jump_bookmark(false);
        assert_eq!(list.selected, Some(1));
        list.jump_bookmark(true);
        assert_eq!(list.selected, Some(3));
        list.update(2, || blocks(&[2, 3, 4]));
        assert!(!list.bookmarked(1) && list.bookmarked(3));
        list.toggle_bookmark(3);
        assert!(!list.bookmarked(3));
    }

    #[test]
    fn a_fold_moves_only_what_is_on_screen_and_ends_whole() {
        let mut list = super::BlockList::default();
        list.update(1, || {
            vec![Arc::new(Block {
                id: 1,
                command: "ls".into(),
                cwd: None,
                remote_session: 0,
                exit_status: Some(0),
                seconds: None,
                lines: vec![Default::default(); 100],
            })]
        });
        let output = |list: &super::BlockList| {
            let rows = list.rows.iter();
            rows.filter(|row| matches!(row, Row::Output(..))).count()
        };
        // Just started: the rows are still there, no more than the screen holds.
        list.seen_rows = 10;
        list.toggle(1, true);
        assert!((1..=10).contains(&output(&list)));
        list.fold.as_mut().unwrap().since -= super::FOLD;
        assert!(!list.advance_fold());
        assert_eq!(output(&list), 0);
        list.toggle(1, true);
        list.fold.as_mut().unwrap().since -= super::FOLD;
        list.advance_fold();
        assert_eq!(output(&list), 100);
        assert!(list.short.is_empty());
    }
}
