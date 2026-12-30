//! Command blocks as one virtual list. While a command runs, its heading ends
//! the list and the live grid continues it below, so output never moves views.

mod highlights;
mod layout;
mod menu;
mod render;
mod rows;
mod scroll;
mod selection;
#[cfg(test)]
mod tests;

use layout::row_end;
use scroll::{BlockScroll, Glide};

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

    pub(super) fn set_live(&mut self, live: Option<(String, String)>) {
        let command = |live: &Option<(String, String)>| live.as_ref().map(|l| l.0.clone());
        let changed = command(&self.live) != command(&live);
        self.live = live;
        if changed {
            self.rebuild();
            self.follow();
        }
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

    /// Output lines on show, which a filter narrows.
    pub(super) fn visible_lines(&self, block: &Block) -> Vec<usize> {
        match self.filter(block.id) {
            Some(filter) => filter.lines(block),
            None => (0..block.lines.len()).collect(),
        }
    }

    /// A new command: nothing selected, and follow its output.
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
