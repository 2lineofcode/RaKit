//! Terminal pane state and coordination between the shell, composer and output.

mod agent_keys;
mod ai;
mod ai_answer;
mod attach;
mod block_tools;
mod blocks;
mod chrome;
mod completion;
mod composer;
mod drop;
mod find;
mod git_watch;
mod highlight;
mod history;
mod input;
mod keys;
mod lifecycle;
mod pairing;
mod picker;
mod render;
mod rerun;
mod select;
mod ssh_prompt;
mod ssh_save;
mod ssh_startup;
mod start;
mod sync_scroll;
mod words;

pub(crate) use attach::{agent_icon, is_agent_executable};
pub use ssh_save::SaveHost;
pub use start::{ChooseProject, OpenHost};
pub use sync_scroll::Scrolled;

use crate::dropdown::{Dropdown, Picked};
use crate::motion;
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
    git_watch: Option<git_watch::Watch>,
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
    pair_run: Option<pairing::PairRun>,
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
    /// None when there are no sessions, otherwise the number waiting for input.
    pub(crate) inbox_waiting: Option<usize>,
    /// Folder, branch and inbox anchors in window coordinates.
    chips: Rc<[Cell<Bounds<Pixels>>; 3]>,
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

/// Seconds a command has to run for its end to be marked.
const LONG_COMMAND: f64 = 5.;
const FLASH: std::time::Duration = std::time::Duration::from_millis(1200);

pub struct ReconnectSsh;

pub struct ShowInbox(pub Point<Pixels>);
impl EventEmitter<ShowInbox> for Pane {}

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
