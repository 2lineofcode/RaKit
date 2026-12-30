use super::*;

fn composer_shortcut(action: &str) -> Option<Box<dyn Action>> {
    match action {
        "terminal:history" => Some(Box::new(ComposerHistorySearch)),
        "terminal:completions" => Some(Box::new(ComposerCompletion)),
        _ => None,
    }
}

pub(crate) const TERMINAL_CONTEXT: &str = "TerminalWorkspace";

/// Key bindings for the ported actions, from the RaKit catalog plus user overrides.
pub fn bindings(map: &BTreeMap<String, Vec<String>>, cx: &App) -> Vec<KeyBinding> {
    shortcut_bindings(map, false, cx)
}

pub(crate) fn unbindings(map: &BTreeMap<String, Vec<String>>, cx: &App) -> Vec<KeyBinding> {
    shortcut_bindings(map, true, cx)
}

fn shortcut_bindings(
    map: &BTreeMap<String, Vec<String>>,
    remove: bool,
    cx: &App,
) -> Vec<KeyBinding> {
    let mut bindings = Vec::new();
    for (action, chords) in map {
        let context = match keybindings::scope(action) {
            Scope::Workspace | Scope::Palette => None,
            Scope::Terminal
                if matches!(action.as_str(), "terminal:history" | "terminal:completions") =>
            {
                Some(COMPOSER_INPUT_KEYS)
            }
            Scope::Terminal => Some(TERMINAL_CONTEXT),
            Scope::Notes => Some(crate::notes::CONTEXT),
            Scope::Database => Some(crate::database::CONTEXT),
            Scope::Monitor => Some(crate::system_monitor::CONTEXT),
            Scope::Docker => Some(crate::docker::CONTEXT),
        };
        for chord in chords {
            // History search reserves Option+S for its outcome filter.
            let context = if action == "workspace:system-monitor" && chord == "alt-s" {
                Some("!HistorySearch")
            } else {
                context
            }
            .map(|context| {
                Rc::new(KeyBindingContextPredicate::parse(context).expect("shortcut context"))
            });
            let mut bind = |action: Box<dyn Action>| {
                let action = if remove {
                    Box::new(Unbind(action.name().into()))
                } else {
                    action
                };
                bindings.extend(KeyBinding::load(
                    chord,
                    action,
                    context.clone(),
                    false,
                    None,
                    cx,
                ));
            };
            macro_rules! bind {
                ($action:expr) => {
                    bind(Box::new($action))
                };
            }
            match action.as_str() {
                "workspace:menu" => bind!(OpenWorkspaceMenu),
                "workspace:ssh" => bind!(OpenSsh),
                "workspace:notes" => bind!(OpenNotes),
                "workspace:database" => bind!(OpenDatabase),
                "database:add-connection" => {
                    bind!(crate::database::AddConnection)
                }
                "database:format-sql" => {
                    bind!(crate::database::FormatSql)
                }
                "database:refresh-all" => {
                    bind!(crate::database::RefreshAll)
                }
                "notes:sidebar" => bind!(crate::notes::ToggleSidebar),
                "monitor:sidebar" => bind!(crate::system_monitor::ToggleSidebar),
                "docker:sidebar" => bind!(crate::docker::ToggleSidebar),
                "database:sidebar" => bind!(crate::database::ToggleSidebar),
                "monitor:find" => bind!(crate::system_monitor::FindProcesses),
                "database:find" => bind!(crate::database::FilterObjects),
                "notes:new" => bind!(crate::notes::NewNote),
                "notes:preview" => bind!(crate::notes::ToggleReading),
                "notes:search" => bind!(crate::notes::SearchNotes),
                "notes:save" => bind!(crate::notes::SaveNotes),
                "workspace:palette" => bind!(OpenPalette),
                "workspace:palette-saved" => bind!(OpenSavedCommands),
                "workspace:palette-files" => bind!(OpenFiles),
                "terminal:previous-block" => bind!(Blocks(BlockCommand::Previous)),
                "terminal:block-start" => bind!(Blocks(BlockCommand::Start)),
                "terminal:block-end" => bind!(Blocks(BlockCommand::End)),
                "terminal:bookmark-up" => bind!(Blocks(BlockCommand::BookmarkUp)),
                "terminal:bookmark-down" => bind!(Blocks(BlockCommand::BookmarkDown)),
                "terminal:filter" => bind!(Blocks(BlockCommand::Filter)),
                "terminal:timeline" => bind!(Blocks(BlockCommand::Timeline)),
                "terminal:sticky-pane" => bind!(Blocks(BlockCommand::Sticky)),
                "terminal:new-tab" => bind!(NewTab),
                "terminal:reopen-tab" => bind!(ReopenTab),
                "workspace:close" => bind!(ClosePane),
                "terminal:close-tab" => bind!(CloseTab),
                "terminal:next-tab" => bind!(NextTab),
                "terminal:previous-tab" => bind!(PreviousTab),
                "terminal:split-right" => bind!(SplitRight),
                "terminal:split-down" => bind!(SplitDown),
                "terminal:next-pane" => bind!(NextPane),
                "terminal:previous-pane" => bind!(PreviousPane),
                "terminal:pane-left" => bind!(FocusLeft),
                "terminal:pane-right" => bind!(FocusRight),
                "terminal:pane-up" => bind!(FocusUp),
                "terminal:pane-down" => bind!(FocusDown),
                "terminal:maximize" => bind!(Maximize),
                "terminal:sync-scroll" => bind!(SyncScroll),
                "workspace:zen" => bind!(ToggleZen),
                "workspace:floating-terminal" => bind!(ToggleFloating),
                "terminal:focus" | "terminal:focus-pane" => bind!(FocusComposer),
                "terminal:save" => bind!(SaveCommand),
                "terminal:explorer" => bind!(ToggleExplorer),
                "terminal:files" => bind!(ShowFiles),
                "workspace:settings" => bind!(OpenSettings),
                "workspace:network" => bind!(OpenNetwork),
                "workspace:system-monitor" => bind!(OpenSystemMonitor),
                "workspace:agent-dashboard" => bind!(OpenAgentDashboard),
                "workspace:docker" => bind!(OpenDocker),
                "terminal:sticky-all" => bind!(StickyAll),
                "terminal:search" => bind!(GlobalSearch),
                "terminal:hidden-files" => bind!(HiddenFiles),
                "terminal:preview" => bind!(TogglePreview),
                "terminal:git" => bind!(ToggleGit),
                "terminal:find" => bind!(FindTerminal),
                "terminal:history" | "terminal:completions" => {
                    if let Some(action) = composer_shortcut(action) {
                        bind(action);
                    }
                }
                "terminal:clear" => bind!(ClearTerminal),
                "terminal:font-increase" => bind!(FontIncrease),
                "terminal:font-decrease" => bind!(FontDecrease),
                name => {
                    if let Some(number) = name
                        .strip_prefix("terminal:tab-")
                        .and_then(|number| number.parse::<usize>().ok())
                        .filter(|number| (1..=10).contains(number))
                    {
                        bind!(SelectTab(number - 1));
                    }
                }
            }
        }
    }
    bindings
}

#[cfg(test)]
mod tests {
    use super::{Prefs, test_support};

    #[gpui::test]
    fn sticky_shortcut_respects_global_setting(cx: &mut gpui::TestAppContext) {
        let (harness, view, cx) = test_support::open(cx);
        test_support::idle(&view, cx);
        let pane = view.read_with(cx, |ws, _| ws.active_panes()[0].clone());
        for (enabled, expected_off) in [(false, false), (true, true), (false, true), (true, false)]
        {
            cx.update(|_, cx| cx.global_mut::<Prefs>().settings.sticky_headers = enabled);
            cx.simulate_keystrokes("ctrl-s");
            cx.run_until_parked();
            pane.read_with(cx, |pane, _| assert_eq!(pane.sticky_off(), expected_off));
        }
        harness.close(cx);
    }
}
