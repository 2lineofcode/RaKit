use super::{Ai, Pane, Prefs, RecentCommand, Scope};
use gpui::{Entity, TestAppContext, VisualTestContext};
use rakit_terminal::{Size, Terminal, Worker};

fn open<'a>(
    dir: &std::path::Path,
    cx: &'a mut TestAppContext,
) -> (Entity<Pane>, Worker, &'a mut VisualTestContext) {
    use std::time::{Duration, Instant};
    let size = Size { cols: 80, rows: 24 };
    let (terminal, _events, worker) =
        Terminal::start(size, Some(dir.to_owned()), || Ok(())).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while terminal.shell_context().prompt_revision == 0 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Default::default()));
        cx.set_global(crate::history::History::default());
    });
    cx.executor().allow_parking();
    let (pane, cx) = cx.add_window_view(|window, cx| Pane::new(terminal, size, window, cx));
    (pane, worker, cx)
}

#[gpui::test]
fn turning_off_terminal_context_also_disables_project_snippets(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (pane, worker, cx) = open(dir.path(), cx);
    pane.update_in(cx, |pane, window, cx| {
        pane.reset_ai(Scope::from_shell(&pane.terminal.shell_context()));
        pane.composer
            .update(cx, |editor, cx| editor.set_value("?? ", window, cx));
        cx.notify();
    });
    let click = |id: &'static str, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        let bounds = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"));
        cx.simulate_click(bounds.center(), Default::default());
        cx.run_until_parked();
    };
    click("ai-context", cx);
    click("ai-project", cx);
    pane.read_with(cx, |pane, _| assert!(pane.ai.share_project));
    click("ai-context", cx);
    pane.read_with(cx, |pane, _| {
        assert!(!pane.ai.context && !pane.ai.share_project)
    });
    assert!(cx.debug_bounds("ai-project").is_none());
    worker.join();
}

#[gpui::test]
fn composer_cycles_and_accepts_local_hints(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (pane, worker, cx) = open(dir.path(), cx);
    pane.update_in(cx, |pane, window, cx| {
        pane.composer_focus(cx).focus(window, cx);
        let mut shell = pane.terminal.shell_context();
        shell.exit_status = Some(127);
        let catalog = std::sync::Arc::make_mut(&mut shell.catalog);
        catalog.paths.clear();
        catalog.commands = vec!["snap".into(), "nmap".into()];
        pane.queue_ai_hint("nnap", shell.cwd.as_deref(), &shell, cx);
    });
    cx.run_until_parked();
    let ghost = |cx: &mut gpui::VisualTestContext| pane.read_with(cx, |pane, cx| pane.ghost(cx));
    assert_eq!(ghost(cx).as_deref(), Some("nmap"));
    cx.simulate_keystrokes("alt-down");
    assert_eq!(ghost(cx).as_deref(), Some("snap"));
    cx.simulate_keystrokes("alt-up right");
    pane.read_with(cx, |pane, cx| {
        assert_eq!(pane.composer.read(cx).value().as_ref(), "nmap");
        assert!(pane.running.is_none());
    });
    worker.join();
}

#[test]
fn next_command_avoids_recent_commands_and_previous_offers() {
    let mut ai = Ai::default();
    ai.recent.push_back(RecentCommand {
        context: "git status".into(),
        exit: 0,
        offered: None,
    });
    ai.offer("git diff --cached", "git status");
    assert_eq!(
        ai.suggestions.first().map(String::as_str),
        Some("git diff --cached")
    );
    ai.recent.push_back(RecentCommand {
        context: "git log".into(),
        exit: 0,
        offered: None,
    });
    ai.offer("git status", "git log");
    assert!(ai.suggestions.is_empty());
    ai.offer("git status --short", "git log");
    assert!(ai.suggestions.is_empty());
    ai.offer("git diff --staged", "git log");
    assert!(ai.suggestions.is_empty());
    ai.offer("git  diff --cached", "git log");
    assert!(ai.suggestions.is_empty());
    ai.offer("git diff", "git log");
    assert_eq!(ai.suggestions.first().map(String::as_str), Some("git diff"));
}
