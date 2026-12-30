//! Pane creation, session replacement and cleanup.

use super::*;

impl Drop for Pane {
    fn drop(&mut self) {
        if let Some(stop) = self.attachment_upload.take() {
            stop.store(true, std::sync::atomic::Ordering::Release);
        }
    }
}

impl Pane {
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
                    // Leave the draft for review if Enter beats the first context lookup.
                    if matches!(
                        this.terminal.kube_context(&draft),
                        Some(rakit_terminal::KubeContext::Loading)
                    ) {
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
            git_watch: None,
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
            inbox_waiting: None,
            chips: Rc::default(),
            composer_slot: motion::Slot::default(),
            joke: super::chrome::random_joke(),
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
        let (terminal, changes, worker) =
            self.terminal
                .restart_local(self.size, Prefs::get(cx).settings.lazy_nvm, || {
                    rakit_core::DataDir::from_env().map(|_| ())
                })?;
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
}
