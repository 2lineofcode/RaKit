mod agent_keys;
mod ai;
mod ai_answer;
pub(crate) use ai::{
    configured_provider as terminal_ai_provider, runtime as terminal_ai_runtime, with_instructions,
};
mod attach;

pub(crate) use attach::{agent_icon, is_agent_executable};
mod block_tools;
mod blocks;
mod rerun;
mod sync_scroll;
pub use sync_scroll::Scrolled;
mod completion;
mod composer;
mod drop;
mod find;
mod highlight;
mod history;
mod keys;
mod picker;
mod select;
mod start;
pub use start::{ChooseProject, OpenHost};
mod ssh_prompt;
mod ssh_save;
pub use ssh_save::SaveHost;
mod ssh_startup;
mod words;

use crate::dropdown::{Dropdown, Picked};
use crate::motion;
use crate::motion::Motion as _;
use crate::prefs::ui_text;
use crate::{
    icons::{icon, icon_button, short_home, short_path},
    prefs::Prefs,
};
pub use block_tools::BlockCommand;
use block_tools::Status;
use blocks::BlockList;
pub(crate) use composer::bind as bind_composer;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Sizable,
    input::{Copy, InputEvent, InputState, Textarea, TextareaState},
};
use rakit_core::i18n::t;
use rakit_core::settings::{SHOW_TERMINAL_SHORTCUTS, TerminalInput};
use rakit_core::{history::Record, theme::Theme};
use rakit_terminal::{Caret, Mouse, Size, Terminal};
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

gpui::actions!(rakit, [ComposerHistorySearch, ComposerCompletion]);

pub const COMPOSER_KEYS: &str = "TerminalComposer";
pub const COMPOSER_INPUT_KEYS: &str = "TerminalComposer > Input";

const PAD: Pixels = px(14.);
/// Space under a running command's output.
const LIVE_BOTTOM: Pixels = px(8.);
pub struct Pane {
    pub focus: FocusHandle,
    terminal: Terminal,
    pub reconnecting: bool,
    pub(crate) ssh_identity: Option<(String, String)>,
    size: Size,
    cell: Pixels,
    line: Pixels,
    origin: Point<Pixels>,
    cursor: Option<(usize, usize, Caret)>,
    /// Where typed text goes, also when the program hides its cursor.
    caret_cell: (usize, usize),
    /// Branch and change counts of the shell's folder, shown above the composer.
    git_summary: Option<rakit_terminal::git::Summary>,
    _git: Task<()>,
    /// The hidden half of a cursor blink.
    blinked: bool,
    /// The caret cell being blinked, while this pane has the keyboard.
    blink_at: Option<(usize, usize)>,
    _blink: Task<()>,
    scroll_remainder: f32,
    /// This pane scrolls with the other linked panes of its tab.
    scroll_linked: bool,
    synced_remainder: f32,
    /// The cell of the last pointer report, so movement inside it is not repeated.
    pointer_cell: (usize, usize),
    marked: String,
    marked_selection: Range<usize>,
    input_busy: bool,
    /// The CLI agent found in the PTY's foreground job, probed while a local command runs.
    foreground_agent: Option<&'static str>,
    probing_agent: bool,
    composer: Entity<TextareaState>,
    _submit: Subscription,
    ai: ai::Ai,
    composer_error: Option<&'static str>,
    composer_receipt: Option<(u64, SharedString)>,
    attachment_error: Option<String>,
    attachment_upload: Option<std::sync::Arc<AtomicBool>>,
    highlight: highlight::Highlight,
    /// Text just set in code, whose change event must not open completions.
    quiet: Option<String>,
    /// Escape hid the suggestion until the next edit.
    dismissed: bool,
    /// What Ctrl+U and Ctrl+W cut, for Ctrl+Y.
    killed: String,
    pair_run: Option<select::PairRun>,
    history_width: Pixels,
    _composed: Subscription,
    history: BlockList,
    /// Set while the user types straight into the idle shell, which hides the blocks.
    raw: bool,
    /// This is its tab's only pane, as the workspace last drew it.
    pub(crate) alone: bool,
    terminal_input: TerminalInput,
    inline_height: Pixels,
    ssh_startup: ssh_startup::StartupDisplay,
    ssh_offer: ssh_save::SshOffer,
    /// In the floating window, which leaves out what needs the workspace.
    pub(crate) floating: bool,
    ssh_prompt: Option<ssh_prompt::PromptDialog>,
    pub(crate) worktree_agent: Option<(std::path::PathBuf, String)>,
    prompt_revision: u64,
    link_press: Option<(String, Point<Pixels>)>,
    right_menu: bool,
    return_to_composer: bool,
    /// Screen rows of the running command, which only grow while it runs.
    live_rows: usize,
    live_since: Option<std::time::Instant>,
    find: Entity<InputState>,
    _find: Subscription,
    find_open: bool,
    finding: bool,
    found: Option<(usize, Option<usize>)>,
    search_state: find::Search,
    picker: Option<picker::Picker>,
    /// Where the folder and branch chips were last drawn; their pickers open above.
    chips: Rc<[Cell<Bounds<Pixels>>; 2]>,
    composer_slot: motion::Slot,
    start: start::Start,
    /// The output area as last painted, which sizes the start screen.
    area: gpui::Size<Pixels>,
    /// The newest finished block seen, and the one still flashing.
    finished_block: u64,
    flash: Option<(u64, std::time::Instant)>,
    timeline_query: Entity<InputState>,
    timeline_scroll: ScrollHandle,
    /// The placeholder is cleared while a suggestion is drawn over the empty composer.
    placeholder_hidden: bool,
    _timeline_events: Subscription,
    status_filter: Entity<Dropdown>,
    _status_events: Subscription,
    nav: Option<history::Nav>,
    last_argument: Option<history::LastArgument>,
    command_history: history::ComposerHistory,
    history_owner: EntityId,
    history_opened: Instant,
    history_scroll: ScrollHandle,
    forgotten: Vec<(String, Option<rakit_core::history::HistoryHost>)>,
    menu: Option<completion::Menu>,
    lookup: Option<completion::Lookup>,
    search: Entity<InputState>,
    _search: Subscription,
    _search_changes: Subscription,
    search_open: bool,
    search_index: usize,
    running: Option<history::Running>,
    /// Finished command waiting for the workspace to store it.
    record: Option<Record>,
}

#[cfg(target_os = "linux")]
fn option_as_meta(mode: &str) -> bool {
    crate::quake::meta(mode)
}

#[cfg(target_os = "macos")]
fn option_as_meta(mode: &str) -> bool {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    // IOKit device-specific Option masks preserved in the AppKit event.
    const LEFT: usize = 0x20;
    const RIGHT: usize = 0x40;
    let side = match mode {
        "both" => return true,
        "left" => LEFT,
        "right" => RIGHT,
        _ => return false,
    };
    MainThreadMarker::new()
        .and_then(|main| NSApplication::sharedApplication(main).currentEvent())
        .is_some_and(|event| event.modifierFlags().bits() & side != 0)
}

/// `3409` as `3,409`, as RaKit's locale writes it.
fn grouped(number: impl ToString) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

impl Drop for Pane {
    fn drop(&mut self) {
        if let Some(stop) = self.attachment_upload.take() {
            stop.store(true, std::sync::atomic::Ordering::Release);
        }
    }
}

/// Seconds a command has to run for its end to be marked.
const LONG_COMMAND: f64 = 5.;
const FLASH: std::time::Duration = std::time::Duration::from_millis(1200);

pub struct ReconnectSsh;

impl EventEmitter<ReconnectSsh> for Pane {}

impl Pane {
    pub fn background_aspect(&self) -> Option<f32> {
        (self.area.width > px(0.) && self.area.height > px(0.))
            .then(|| self.area.width / self.area.height)
    }

    /// Mark a long command that has just failed.
    fn note_finished(&mut self) {
        let Some(block) = self.history.blocks.last() else {
            return;
        };
        let Some(code) = block.exit_status else {
            return;
        };
        let failed = code != 0;
        if block.id > self.finished_block {
            self.finished_block = block.id;
            if failed && block.seconds.is_some_and(|seconds| seconds >= LONG_COMMAND) {
                self.flash = Some((block.id, std::time::Instant::now()));
            }
        }
    }

