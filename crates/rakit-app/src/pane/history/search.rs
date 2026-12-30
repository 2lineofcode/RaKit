//! History catalog loading, filtering and result selection.

use super::*;

impl Pane {
    pub(in crate::pane) fn search_shortcut(
        &mut self,
        _: &crate::pane::ComposerHistorySearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composer.read(cx).is_composing() || self.search.read(cx).is_composing() {
            return;
        }
        if self.search_open {
            let count = self.results(cx).len();
            self.search_index = (self.search_index + 1).min(count.saturating_sub(1));
            self.history_scroll
                .scroll_to_item(count.saturating_sub(self.search_index + 1));
            cx.notify();
        } else {
            self.end_last_argument(cx);
            self.open_search(window, cx);
        }
        cx.stop_propagation();
    }

    pub(in crate::pane) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.history_scope();
        let Some(scope) = scope else {
            return;
        };
        if self.composer.read(cx).is_composing() || !self.composer_ready() {
            return;
        }
        self.sync_history_scope(Some(scope));
        self.cancel_preview(window, cx);
        self.close_menu(cx);
        self.command_history.search_scope = Some(scope);
        self.search_open = true;
        self.search_index = 0;
        self.search.update(cx, |query, cx| {
            query.set_value("", window, cx);
        });
        self.search.focus_handle(cx).focus(window, cx);
        self.history_scroll.scroll_to_bottom();
        self.command_history.filter = SearchFilter::default();
        self.load_catalog(scope, cx);
        self.refresh_search(cx);
    }

    /// The other servers' history and this folder's repository, both read off
    /// the main thread.
    fn load_catalog(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.command_history.everywhere = None;
        self.command_history.project_root = None;
        let cwd = (scope == Scope::Local)
            .then(|| self.terminal.shell_context().cwd)
            .flatten();
        let agents = Prefs::get(cx).settings.agent_commands.clone();
        let read = cx.background_spawn(async move {
            let data = DataDir::from_env().ok()?;
            let root = cwd.and_then(|cwd| {
                let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
                rakit_core::projects::root_of(cwd.as_ref(), home.as_deref())?
                    .into_os_string()
                    .into_string()
                    .ok()
            });
            let mut entries = stored_history::load_all(&data).unwrap_or_default();
            if !agents.is_empty() {
                entries.retain(|(_, entry)| !rakit_core::agent::invokes(&entry.command, &agents));
            }
            Some((entries, root))
        });
        self.command_history._catalog = Some(cx.spawn(async move |this, cx| {
            let Some((everywhere, root)) = read.await else {
                return;
            };
            let _ = this.update(cx, |pane, cx| {
                pane.command_history.everywhere = Some(Arc::new(everywhere));
                pane.command_history.project_root = root;
                pane.refresh_search(cx);
            });
        }));
    }

    pub(in crate::pane) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_search(cx);
        self.composer.focus_handle(cx).focus(window, cx);
    }

    pub(in crate::pane) fn dismiss_search(&mut self, cx: &mut Context<Self>) {
        self.command_history.search_scope = None;
        self.command_history.search = None;
        self.command_history.everywhere = None;
        self.command_history._catalog = None;
        self.search_open = false;
        cx.notify();
    }

    pub(super) fn refresh_search(&mut self, cx: &mut Context<Self>) {
        self.command_history.search = None;
        self.update_search(cx);
        cx.notify();
    }

    pub(in crate::pane) fn update_search(&mut self, cx: &mut Context<Self>) {
        let Some(scope) = self.active_search(cx) else {
            return;
        };
        let query = self.search.read(cx).value().to_string();
        let filter = self.command_history.filter.clone();
        if self
            .command_history
            .search
            .as_ref()
            .is_some_and(|search| search.query == query && search.filter == filter)
        {
            return;
        }
        let current = self.current_host(scope);
        // Entries of the pane's own scope, unless the filter looks elsewhere.
        let mut own = matches!(filter.hosts, Hosts::Current | Hosts::Every)
            || matches!(&filter.hosts, Hosts::Server(host) if Some(host) == current.as_ref())
            || filter.hosts == Hosts::Local && scope == Scope::Local;
        let entries: Vec<Entry> = if own {
            self.history_entries(scope, cx).cloned().collect()
        } else {
            Vec::new()
        };
        // A remote pane with no known host has only what is in memory.
        own = own && (scope == Scope::Local || current.is_some());
        let everywhere = self.command_history.everywhere.clone();
        let shell = self.terminal.shell_context();
        let filters = Filters {
            directory: filter
                .directory
                .then(|| shell.remote_cwd.clone().or(shell.cwd.clone()))
                .flatten(),
            project: filter
                .project
                .then(|| self.command_history.project_root.clone())
                .flatten(),
            outcome: filter.outcome,
            period: filter.period,
            sort: filter.sort,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let done = stop.clone();
        let session = match scope {
            Scope::Local => History::session_commands(cx, self.history_owner),
            Scope::Remote(_) => {
                let mut session: HashSet<String> = self
                    .command_history
                    .remote
                    .iter()
                    .map(|entry| entry.command.clone())
                    .collect();
                if let Some((host, history)) = self
                    .command_history
                    .remote_host
                    .as_ref()
                    .zip(cx.try_global::<HostHistory>())
                {
                    session.extend(history.session_commands(host, self.history_owner));
                }
                session
            }
        };
        let hosts = filter.hosts.clone();
        let searched = cx.background_spawn({
            let query = query.clone();
            async move {
                // Stored rows the pane's own list does not already hold.
                let other = |host: &Option<HistoryHost>| match &hosts {
                    Hosts::Current => false,
                    Hosts::Every => !(own && *host == current),
                    Hosts::Local => !own && host.is_none(),
                    Hosts::Server(wanted) => !own && host.as_ref() == Some(wanted),
                };
                let stored = everywhere.as_deref().map(Vec::as_slice).unwrap_or_default();
                let mut all: Vec<(Option<&HistoryHost>, &Entry)> = entries
                    .iter()
                    .map(|entry| (current.as_ref(), entry))
                    .collect();
                all.extend(
                    stored
                        .iter()
                        .rev()
                        .filter(|(host, _)| other(host))
                        .map(|(host, entry)| (host.as_ref(), entry)),
                );
                if hosts == Hosts::Every {
                    // Interleave the sources; a stable sort keeps undated lines in order.
                    all.sort_by_key(|(_, entry)| std::cmp::Reverse(entry.started_at));
                }
                let all = all
                    .into_iter()
                    .take_while(|_| !cancelled.load(Ordering::Acquire));
                history::query(all, &query, &filters, RESULTS, &session)
            }
        });
        let task = cx.spawn(async move |this, cx| {
            let results = searched.await;
            if done.load(Ordering::Acquire) {
                return;
            }
            let _ = this.update(cx, |pane, cx| {
                if let Some(search) = pane.command_history.search.as_mut() {
                    search.results = Some(results);
                    cx.notify();
                }
            });
        });
        self.command_history.search = Some(Search {
            query,
            filter,
            results: None,
            _task: task,
            stop,
        });
        cx.notify();
    }

    /// The server of the pane's own history; `None` for this computer.
    pub(super) fn current_host(&self, scope: Scope) -> Option<HistoryHost> {
        match scope {
            Scope::Local => None,
            Scope::Remote(_) => self.command_history.remote_host.clone(),
        }
    }

    /// Step one filter to its next value and search again.
    pub(in crate::pane) fn step_filter(&mut self, chip: Chip, cx: &mut Context<Self>) {
        let Some(scope) = self.active_search(cx) else {
            return;
        };
        let current = self.current_host(scope);
        let history = &mut self.command_history;
        let filter = &mut history.filter;
        match chip {
            Chip::Directory => filter.directory = !filter.directory,
            Chip::Project => {
                filter.project = !filter.project && history.project_root.is_some();
            }
            Chip::Hosts => {
                let mut choices = vec![Hosts::Current, Hosts::Every];
                if matches!(scope, Scope::Remote(_)) {
                    choices.push(Hosts::Local);
                }
                let mut servers: Vec<HistoryHost> = Vec::new();
                for host in history
                    .everywhere
                    .iter()
                    .flat_map(|stored| stored.iter())
                    .filter_map(|(host, _)| host.as_ref())
                {
                    if Some(host) != current.as_ref() && !servers.contains(host) {
                        servers.push(host.clone());
                    }
                }
                choices.extend(servers.into_iter().map(Hosts::Server));
                let at = choices.iter().position(|choice| *choice == filter.hosts);
                filter.hosts = choices[at.map_or(0, |at| (at + 1) % choices.len())].clone();
            }
            Chip::Outcome => {
                filter.outcome = match filter.outcome {
                    Outcome::Any => Outcome::Succeeded,
                    Outcome::Succeeded => Outcome::Failed,
                    Outcome::Failed => Outcome::Any,
                }
            }
            Chip::Period => {
                filter.period = match filter.period {
                    Period::Any => Period::Hour,
                    Period::Hour => Period::Day,
                    Period::Day => Period::Week,
                    Period::Week => Period::Month,
                    Period::Month => Period::Any,
                }
            }
            Chip::Sort => {
                filter.sort = match filter.sort {
                    Sort::Match => Sort::Recent,
                    Sort::Recent => Sort::MostUsed,
                    Sort::MostUsed => Sort::Duration,
                    Sort::Duration => Sort::Match,
                }
            }
            Chip::Clear => *filter = SearchFilter::default(),
        }
        self.search_index = 0;
        self.history_scroll.scroll_to_bottom();
        self.update_search(cx);
        cx.notify();
    }

    pub(super) fn results(&self, cx: &App) -> &[Found] {
        if self.active_search(cx).is_some()
            && let Some(search) = &self.command_history.search
            && search.query == *self.search.read(cx).value()
            && search.filter == self.command_history.filter
        {
            return search.results.as_deref().unwrap_or_default();
        }
        &[]
    }

    pub(super) fn result_command(&self, index: usize, cx: &App) -> Option<&str> {
        self.results(cx)
            .get(index)
            .map(|found| found.command.as_str())
    }

    /// Whether ⌘Enter may run the highlighted result at once: not one that was
    /// only run on another computer.
    pub(in crate::pane) fn selection_runs_here(&self, cx: &App) -> bool {
        let Some(scope) = self.active_search(cx) else {
            return false;
        };
        let results = self.results(cx);
        let index = self.search_index.min(results.len().saturating_sub(1));
        results
            .get(index)
            .is_some_and(|found| runs_on(scope, &found.host, &self.current_host(scope)))
    }

    /// The command highlighted in history, which ⌘S saves.
    pub fn search_selection(&self, cx: &App) -> Option<String> {
        if !self.search_open {
            return self
                .active_nav(cx)
                .map(|nav| nav.matches[nav.index].clone());
        }
        let results = self.results(cx);
        let index = self.search_index.min(results.len().checked_sub(1)?);
        self.result_command(index, cx).map(str::to_owned)
    }

    pub(in crate::pane) fn choose(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search.read(cx).is_composing() {
            return;
        }
        let last = self.results(cx).len().saturating_sub(1);
        if let Some(command) = self.result_command(index.min(last), cx).map(str::to_owned) {
            self.set_draft(&command, window, cx);
            self.close_search(window, cx);
        }
    }
}