    /// A line above the composer that fades once.
    fn render_flash(&self, theme: Theme) -> Option<AnyElement> {
        let (id, at) = self.flash?;
        (at.elapsed() < FLASH).then(|| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(3.))
                .bg(rgb(theme.error))
                .with_animation(
                    ("finished-flash", id as usize),
                    Animation::new(FLASH),
                    |line, delta| line.opacity(1. - delta),
                )
                .into_any_element()
        })
    }

    pub fn replace_ssh(
        &mut self,
        target: rakit_terminal::ssh::Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> std::io::Result<(async_channel::Receiver<()>, rakit_terminal::Worker)> {
        let (terminal, changes, worker) = self.terminal.restart_ssh(self.size, target)?;
        self.replace_terminal(terminal, window, cx);
        Ok((changes, worker))
    }

    pub fn local_restart_needed(&self) -> bool {
        !self.reconnecting && self.terminal.local_restart_needed()
    }

    pub fn restart_local(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> std::io::Result<(async_channel::Receiver<()>, rakit_terminal::Worker)> {
        let (terminal, changes, worker) = self
            .terminal
            .restart_local(self.size, || rakit_core::DataDir::from_env().map(|_| ()))?;
        self.replace_terminal(terminal, window, cx);
        Ok((changes, worker))
    }

    fn replace_terminal(
        &mut self,
        terminal: Terminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_preview(window, cx);
        Prefs::get(cx).configure(&terminal);
        self.terminal_input = Prefs::get(cx).settings.terminal_input;
        terminal.set_shell_mode(self.shell_mode());
        self.terminal = terminal;
        self.running = None;
        self.ai = Default::default();
        self.link_press = None;
        self.right_menu = false;
        self.history.menu = None;
        self.history.forget_sessions();
        self.nav = None;
        self.menu = None;
        self.lookup = None;
        self.picker = None;
        self.search_open = false;
        self.prompt_revision = 0;
        self.worktree_agent = None;
        self.raw = false;
        self.return_to_composer = false;
        self.ssh_startup = Default::default();
        self.live_since = None;
        self.live_rows = 0;
        self.composer_error = None;
        self.composer_receipt = None;
        self.attachment_error = None;
        if let Some(stop) = self.attachment_upload.take() {
            stop.store(true, std::sync::atomic::Ordering::Release);
        }
        if self.find_open {
            self.search_blocks(true, cx);
        }
    }

    pub fn shell_context(&self) -> rakit_terminal::ShellContext {
        self.terminal.shell_context()
    }

    pub fn remote_tools(&self) -> Option<rakit_terminal::RemoteTarget> {
        self.terminal.remote_target()
    }

    /// Branch and change counts of the shell's folder.
    pub fn git_summary(&self) -> Option<&rakit_terminal::git::Summary> {
        self.git_summary.as_ref()
    }

    /// The running command, or else the last one that finished.
    pub fn last_command(&self) -> Option<String> {
        if let Some(running) = self.running.as_ref().filter(|_| self.shell_context().busy) {
            return Some(running.command().to_owned());
        }
        self.terminal
            .blocks()
            .iter()
            .rev()
            .find(|block| !block.command.is_empty())
            .map(|block| block.command.clone())
    }

    pub fn in_ssh(&self) -> bool {
        self.terminal.is_ssh() || self.terminal.shell_context().remote
    }

    pub fn session_busy(&self) -> bool {
        self.terminal.shell_context().busy || self.in_ssh() && self.terminal.status().is_none()
    }

    pub fn composer_focus(&self, cx: &App) -> FocusHandle {
        if self.shell_mode() && !self.composer_ready()
            || self.terminal.is_ssh() && self.terminal.shell_context().remote_cwd.is_none()
        {
            return self.focus.clone();
        }
        self.composer.focus_handle(cx)
    }

    fn shell_mode(&self) -> bool {
        self.terminal_input != TerminalInput::Rakit
    }

    /// The shell is waiting at a prompt, so typed text belongs to the composer.
    fn composer_ready(&self) -> bool {
        let shell = self.terminal.shell_context();
        !shell.busy
            && (!self.shell_mode()
                || self.terminal_input == TerminalInput::Ps1
                    && !self.raw
                    && integrated_prompt(&shell, self.terminal.is_ssh()))
            && self.terminal.status().is_none()
            && !self.terminal.alternate_screen()
    }

    /// Where keyboard focus goes when the pane is selected.
    pub fn input_focus(&self, cx: &App) -> FocusHandle {
        if self.composer_ready() {
            return self.composer.focus_handle(cx);
        }
        self.focus.clone()
    }

    /// Text typed or pasted on the output while the composer is ready.
    fn compose(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.focus_handle(cx).focus(window, cx);
        if self.fits_draft(text, cx) {
            self.composer
                .update(cx, |editor, cx| editor.insert(text.to_owned(), window, cx));
        }
        cx.notify();
    }

    pub(crate) fn launch_worktree_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, agent)) = self.worktree_agent.take() else {
            return;
        };
        let shell = self.shell_context();
        if shell.cwd.as_deref() == path.to_str()
            && !shell.remote
            && !shell.busy
            && self.composer.read(cx).value().is_empty()
            && !self.raw
        {
            self.submit_command(&agent, self.focus.contains_focused(window, cx), window, cx);
        } else {
            self.composer_error = Some("Worktree opened but the agent could not start safely.");
            cx.notify();
        }
    }

    pub(crate) fn broadcast_target(&self) -> Option<(u64, u64, String)> {
        let shell = self.shell_context();
        if self.raw
            || self.input_busy
            || shell.busy
            || shell.executing
            || self.ssh_prompt.is_some()
            || self.terminal.ssh_prompt().is_some()
            || !self.composer_ready()
            || !integrated_prompt(&shell, self.terminal.is_ssh())
        {
            return None;
        }
        let label = if shell.remote {
            let host = shell
                .remote_history_host
                .map(|(_, user, host)| format!("{user}@{host}"))
                .or_else(|| self.ssh_identity.clone().map(|(_, endpoint)| endpoint))?;
            format!("{host} · {}", shell.remote_cwd?)
        } else {
            format!("{} · {}", t("Local"), shell.cwd?)
        };
        if label.chars().any(char::is_control) {
            return None;
        }
        Some((shell.remote_session, shell.prompt_revision, label))
    }

    pub(crate) fn broadcast_once(
        &mut self,
        command: &str,
        target: (u64, u64, String),
        source: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.broadcast_target() != Some(target)
            || !self.submit_command(command, source, window, cx)
        {
            return false;
        }
        if source && self.composer_receipt.is_none() {
            self.set_draft("", window, cx);
        }
        true
    }

    /// Submit a command as the composer does.
    fn run_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.submit_command(command, true, window, cx) && self.composer_receipt.is_none()
    }

    fn submit_command(
        &mut self,
        command: &str,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.track(command);
        match self.terminal.submit_with_receipt(command) {
            Ok(receipt) => {
                // Only the source composer owns the draft that a receipt can clear.
                self.composer_receipt = receipt
                    .filter(|_| focus)
                    .map(|id| (id, command.to_owned().into()));
                if let Some(running) = &mut self.running {
                    running.receipt = receipt;
                }
                self.nav = None;
                self.close_menu(cx);
                self.history.clear_selection();
                self.composer_error = None;
                self.raw = false;
                self.return_to_composer = focus;
                if focus {
                    self.focus.focus(window, cx);
                }
                cx.notify();
                true
            }
            Err(error) => {
                self.running = None;
                self.composer_error = Some(error);
                cx.notify();
                false
            }
        }
    }

    pub fn configure(&self, cx: &App) {
        Prefs::get(cx).configure(&self.terminal);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.terminal.clear() {
            cx.notify();
        }
    }

    pub fn toggle_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Cmd+F on an open bar refocuses it; Escape and × close it.
        if !self.find_open {
            self.scope_find();
        }
        self.find_open = true;
        self.found = None;
        self.find.update(cx, |find, cx| {
            find.focus(window, cx);
            find.select_all(window, cx);
        });
        self.search_blocks(true, cx);
    }

    /// Send a pointer event to a tracking program unless Shift keeps it local.
    fn report(&mut self, position: Point<Pixels>, event: Mouse, modifiers: Modifiers) -> bool {
        if modifiers.shift || modifiers.platform {
            return false;
        }
        let (row, x) = self.cell_at(position);
        let cell = (row, x as usize);
        if matches!(event, Mouse::Move | Mouse::Drag(_)) && cell == self.pointer_cell {
            return true;
        }
        self.pointer_cell = cell;
        self.terminal
            .mouse(cell.0, cell.1, event, modifiers.alt, modifiers.control)
    }

    /// Wheel and trackpad. Agents over SSH scroll RaKit's history first, as in RaKit.
    fn scroll_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let mut moved = event.delta.pixel_delta(self.line).y / self.line;
        let agent = self.detected_agent().is_some();
        if agent && event.delta.precise() {
            moved *= 0.5;
        }
        self.report_scroll(moved, cx);
        self.scroll_remainder += moved;
        let lines = self.scroll_remainder.trunc() as i32;
        if lines == 0 {
            return;
        }
        self.scroll_remainder -= lines as f32;
        let (row, x) = self.cell_at(event.position);
        let local = event.modifiers.shift
            || agent
                && self.in_ssh()
                && !self.terminal.alternate_screen()
                && (self.terminal.is_scrolled() || lines > 0 && self.terminal.has_history());
        self.terminal.wheel(row, x as usize, lines, local);
        cx.notify();
    }

    pub fn new(
        terminal: Terminal,
        size: Size,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // As in RaKit, the input type applies to a shell when it opens.
        // A single program has no prompt to compose for.
        let terminal_input = if terminal.is_program() {
            TerminalInput::Raw
        } else {
            Prefs::get(cx).settings.terminal_input
        };
        terminal.set_shell_mode(terminal_input != TerminalInput::Rakit);
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                // RaKit caps the editor at 140px.
                .auto_grow(1, 7)
                .submit_on_enter(true)
                .placeholder(t("Enter a command…"))
        });
        let submit = cx.subscribe_in(
            &composer,
            window,
            |this, composer, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter {
                    shift: false,
                    secondary: false,
                } => {
                    let draft = composer.read(cx).value();
                    if this.shell_mode() && !this.composer_ready() {
                        return;
                    }
                    if draft.trim().is_empty() {
                        if this.shell_mode() {
                            this.input(b"\r", cx);
                            this.focus.focus(window, cx);
                            composer.update(cx, |editor, cx| editor.set_value("", window, cx));
                        }
                        return;
                    }
                    if this.ask_ai(&draft, window, cx) {
                        cx.notify();
                        return;
                    }
                    if this.run_command(&draft, window, cx) {
                        composer.update(cx, |editor, cx| editor.set_value("", window, cx));
                    }
                    cx.notify();
                }
                InputEvent::Change => {
                    if this
                        .composer_receipt
                        .as_ref()
                        .is_some_and(|(_, submitted)| composer.read(cx).value() != *submitted)
                    {
                        this.composer_receipt = None;
                    }
                    this.cancel_ai_hint();
                    this.composer_error = None;
                    this.clear_selection(cx);
                    if this.shell_mode() {
                        this.terminal.follow_prompt();
                    }
                    this.draft_edited(window, cx);
                    this.draft_changed(cx);
                }
                InputEvent::Blur => {
                    this.cancel_ai_hint();
                    this.close_menu(cx);
                    this.end_last_argument(cx);
                    this.cancel_preview(window, cx);
                }
                _ => {}
            },
        );
        // Also sees values set in code, which raise no change event.
        let composed = cx.observe(&composer, |this, _, cx| {
            this.highlight(cx);
            this.caret_moved(cx);
            this.keep_preview(cx);
            this.check_last_argument(cx);
            this.check_pair_run(cx);
        });
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(t("Find terminal output")));
        let find_events = cx.subscribe(&find, |this, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { shift, .. } => this.step_find(!*shift, cx),
            InputEvent::Change => {
                this.found = None;
                this.terminal.clear_search();
                this.search_blocks(true, cx);
            }
            _ => {}
        });
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("Search command history…")));
        let search_events = cx.subscribe_in(
            &search,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { secondary, .. } => {
                    if !this.search.focus_handle(cx).is_focused(window) {
                        return;
                    }
                    let command = this.search_selection(cx);
                    let runs = this.selection_runs_here(cx);
                    this.choose(this.search_index, window, cx);
                    // ⌘Enter runs it right away.
                    if *secondary
                        && runs
                        && let Some(command) = command
                        && this.run_command(&command, window, cx)
                    {
                        this.set_draft("", window, cx);
                    }
                }
                InputEvent::Change => {
                    this.search_index = 0;
                    this.history_scroll.scroll_to_bottom();
                    this.update_search(cx);
                }
                InputEvent::Blur => this.dismiss_search(cx),
                _ => {}
            },
        );
        let search_changes = cx.observe(&search, |this, _, cx| this.update_search(cx));
        let status_filter = cx.new(|cx| {
            let options = Status::EVERY.iter().map(|status| status.label()).collect();
            Dropdown::new(options, "Filter by status", 160., cx).icon("filter")
        });
        let status_events = cx.subscribe(&status_filter, |this, _, picked: &Picked, cx| {
            this.history.status = Status::EVERY[picked.0];
            this.history.timeline_cursor = None;
            cx.notify();
        });
        let timeline_query = Self::new_query(t("Search commands"), window, cx);
        let timeline_events = cx.subscribe(&timeline_query, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.history.timeline_cursor = None;
                cx.notify();
            }
        });
        Self {
            focus: cx.focus_handle(),
            terminal,
            reconnecting: false,
            ssh_identity: None,
            size,
            cell: px(8.),
            line: Prefs::get(cx).line_height(),
            origin: point(px(0.), px(0.)),
            cursor: None,
            caret_cell: (0, 0),
            git_summary: None,
            _git: Task::ready(()),
            blinked: false,
            blink_at: None,
            _blink: Task::ready(()),
            scroll_remainder: 0.,
            scroll_linked: false,
            synced_remainder: 0.,
            pointer_cell: (0, 0),
            marked: String::new(),
            marked_selection: 0..0,
            input_busy: false,
            foreground_agent: None,
            probing_agent: false,
            composer,
            highlight: Default::default(),
            quiet: None,
            dismissed: false,
            killed: String::new(),
            pair_run: None,
            history_width: px(700.),
            _composed: composed,
            _submit: submit,
            ai: ai::Ai::default(),
            composer_error: None,
            composer_receipt: None,
            attachment_error: None,
            attachment_upload: None,
            history: BlockList::default(),
            raw: false,
            alone: false,
            terminal_input,
            inline_height: px(0.),
            ssh_startup: Default::default(),
            ssh_offer: Default::default(),
            floating: false,
            ssh_prompt: None,
            worktree_agent: None,
            prompt_revision: 0,
            link_press: None,
            right_menu: false,
            return_to_composer: false,
            live_rows: 0,
            live_since: None,
            find,
            _find: find_events,
            find_open: false,
            finding: false,
            found: None,
            search_state: Default::default(),
            picker: None,
            chips: Rc::default(),
            composer_slot: motion::Slot::default(),
            start: Default::default(),
            area: Default::default(),
            finished_block: 0,
            flash: None,
            timeline_query,
            timeline_scroll: ScrollHandle::new(),
            placeholder_hidden: false,
            _timeline_events: timeline_events,
            status_filter,
            _status_events: status_events,
            nav: None,
            last_argument: None,
            command_history: history::ComposerHistory::default(),
            history_owner: cx.entity_id(),
            history_opened: Instant::now(),
            history_scroll: ScrollHandle::new(),
            forgotten: Vec::new(),
            menu: None,
            lookup: None,
            search,
            _search: search_events,
            _search_changes: search_changes,
            search_open: false,
            search_index: 0,
            running: None,
            record: None,
        }
    }

    /// Restart the output caret's blink after focus or the caret moved. It ends
    /// after five cycles, so an idle or hidden pane keeps no timer.
    fn arm_blink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = window.is_window_active()
            && self.focus.is_focused(window)
            && Prefs::get(cx).settings.cursor_blink;
        let key = focused.then_some(self.caret_cell);
        if key == self.blink_at {
            return;
        }
        self.blink_at = key;
        self.blinked = false;
        self._blink = match key {
            Some(_) => Self::blink(window, cx),
            None => Task::ready(()),
        };
    }

    fn blink(window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            // An even count, so it ends with the caret shown.
            for _ in 0..10 {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let updated = this.update(cx, |pane, cx| {
                    pane.blinked = !pane.blinked;
                    cx.notify();
                });
                if updated.is_err() {
                    return;
                }
            }
        })
    }

    /// Read the repository state off the main thread after each prompt.
    pub fn refresh_git(&mut self, cwd: Option<String>, cx: &mut Context<Self>) {
        self.git_summary = None;
        let remote = self.remote_tools();
        self._git = cx.spawn(async move |this, cx| {
            let summary = cx
                .background_spawn(async move {
                    let stop = AtomicBool::new(false);
                    match remote {
                        Some(target) => target.git_summary(&stop).ok(),
                        None => rakit_terminal::git::summary::inspect(cwd.as_deref()?, &stop).ok(),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.git_summary = summary;
                cx.notify();
            });
        });
    }

    /// The folder, branch and change chips of RaKit's composer.
    fn context_row(
        &self,
        shell: &rakit_terminal::ShellContext,
        message: Option<&str>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let chip = |id: &'static str, color: u32| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(5.))
                .py(px(1.))
                .min_w_0()
                .rounded(px(crate::ui::CONTROL_RADIUS))
                .bg(rgb(theme.control))
                .text_color(rgb(color))
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |item| item.bg(rgb(theme.raised)))
        };
        let git = self
            .git_summary
            .as_ref()
            .filter(|_| !shell.remote || shell.remote_cwd.is_some());
        // Records the chip it is inside of, for the picker to sit on.
        let measure = |slot: usize| {
            let chips = self.chips.clone();
            canvas(move |bounds, _, _| chips[slot].set(bounds), |_, _, _, _| ())
                .absolute()
                .inset_0()
        };
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(6.))
            .min_w_0()
            .text_size(ui_text(10.))
            .line_height(ui_text(14.))
            .font_weight(FontWeight::BOLD)
            .font_family("Menlo")
            .children(
                shell
                    .remote_cwd
                    .as_ref()
                    .and_then(|_| {
                        shell
                            .remote_history_host
                            .as_ref()
                            .map(|(_, user, host)| format!("{user}@{host}"))
                            .or_else(|| self.ssh_identity.as_ref().map(|(_, at)| at.to_string()))
                    })
                    .map(|host| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .px(px(5.))
                            .py(px(1.))
                            .min_w_0()
                            .max_w(px(220.))
                            .rounded(px(crate::ui::CONTROL_RADIUS))
                            .bg(rgb(theme.accent_soft))
                            .text_color(rgb(theme.accent))
                            .whitespace_nowrap()
                            .child(icon("server", 11., theme.accent))
                            .child(div().truncate().child(host))
                    }),
            )
            .children(shell.remote_cwd.as_ref().map(|cwd| {
                chip("chip-ssh", theme.accent)
                    .max_w(px(320.))
                    // The open picker would have the hint lying across it.
                    .when(self.picker.is_none(), |chip| {
                        let full = SharedString::from(cwd.clone());
                        chip.tooltip(move |window, cx| {
                            crate::ui::tooltip(full.clone()).build(window, cx)
                        })
                    })
                    .child(icon("folder", 11., theme.accent))
                    .child(
                        div()
                            .truncate()
                            .child(short_home(cwd, &shell.remote_catalog.home)),
                    )
                    .relative()
                    .child(measure(0))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let above = this.chips[0].get().origin - point(px(0.), px(6.));
                        this.open_picker(picker::Kind::Folder, above, window, cx)
                    }))
            }))
            .children(shell.cwd.as_ref().map(|cwd| {
                chip("chip-folder", theme.accent)
                    // The open picker would have the hint lying across it.
                    .when(self.picker.is_none(), |chip| {
                        let full = SharedString::from(cwd.clone());
                        chip.tooltip(move |window, cx| {
                            crate::ui::tooltip(full.clone()).build(window, cx)
                        })
                    })
                    .child(icon("folder", 11., theme.accent))
                    .child(div().truncate().child(short_path(cwd)))
                    .relative()
                    .child(measure(0))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let above = this.chips[0].get().origin - point(px(0.), px(6.));
                        this.open_picker(picker::Kind::Folder, above, window, cx)
                    }))
            }))
            .children(git.map(|git| {
                chip("chip-branch", theme.success)
                    .max_w(px(220.))
                    .child(icon("git-branch", 11., theme.success))
                    .child(div().truncate().child(git.branch.clone()))
                    .relative()
                    .child(measure(1))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let above = this.chips[1].get().origin - point(px(0.), px(6.));
                        this.open_picker(picker::Kind::Branch, above, window, cx)
                    }))
            }))
            .children(git.map(|git| {
                let clean = git.files == 0
                    && git
                        .lines
                        .as_ref()
                        .is_some_and(|lines| lines.added == 0 && lines.removed == 0);
                // The floating window has no Git panel to open.
                let chip = chip("chip-changes", theme.secondary).when(!self.floating, |chip| {
                    chip.on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(crate::workspace::ToggleGit), cx)
                    })
                });
                if clean {
                    return chip.child("±").child("0");
                }
                chip.child(icon("file-text", 11., theme.secondary))
                    .child(git.files.to_string())
                    .child("·")
                    .map(|chip| match &git.lines {
                        Some(lines) => chip
                            .child(
                                div()
                                    .text_color(rgb(theme.success))
                                    .child(format!("+{}", grouped(lines.added))),
                            )
                            .child(
                                div()
                                    .text_color(rgb(theme.error))
                                    .child(format!("−{}", grouped(lines.removed))),
                            ),
                        None => chip.child("—"),
                    })
            }))
            .children(self.terminal.shell_context().busy.then(|| {
                icon_button(
                    "use-terminal-input",
                    "terminal",
                    t("Use terminal input"),
                    theme,
                )
                .size(px(18.))
                .on_click(cx.listener(|this, _, window, cx| this.focus.focus(window, cx)))
            }))
            .children(self.ai_hint_spinner(theme, cx))
            .children(self.ai_chips(theme, cx))
            .children(message.map(|message| {
                div()
                    .text_color(rgb(theme.warning))
                    .child(message.to_owned())
            }))
    }

    fn showing_blocks(&self) -> bool {
        // A saved host that disconnected or exited keeps its output, whatever the
        // session left on the screen.
        if self.terminal.status().is_some() {
            return !self.shell_mode() && self.terminal.is_ssh() && !self.history.blocks.is_empty();
        }
        let shell = self.terminal.shell_context();
        !self.shell_mode()
            && (shell.busy
                || !self.raw && (!self.history.blocks.is_empty() || shell.prompt_revision > 0))
            && !self.terminal.alternate_screen()
    }

    /// The folder of the prompt or running command as shown, `~` being that of its machine.
    fn live_place(&self, shell: &rakit_terminal::ShellContext) -> Option<String> {
        if shell.remote {
            shell
                .remote_cwd
                .as_deref()
                .map(|cwd| short_home(cwd, &shell.remote_catalog.home))
        } else {
            shell.cwd.as_deref().map(short_path)
        }
    }

    fn heads_blocks(&self) -> bool {
        !self.shell_mode() && !self.terminal.alternate_screen()
    }

    /// A command is running inside the block list.
    fn live(&self) -> bool {
        self.terminal.shell_context().busy
            && self.terminal.status().is_none()
            && self.showing_blocks()
    }

    /// Track the running command's height and age. Returns whether the composer
    /// has stepped aside, which it does once a command outlasts a quick run.
    fn update_live(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        const QUICK: Duration = Duration::from_millis(250);
        if !self.live() {
            self.live_rows = 0;
            self.live_since = None;
            self.history.set_live(None);
            return self.terminal.alternate_screen();
        }
        if self.live_since.is_none() {
            self.live_since = Some(std::time::Instant::now());
            // Redraws the elapsed time and collapses a quiet command's composer.
            cx.spawn(async move |pane, cx| {
                let started = std::time::Instant::now();
                loop {
                    // Quick at first, to step the composer aside on time.
                    let wait = if started.elapsed() < QUICK * 2 {
                        100
                    } else {
                        500
                    };
                    cx.background_executor()
                        .timer(Duration::from_millis(wait))
                        .await;
                    let running = pane.update(cx, |pane, cx| {
                        cx.notify();
                        pane.live_since.is_some()
                    });
                    if !matches!(running, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
        let age = self
            .live_since
            .map(|since| since.elapsed())
            .unwrap_or_default();
        // Until the command starts, the grid still holds the prompt and its echo. A
        // command that never starts (an open quote) is shown after the same delay.
        let started = self.terminal.shell_context().executing || age >= QUICK;
        let rows = if started {
            self.terminal.content_rows().max(self.live_rows)
        } else {
            0
        };
        if rows != self.live_rows {
            self.live_rows = rows;
            self.history.follow();
        }
        let place = self
            .live_place(&self.terminal.shell_context())
            .unwrap_or_default();
        self.history
            .set_live(self.running.as_ref().filter(|_| started).map(|run| {
                (
                    run.command().to_owned(),
                    format!("{place} ({}s)", age.as_secs()),
                )
            }));
        let collapsed = age >= QUICK;
        if collapsed && self.composer.focus_handle(cx).is_focused(window) {
            self.focus.focus(window, cx);
        }
        collapsed
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        if !self.raw && !self.terminal.shell_context().busy {
            self.raw = true;
            cx.notify();
        }
    }

    fn input(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.typed(cx);
        // Some agents report nothing when interrupted.
        if bytes == b"\x03"
            && let Some(token) = self.terminal.interrupt_agent()
        {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(rakit_terminal::CANCEL_WINDOW)
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.terminal.settle_agent_interrupt(token) {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        let scrolled = self.terminal.is_scrolled();
        let busy = !self.terminal.send(bytes);
        // Over a slow connection, typing is drawn before the server echoes it.
        if scrolled
            || busy != self.input_busy
            || self.in_ssh()
            || self.terminal.shell_context().busy
        {
            self.input_busy = busy;
            cx.notify();
        }
    }

    fn cell_at(&self, position: Point<Pixels>) -> (usize, f32) {
        let x = ((position.x - self.origin.x) / self.cell).max(0.);
        let row = ((position.y - self.origin.y) / self.line).max(0.) as usize;
        (row, x)
    }

    fn click(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let (row, x) = self.cell_at(event.position);
        if event.click_count > 1 {
            self.terminal
                .select_unit(row, x as usize, event.click_count > 2);
        } else {
            self.select(event.position, event.modifiers.shift);
        }
        cx.notify();
    }

    fn select(&self, position: Point<Pixels>, extend: bool) {
        let (row, x) = self.cell_at(position);
        self.terminal
            .select(row, x as usize, x.fract() >= 0.5, extend);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Keys typed in the composer or find field also bubble here; they are not the shell's.
        if !self.focus.is_focused(window) {
            return;
        }
        if self.block_key(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        let key = &event.keystroke;
        // Enter on the output goes back to the composer without running anything.
        if key.key == "enter"
            && !key.modifiers.modified()
            && self.marked.is_empty()
            && self.composer_ready()
        {
            self.composer.focus_handle(cx).focus(window, cx);
            cx.stop_propagation();
            return;
        }
        if self.marked.is_empty() && self.agent_edit_key(key, cx) {
            cx.stop_propagation();
            return;
        }
        if key.modifiers.platform
            || (cfg!(target_os = "linux")
                && key.modifiers.control
                && key.modifiers.shift
                && !key.modifiers.alt
                && matches!(key.key.as_str(), "c" | "v"))
        {
            match key.key.as_str() {
                "a" if self.showing_blocks() => self.select_all(cx),
                "c" => {
                    if !(self.showing_blocks() && self.copy_selection(cx))
                        && let Some(text) = self.terminal.copy()
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
                "v" if self.pastes_files(cx) => self.paste_clipboard(cx),
                "v" => match cx.read_from_clipboard().and_then(|item| item.text()) {
                    Some(text) if self.composer_ready() => self.compose(&text, window, cx),
                    _ => self.paste_clipboard(cx),
                },
                _ => return,
            }
        } else if !self.marked.is_empty() {
            return;
        } else if key.modifiers.shift
            && !key.modifiers.alt
            && !key.modifiers.control
            && matches!(key.key.as_str(), "pageup" | "pagedown")
        {
            let page = i32::from(self.size.rows);
            self.terminal
                .scroll_lines(if key.key == "pageup" { page } else { -page });
            cx.notify();
        } else {
            let meta =
                key.modifiers.alt && option_as_meta(&Prefs::get(cx).settings.option_as_meta_mode);
            let application = self.terminal.application_cursor();
            let Some(bytes) = keys::encode(key, application, meta, self.shell_mode()) else {
                return;
            };
            self.input(&bytes, cx);
        }
        cx.stop_propagation();
    }

    fn empty_shortcuts(
        &self,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        use crate::workspace::{OpenPalette, OpenSettings, ToggleExplorer};

        let actions: [(_, _, Box<dyn Action>); 3] = [
            ("Command Palette", "list-selection", Box::new(OpenPalette)),
            ("Toggle Explorer", "folder-open", Box::new(ToggleExplorer)),
            ("Settings", "settings", Box::new(OpenSettings)),
        ];
        let row = |name: &'static str, glyph: &'static str, shortcut: Option<String>| {
            crate::ui::list_row(name, false, theme)
                .role(Role::Button)
                .aria_label(t(name))
                .tab_index(0)
                .focus_visible(move |row| row.bg(rgb(theme.raised)))
                .flex_none()
                .h(px(crate::ui::CONTROL_HEIGHT))
                .gap(px(6.))
                .px(px(8.))
                .child(icon(glyph, 14., theme.secondary))
                .child(t(name))
                .children(shortcut.map(|shortcut| crate::ui::keycap(shortcut, theme)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        let rows = actions.into_iter().map(|(name, glyph, action)| {
            let shortcut = shortcut_of(action.as_ref(), window);
            row(name, glyph, shortcut).on_click(cx.listener(move |pane, _, window, cx| {
                pane.input_focus(cx).focus(window, cx);
                window.dispatch_action(action.boxed_clone(), cx);
            }))
        });
        let ask = self.composer_ready().then(|| {
            row("Ask AI", "sparkles", Some("??".to_owned())).on_click(cx.listener(
                |pane, _, window, cx| {
                    if !pane.composer_ready() {
                        return;
                    }
                    if pane.composer.read(cx).value().starts_with("?? ") {
                        pane.composer_focus(cx).focus(window, cx);
                    } else {
                        pane.composer
                            .update(cx, |editor, cx| editor.set_selected_range(0..0, cx));
                        pane.compose("?? ", window, cx);
                    }
                },
            ))
        });
        let dismiss = crate::ui::checkbox(
            "hide-terminal-shortcuts",
            t("Don't show again"),
            false,
            theme,
        )
        .on_click(cx.listener(|pane, checked: &bool, window, cx| {
            if *checked {
                cx.global_mut::<Prefs>().settings.show_terminal_shortcuts = false;
                crate::prefs::remember(SHOW_TERMINAL_SHORTCUTS, false.into(), cx);
                pane.input_focus(cx).focus(window, cx);
                cx.refresh_windows();
            }
        }));
        let start = self.start_cards(theme, self.area, cx);
        let shortcuts = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .text_size(ui_text(12.))
            .children(rows)
            .children(ask);
        let content = div()
            .id("terminal-shortcuts")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .min_h_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .p(px(12.))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(640.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(14.))
                            .text_size(ui_text(13.))
                            .text_color(rgb(theme.secondary))
                            .child(start)
                            .child(shortcuts)
                            .drop_in("terminal-start"),
                    ),
            );
        // The opt-out sits in its own corner, clear of the things to click.
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .child(content)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .justify_end()
                    .px(px(12.))
                    .pb(px(6.))
                    .text_size(ui_text(12.))
                    .text_color(rgb(theme.secondary))
                    .child(
                        div()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(dismiss),
                    ),
            )
    }
}

/// The keys bound to `action` in a terminal. While rendering there is no key
/// context, so this names the terminal's.
fn shortcut_of(action: &dyn Action, window: &Window) -> Option<String> {
    let context = KeyContext::parse(crate::workspace::TERMINAL_CONTEXT).ok()?;
    let binding = window.highest_precedence_binding_for_action_in_context(action, context)?;
    Some(crate::ui::shortcut(binding))
}

/// Split actions, in the corner of a tab's only pane.
fn split_hint(theme: Theme, window: &Window, cx: &Context<Pane>) -> Div {
    use crate::workspace::{SplitDown, SplitRight};

    let actions: [(_, Box<dyn Action>); 2] = [
        ("Split Right", Box::new(SplitRight)),
        ("Split Down", Box::new(SplitDown)),
    ];
    div()
        .absolute()
        .top(px(8.))
        .right(px(8.))
        .flex()
        .flex_col()
        .text_size(ui_text(11.))
        .text_color(rgb(theme.secondary))
        .children(actions.into_iter().map(|(name, action)| {
            let shortcut = shortcut_of(action.as_ref(), window);
            // Faint until the pointer is on it, so it stays out of the way.
            let faint = |content: AnyElement| {
                div()
                    .opacity(0.55)
                    .group_hover(name, |content| content.opacity(1.))
                    .child(content)
            };
            crate::ui::list_row(name, false, theme)
                .group(name)
                .role(Role::Button)
                .aria_label(t(name))
                .tab_index(0)
                .focus_visible(move |row| row.bg(rgb(theme.raised)))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .px(px(8.))
                .py(px(3.))
                .child(faint(t(name).into_any_element()))
                .children(
                    shortcut.map(|shortcut| {
                        faint(crate::ui::keycap(shortcut, theme).into_any_element())
                    }),
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |pane, _, window, cx| {
                    pane.input_focus(cx).focus(window, cx);
                    window.dispatch_action(action.boxed_clone(), cx);
                }))
        }))
}

fn integrated_prompt(shell: &rakit_terminal::ShellContext, ssh: bool) -> bool {
    shell.prompt_revision > 0
        && shell.ssh_startup.is_none()
        && if ssh || shell.remote {
            shell.remote && shell.remote_session != 0 && shell.remote_cwd.is_some()
        } else {
            shell.cwd.is_some()
        }
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.arm_blink(window, cx);
        let pane = cx.entity();
        let prefs = Prefs::get(cx);
        let theme = prefs.theme;
        let line_height = prefs.line_height();
        let font_size = prefs.font_size();
        let base_font = Font {
            weight: FontWeight(f32::from(
                // Thin strokes are one weight step lighter, as in RaKit.
                if prefs.settings.thin_strokes == "always"
                    || prefs.settings.thin_strokes == "highDpi" && window.scale_factor() >= 2.
                {
                    prefs.settings.font_weight - 100
                } else {
                    prefs.settings.font_weight
                },
            )),
            features: if prefs.settings.ligatures {
                FontFeatures::default()
            } else {
                FontFeatures::disable_ligatures()
            },
            ..font(prefs.terminal_font(cx))
        };
        let background = theme.terminal.background;
        let foreground = theme.terminal.foreground;
        self.line = line_height;
        let surface = prefs.surface_fill(background);
        // The composer types in the output's font, ligatures and weight included.
        let composer_font = base_font.clone();
        let ghost_font = composer_font.family.clone();
        // RaKit's editor rows are looser than the terminal grid.
        let composer_line = if self.shell_mode() {
            line_height
        } else {
            px((f32::from(prefs.settings.font_size) * 1.4 * prefs.settings.line_height).round())
        };
        let border = if self.focus.is_focused(window) {
            rgba((theme.accent << 8) | 0x20)
        } else {
            rgba(0)
        };
        let shell = self.terminal.shell_context();
        if let Some((id, received)) = shell.ssh_submission
            && self
                .composer_receipt
                .as_ref()
                .is_some_and(|(pending, _)| *pending == id)
            && let Some((_, draft)) = self.composer_receipt.take()
        {
            if received {
                if self.composer.read(cx).value() == draft {
                    self.composer
                        .update(cx, |editor, cx| editor.set_value("", window, cx));
                }
            } else {
                self.composer_error = Some("SSH did not confirm receipt of the command.");
            }
        }
        let attachment_error = self.attachment_error.clone();
        let composer_error = self.composer_error.map(t);
        let status = self.terminal.status();
        let ssh_failure = status.filter(|_| self.terminal.is_ssh());
        let message = status
            .map(t)
            .or(composer_error)
            .or(attachment_error.as_deref())
            .or(self
                .attachment_upload
                .is_some()
                .then_some(t("Uploading files…")))
            .or(self.input_busy.then_some(t("Input buffer is full.")));
        let (ssh_overlay, ssh_status) = self.render_ssh_startup(shell.ssh_startup, theme, cx);
        if shell.prompt_revision != self.prompt_revision {
            self.prompt_revision = shell.prompt_revision;
            self.refresh_git(shell.cwd.clone(), cx);
            self.start.load = None;
            self.raw = false;
            if std::mem::take(&mut self.return_to_composer)
                && !self.shell_mode()
                && self.focus.is_focused(window)
            {
                self.composer.focus_handle(cx).focus(window, cx);
            }
        }
        self.history
            .note_home(shell.remote_session, &shell.remote_catalog.home);
        let terminal = &self.terminal;
        if self
            .history
            .update(terminal.blocks_revision(), || terminal.blocks())
            && self.find_open
        {
            self.search_blocks(false, cx);
        }
        self.note_finished();
        // Only a pane with nothing to keep gets the full recovery screen.
        let ssh_empty =
            ssh_failure == Some(Terminal::SSH_DISCONNECTED) && self.history.blocks.is_empty();
        self.update_ssh_offer(&shell, cx);
        self.update_ssh_prompt(window, cx);
        self.update_ai(&shell, window, cx);
        self.watch_foreground(cx);
        let composer_hidden = self.update_live(window, cx);
        let live_rows = (self.live() && self.live_rows > 0).then_some(self.live_rows);
        let below = live_rows.map(|rows| line_height * rows as f32 + LIVE_BOTTOM);
        // A full-screen program takes the space at once, as in RaKit.
        let composer_visible = !self.shell_mode() && !composer_hidden && ssh_failure.is_none();
        let inline = self.shell_mode() && self.composer_ready();
        if inline && self.focus.is_focused(window) && self.marked.is_empty() {
            self.composer.focus_handle(cx).focus(window, cx);
        }
        if (ssh_failure.is_some() || self.shell_mode() && !inline)
            && self.composer.focus_handle(cx).is_focused(window)
        {
            self.focus.focus(window, cx);
        }
        self.composer_slot.set(
            composer_visible,
            !self.shell_mode() && !self.terminal.alternate_screen() && ssh_failure.is_none(),
        );
        // As in RaKit, a suggestion for an empty draft takes the placeholder's place.
        let hidden = self.shell_mode()
            || self.composer.read(cx).value().is_empty()
                && self.composer.focus_handle(cx).is_focused(window)
                && self.ghost(cx).is_some();
        if hidden != self.placeholder_hidden {
            self.placeholder_hidden = hidden;
            let text = if hidden { "" } else { t("Enter a command…") };
            self.composer
                .update(cx, |editor, cx| editor.set_placeholder(text, window, cx));
        }
        let blocks = self
            .showing_blocks()
            .then(|| self.render_blocks(line_height, below, base_font.clone(), window, cx));
        // With no live grid under it, the block list takes the whole area. The
        // grid is left unpainted then, so the list needs no opaque backdrop.
        let covered = blocks.is_some() && below.is_none();
        let show_background = !self.terminal.alternate_screen() && self.detected_agent().is_none();
        // Nothing typed or printed yet, so the pane has room for help.
        let blank = !inline
            && show_background
            && status.is_none()
            && message.is_none()
            && shell.ssh_startup.is_none()
            && !shell.busy
            && !self.find_open
            && self.history.blocks.is_empty()
            && self.history.asks.is_empty()
            && (covered || self.terminal.screen_is_blank());
        let show_shortcuts = blank && Prefs::get(cx).settings.show_terminal_shortcuts;
        let mut field = (inline || self.composer_slot.present()).then(|| {
            // Hint lines after the caret take room below the field, as RaKit's do.
            let hint_rows = self
                .ghost(cx)
                .zip(Some(self.composer.read(cx).value().to_string()))
                .and_then(|(command, draft)| {
                    command
                        .strip_prefix(draft.as_str())
                        .map(|rest| rest.split('\n').count().saturating_sub(1))
                })
                .unwrap_or(0)
                .min(composer::MAX_HINT_LINES);
            div()
                .relative()
                // Line the text up with the chips despite the input's own padding.
                .when(!inline, |field| field.mx(px(-4.)).py(px(3.)).min_h(px(30.)))
                .font(composer_font)
                .text_size(font_size)
                .line_height(composer_line)
                .key_context(COMPOSER_KEYS)
                .capture_action(cx.listener(Self::search_shortcut))
                .capture_action(cx.listener(Self::completion_shortcut))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::composer_double_click))
                .capture_action(cx.listener(Self::composer_up))
                .capture_action(cx.listener(Self::composer_down))
                .capture_action(cx.listener(Self::composer_escape))
                .capture_action(cx.listener(Self::completion_tab))
                .capture_action(cx.listener(Self::completion_back_tab))
                .capture_action(cx.listener(Self::completion_enter))
                .capture_action(cx.listener(Self::accept_suggestion))
                .capture_action(cx.listener(Self::accept_at_end))
                .capture_action(cx.listener(Self::accept_word))
                .capture_action(cx.listener(Self::composer_line))
                .capture_action(cx.listener(Self::composer_paste))
                .capture_action(cx.listener(Self::composer_top))
                // After ⌥→ has had the chance to take a suggested word.
                .map(|field| self.with_word_actions(field, cx))
                .capture_key_down(cx.listener(Self::composer_key))
                .child(
                    Textarea::new(&self.composer)
                        .xsmall()
                        .text_size(font_size)
                        .line_height(composer_line)
                        .appearance(false)
                        .disabled(shell.busy)
                        .aria_label(t("Terminal command")),
                )
                .when(hint_rows > 0, |composer| {
                    composer.child(div().h(composer_line * hint_rows as f32))
                })
                .child(self.render_overlay(ghost_font, cx))
        });
        // Leave room to type even when the prompt ends at the right edge.
        let (row, col) = self.caret_cell;
        let mut x = self.cell * col as f32;
        let mut y = line_height * row as f32;
        if x + self.cell * 8. > self.area.width - PAD * 2. {
            x = px(0.);
            y += line_height;
        }
        let scrolled = inline && self.terminal.is_scrolled();
        let lift = if inline && !scrolled {
            // Move the grid and editor together without resizing the PTY.
            (PAD * 2. + y + self.inline_height - self.area.height).max(px(0.))
        } else {
            px(0.)
        };
        let inline_field = inline.then(|| {
            let pane = cx.entity();
            div()
                .absolute()
                .left(PAD + x - px(4.))
                .right(PAD)
                .top(if scrolled {
                    self.area.height
                } else {
                    PAD + y - lift
                })
                .on_children_prepainted(move |bounds, _, cx| {
                    if let Some(bounds) = bounds.first() {
                        pane.update(cx, |pane, cx| {
                            if pane.inline_height != bounds.size.height {
                                pane.inline_height = bounds.size.height;
                                cx.notify();
                            }
                        });
                    }
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_move(|event, _, cx| {
                    if event.pressed_button.is_some() {
                        cx.stop_propagation();
                    }
                })
                .children(field.take())
        });
        let split_hint = (blank && self.alone).then(|| split_hint(theme, window, cx));
        if show_shortcuts {
            self.load_start(cx);
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_drop(cx.listener(Self::drop_external))
            .on_drop(cx.listener(Self::drop_explorer))
            // Cmd+C in the composer copies the output selection when the draft has none.
            .capture_action(cx.listener(|this, _: &Copy, window, cx| {
                if this.composer.read(cx).selected_range().is_empty() {
                    if this.copy_selection(cx) {
                        cx.stop_propagation();
                    } else if this.shell_mode()
                        && this.composer.focus_handle(cx).is_focused(window)
                        && let Some(text) = this.terminal.copy()
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        cx.stop_propagation();
                    }
                }
            }))
            .children(self.render_find(cx))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .relative()
                    .border_1()
                    .border_color(border)
                    .overflow_hidden()
                    .bg(surface)
                    // Full-screen programs and CLI agents draw their own screen; keep it clean.
                    .children(
                        (show_background && !ssh_empty)
                            .then(|| {
                                crate::background::layer(
                                    show_shortcuts
                                        || self.terminal.is_program()
                                        || !self.history.blocks.is_empty(),
                                    cx,
                                )
                            })
                            .flatten()
                            .map(|layer| {
                                let layer = div().absolute().inset_0().child(layer);
                                if show_shortcuts {
                                    layer
                                        .with_animation(
                                            "motif-in",
                                            motion::timing(900),
                                            |layer, delta| layer.opacity(delta),
                                        )
                                        .into_any_element()
                                } else {
                                    layer.into_any_element()
                                }
                            }),
                    )
                    .on_scroll(cx.listener(|this, event, _, cx| this.scroll_wheel(event, cx)))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.focus.focus(window, cx);
                            this.report(event.position, Mouse::Press(1), event.modifiers);
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(|this, event: &MouseUpEvent, _, _| {
                            this.report(event.position, Mouse::Release(1), event.modifiers);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            let (row, col) = this.cell_at(event.position);
                            let url = this.terminal.url_at(row, col as usize);
                            this.right_menu = this.open_live_menu(url, event.position, window, cx);
                            if !this.right_menu {
                                this.report(event.position, Mouse::Press(2), event.modifiers);
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseUpEvent, _, _| {
                            if !std::mem::take(&mut this.right_menu) {
                                this.report(event.position, Mouse::Release(2), event.modifiers);
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseUpEvent, _, cx| {
                            if let Some((url, origin)) = this.link_press.take() {
                                if (event.position.x - origin.x).abs() <= px(3.)
                                    && (event.position.y - origin.y).abs() <= px(3.)
                                {
                                    cx.open_url(&url);
                                }
                            } else if this.detected_agent().is_some() && !event.modifiers.shift {
                                this.agent_release(event, cx);
                            } else {
                                this.report(event.position, Mouse::Release(0), event.modifiers);
                            }
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, _, _| {
                            this.link_press = None;
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.focus.focus(window, cx);
                            // The live grid takes the arrows back from the blocks.
                            this.history.clear_selection();
                            let (row, col) = this.cell_at(event.position);
                            this.link_press = (event.click_count == 1
                                && !event.modifiers.shift
                                && !event.modifiers.alt
                                && !event.modifiers.control)
                                .then(|| this.terminal.url_at(row, col as usize))
                                .flatten()
                                .map(|url| (url, event.position));
                            if this.link_press.is_some()
                                || this.detected_agent().is_some()
                                || !this.report(event.position, Mouse::Press(0), event.modifiers)
                            {
                                this.click(event, cx);
                            }
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        match event.pressed_button {
                            Some(MouseButton::Left) => {
                                if this.link_press.is_some()
                                    || this.detected_agent().is_some()
                                    || !this.report(event.position, Mouse::Drag(0), event.modifiers)
                                {
                                    this.select(event.position, true);
                                    cx.notify();
                                }
                            }
                            Some(MouseButton::Middle) => {
                                this.report(event.position, Mouse::Drag(1), event.modifiers);
                            }
                            Some(MouseButton::Right) if !this.right_menu => {
                                this.report(event.position, Mouse::Drag(2), event.modifiers);
                            }
                            None if this.terminal.mouse_motion() => {
                                this.report(event.position, Mouse::Move, event.modifiers);
                            }
                            _ => {}
                        }
                    }))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, cx| {
                                let font = base_font.clone();
                                let probe = TextRun {
                                    len: 1,
                                    font: font.clone(),
                                    color: rgb(foreground).into(),
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                };
                                let cell = window
                                    .text_system()
                                    .shape_line("M".into(), font_size, &[probe], None)
                                    .width();
                                let available = bounds.size - size(PAD * 2., PAD * 2.);
                                // A block leaves room for its heading above the output.
                                let heading = if pane.read(cx).heads_blocks() { 3. } else { 0. };
                                let size = Size {
                                    cols: (available.width / cell).clamp(2., 500.) as u16,
                                    rows: (available.height / line_height - heading).clamp(2., 300.)
                                        as u16,
                                };
                                // A running command grows upward from the bottom.
                                let origin = match live_rows {
                                    Some(rows) => point(
                                        bounds.left() + PAD,
                                        bounds.bottom()
                                            - LIVE_BOTTOM
                                            - line_height * rows.min(size.rows as usize) as f32,
                                    ),
                                    None => bounds.origin + point(PAD, PAD - lift),
                                };
                                let (frame, marked, focus) = pane.update(cx, |pane, cx| {
                                    if pane.area != bounds.size {
                                        pane.area = bounds.size;
                                        cx.notify();
                                    }
                                    // Finished blocks wrap at the same width as the grid.
                                    if pane.history.wrap(size.cols.into()) {
                                        cx.notify();
                                    }
                                    pane.origin = origin;
                                    if inline && pane.cell != cell {
                                        cx.notify();
                                    }
                                    pane.cell = cell;
                                    if size != pane.size {
                                        pane.size = size;
                                        pane.terminal.resize(size);
                                    }
                                    let frame = pane.terminal.frame();
                                    pane.cursor = frame.cursor;
                                    if inline && pane.caret_cell != frame.caret_cell {
                                        cx.notify();
                                    }
                                    pane.caret_cell = frame.caret_cell;
                                    (frame, pane.marked.clone(), pane.focus.clone())
                                });
                                window.handle_input(
                                    &focus,
                                    ElementInputHandler::new(bounds, pane.clone()),
                                    cx,
                                );
                                if covered {
                                    return;
                                }
                                for run in frame.runs {
                                    let start = origin
                                        + point(
                                            cell * run.col as f32,
                                            line_height * run.row as f32,
                                        );
                                    if run.bg != background {
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                start,
                                                gpui::size(cell * run.width as f32, line_height),
                                            ),
                                            rgb(run.bg),
                                        ));
                                    }
                                    let mut font = font.clone();
                                    if run.bold {
                                        font.weight = FontWeight::BOLD;
                                    }
                                    if run.italic {
                                        font.style = FontStyle::Italic;
                                    }
                                    let metrics_cell = cell;
                                    let cell = run.text.is_ascii().then_some(cell);
                                    let metrics = (font_size, line_height);
                                    paint_text(
                                        run.text, font, run.fg, cell, metrics, start, window, cx,
                                    );
                                    for (shown, y) in [
                                        (run.underline, line_height - px(2.)),
                                        (run.strikeout, line_height / 2.),
                                    ] {
                                        if shown {
                                            window.paint_quad(fill(
                                                Bounds::new(
                                                    start + point(px(0.), y),
                                                    gpui::size(
                                                        metrics_cell * run.width as f32,
                                                        px(1.),
                                                    ),
                                                ),
                                                rgb(run.fg),
                                            ));
                                        }
                                    }
                                }
                                let blinked = pane.read(cx).blinked;
                                let cursor = frame.cursor.filter(|_| !blinked && !inline);
                                if !marked.is_empty() {
                                    let (row, col) = frame.caret_cell;
                                    let start =
                                        origin + point(cell * col as f32, line_height * row as f32);
                                    let run = TextRun {
                                        len: marked.len(),
                                        font,
                                        color: rgb(foreground).into(),
                                        background_color: Some(rgb(theme.accent_soft).into()),
                                        underline: Some(UnderlineStyle {
                                            thickness: px(1.),
                                            ..Default::default()
                                        }),
                                        strikethrough: None,
                                    };
                                    let line = window.text_system().shape_line(
                                        marked.into(),
                                        font_size,
                                        &[run],
                                        None,
                                    );
                                    window.paint_quad(fill(
                                        Bounds::new(start, gpui::size(line.width(), line_height)),
                                        rgb(background),
                                    ));
                                    let _ = line.paint(
                                        start,
                                        line_height,
                                        TextAlign::Left,
                                        None,
                                        window,
                                        cx,
                                    );
                                } else if let Some((row, col, caret)) = cursor {
                                    let start =
                                        origin + point(cell * col as f32, line_height * row as f32);
                                    let (offset, dimensions) = match caret {
                                        Caret::Block => {
                                            (point(px(0.), px(0.)), gpui::size(cell, line_height))
                                        }
                                        Caret::Beam => {
                                            (point(px(0.), px(0.)), gpui::size(px(2.), line_height))
                                        }
                                        Caret::Underline => (
                                            point(px(0.), line_height - px(2.)),
                                            gpui::size(cell, px(2.)),
                                        ),
                                    };
                                    window.paint_quad(fill(
                                        Bounds::new(start + offset, dimensions),
                                        rgba((theme.cursor << 8) | 0x70),
                                    ));
                                }
                            },
                        )
                        .size_full(),
                    )
                    .children(inline_field)
                    .children(blocks)
                    .children(show_shortcuts.then(|| self.empty_shortcuts(theme, window, cx)))
                    .children(split_hint)
                    .children(ssh_overlay)
                    .children(self.render_flash(theme))
                    .children(
                        ssh_failure
                            .filter(|_| ssh_empty)
                            .map(|status| self.render_ssh_recovery(status, true, theme, cx)),
                    ),
            )
            .children(ssh_status)
            .children(
                ssh_failure
                    .filter(|_| !ssh_empty)
                    .map(|status| self.render_ssh_recovery(status, false, theme, cx)),
            )
            .children(self.render_history(window, cx))
            .children(self.render_picker(window, cx))
            .children(self.render_ssh_offer(theme, cx))
            .children(self.render_menu(cx))
            .children(self.composer_slot.present().then(|| {
                let focused = self.composer.focus_handle(cx).is_focused(window);
                let composer = crate::ui::composer_card(focused, theme)
                    .child(self.context_row(&shell, message, theme, cx))
                    .children(field.take());
                // The margin keeps the card's glow inside the slot's clip.
                let composer = div()
                    .px(px(crate::ui::COMPOSER_MARGIN))
                    .pt(px(4.))
                    .pb(px(crate::ui::COMPOSER_MARGIN))
                    .bg(surface)
                    .child(composer);
                self.composer_slot.wrap(composer)
            }))
            .children(self.block_menu(cx))
            .children(self.render_ai(theme, window, cx))
            .children(self.render_agent_bar(self.live_place(&shell), theme, cx))
            .children(self.render_ssh_prompt(theme, window, cx))
            .children(message.filter(|_| self.shell_mode()).map(|message| {
                div()
                    .px(px(14.))
                    .py(px(4.))
                    .text_size(ui_text(12.))
                    .text_color(rgb(theme.warning))
                    .child(message.to_owned())
            }))
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_text(
    text: String,
    font: Font,
    color: u32,
    cell: Option<Pixels>,
    (font_size, line_height): (Pixels, Pixels),
    start: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let run = TextRun {
        len: text.len(),
        font,
        color: rgb(color).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text.into(), font_size, &[run], cell);
    let _ = line.paint(start, line_height, TextAlign::Left, None, window, cx);
}

impl EntityInputHandler for Pane {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<_> = self.marked.encode_utf16().collect();
        let text = String::from_utf16(units.get(range.clone())?).ok()?;
        *adjusted = Some(range);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.marked_selection.clone(),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        self.marked_selection = 0..0;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.marked.is_empty() {
            self.marked.clear();
            self.marked_selection = 0..0;
            cx.notify();
        }
        if self.composer_ready() {
            self.compose(text, window, cx);
            return;
        }
        // Typing over a selection in an agent's input replaces it.
        self.delete_agent_selection(cx);
        self.input(text.as_bytes(), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked.clear();
        self.marked.push_str(text);
        let end = text.encode_utf16().count();
        self.marked_selection =
            selection.map_or(end..end, |range| range.start.min(end)..range.end.min(end));
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (row, col) = self.caret_cell;
        Some(Bounds::new(
            self.origin + point(self.cell * col as f32, self.line * row as f32),
            size(self.cell, self.line),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Instant, Pane, Prefs, Size, Terminal, bind_composer};

    #[test]
    fn ps1_requires_a_confirmed_prompt_for_the_current_session() {
        let mut shell = rakit_terminal::ShellContext::default();
        shell.cwd = Some("/tmp".into());
        assert!(!super::integrated_prompt(&shell, false));
        shell.prompt_revision = 1;
        assert!(super::integrated_prompt(&shell, false));
        assert!(!super::integrated_prompt(&shell, true));
        shell.remote = true;
        shell.remote_session = 2;
        assert!(!super::integrated_prompt(&shell, false));
        shell.remote_cwd = Some("/srv".into());
        assert!(super::integrated_prompt(&shell, true));
    }

    #[gpui::test]
    fn ps1_edits_inline_and_returns_after_interactive_input(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let size = Size { cols: 80, rows: 24 };
        let (terminal, _events, worker) =
            Terminal::start(size, Some(dir.path().to_owned()), || Ok(())).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while terminal.shell_context().prompt_revision == 0 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_composer(cx);
            cx.set_global(Prefs::new(rakit_core::settings::Settings {
                terminal_input: super::TerminalInput::Ps1,
                completions_while_typing: false,
                ..Default::default()
            }));
            cx.set_global(crate::history::History::default());
            cx.bind_keys(crate::workspace::bindings(
                &rakit_core::keybindings::parse(None),
                cx,
            ));
        });
        cx.executor().allow_parking();
        let (pane, cx) = cx.add_window_view(|window, cx| Pane::new(terminal, size, window, cx));
        pane.update_in(cx, |pane, window, cx| pane.focus.focus(window, cx));
        cx.run_until_parked();
        let draft = |cx: &mut gpui::VisualTestContext| {
            pane.read_with(cx, |pane, cx| pane.composer.read(cx).value().to_string())
        };
        pane.read_with(cx, |pane, _| {
            assert!(pane.broadcast_target().is_some());
            assert!(pane.inline_height > gpui::px(0.));
            assert!(!pane.composer_slot.present());
        });
        cx.simulate_input("abc");
        cx.simulate_keystrokes("left cmd-backspace");
        assert_eq!(draft(cx), "c");
        cx.simulate_keystrokes("cmd-delete shift-enter");
        assert_eq!(draft(cx), "\n");
        cx.simulate_keystrokes("cmd-backspace");
        assert_eq!(draft(cx), "");
        cx.simulate_input("abc");
        cx.simulate_keystrokes("shift-left");
        cx.simulate_input("d");
        assert_eq!(draft(cx), "abd");
        cx.simulate_keystrokes("cmd-backspace");
        cx.simulate_input("printf '\\n%.0s' {1..320}; read answer");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert!(!pane.read_with(cx, |pane, _| pane.composer_ready()));
        assert!(pane.read_with(cx, |pane, _| pane.broadcast_target().is_none()));
        cx.simulate_input("ok");
        cx.simulate_keystrokes("enter");
        while !pane.read_with(cx, |pane, _| pane.composer_ready()) {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        pane.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        cx.simulate_input("true");
        pane.update(cx, |pane, cx| {
            pane.terminal.scroll_lines(5);
            assert!(pane.terminal.is_scrolled());
            cx.notify();
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        assert_eq!(draft(cx), "true");
        assert!(!pane.read_with(cx, |pane, _| pane.terminal.is_scrolled()));
        cx.simulate_keystrokes("cmd-backspace");
        cx.simulate_input("next");
        assert_eq!(draft(cx), "next");
        let mac = cfg!(target_os = "macos");
        cx.simulate_keystrokes(if mac { "cmd-a cmd-x" } else { "ctrl-a ctrl-x" });
        assert_eq!(draft(cx), "");
        cx.simulate_keystrokes(if mac { "cmd-v" } else { "ctrl-v" });
        assert_eq!(draft(cx), "next");
        cx.simulate_keystrokes(if mac { "cmd-z" } else { "ctrl-z" });
        assert_eq!(draft(cx), "");
        cx.simulate_keystrokes(if mac { "cmd-shift-z" } else { "ctrl-shift-z" });
        assert_eq!(draft(cx), "next");
        cx.simulate_keystrokes("ctrl-r");
        assert!(pane.read_with(cx, |pane, _| pane.search_open));
        pane.update(cx, |pane, _| {
            pane.terminal_input = super::TerminalInput::Raw;
            assert!(!pane.composer_ready());
        });

        worker.join();
    }
}
