//! The resolver driven through the Git dialog, over real conflicted repositories.

use super::{GitPanel, RESULT, places};
use crate::git::SessionTarget;
use crate::prefs::Prefs;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use rakit_terminal::git::conflict_text::{Status, marked};

fn git(cwd: &str, args: &[&str]) -> bool {
    rakit_terminal::git::command(cwd)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(["-c", "core.autocrlf=false"])
        .args(args)
        .output()
        .unwrap()
        .status
        .success()
}

const OURS: &str = "one ours\n2\n3\n4\n5\n6\nseven ours\n";

fn conflicted() -> (tempfile::TempDir, String) {
    let temp = tempfile::tempdir().unwrap();
    let cwd = temp.path().to_str().unwrap().to_owned();
    let write = |text: &str| std::fs::write(temp.path().join("f.rs"), text).unwrap();
    assert!(git(&cwd, &["init", "-q"]));
    write("one\n2\n3\n4\n5\n6\nseven\n");
    assert!(git(&cwd, &["add", "-A"]));
    assert!(git(&cwd, &["commit", "-qm", "base"]));
    assert!(git(&cwd, &["checkout", "-qb", "topic"]));
    write("one theirs\n2\n3\n4\n5\n6\nseven theirs\n");
    assert!(git(&cwd, &["commit", "-qam", "theirs"]));
    assert!(git(&cwd, &["checkout", "-q", "-"]));
    write(OURS);
    assert!(git(&cwd, &["commit", "-qam", "ours"]));
    assert!(!git(&cwd, &["merge", "topic"]));
    (temp, cwd)
}

/// The dialog on the repository, with its one conflicted file opened.
fn open<'a>(
    cwd: &str,
    window: (f32, f32),
    cx: &'a mut TestAppContext,
) -> (Entity<GitPanel>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Default::default()));
    });
    let cwd = cwd.to_owned();
    let (panel, cx) = cx.add_window_view(|window, cx| {
        let mut panel = GitPanel::new(window, cx);
        panel.target = SessionTarget::Local(Some((cwd, 1)));
        panel.focus.focus(window, cx);
        panel
    });
    cx.simulate_resize(size(px(window.0), px(window.1)));
    panel.update(cx, |panel, cx| panel.refresh(cx));
    cx.run_until_parked();
    click("change-name-1", cx);
    (panel, cx)
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not on screen"));
    cx.simulate_click(bounds.center(), Modifiers::default());
    cx.run_until_parked();
}

fn result(panel: &Entity<GitPanel>, cx: &mut VisualTestContext) -> String {
    panel.update(cx, |panel, cx| {
        let resolver = panel.resolver().expect("resolver");
        let editor = resolver.editors[RESULT].as_ref().expect("editor");
        let text = editor.read(cx).value().to_string();
        assert_eq!(
            text, resolver.document.text,
            "the conflicts track the editor"
        );
        text
    })
}

fn statuses(panel: &Entity<GitPanel>, cx: &mut VisualTestContext) -> Vec<Status> {
    panel.update(cx, |panel, _| {
        let document = &panel.resolver().unwrap().document;
        (0..document.regions.len())
            .map(|index| document.status(index).unwrap())
            .collect()
    })
}

fn unmerged(cwd: &str) -> bool {
    let output = rakit_terminal::git::command(cwd)
        .args(["ls-files", "-u"])
        .output()
        .unwrap();
    !output.stdout.is_empty()
}

#[gpui::test]
fn resolves_saves_and_stages_from_the_dialog(cx: &mut TestAppContext) {
    use rakit_terminal::git::conflict_text::Choice;
    let (temp, cwd) = conflicted();
    let marked_file = std::fs::read(temp.path().join("f.rs")).unwrap();
    let (panel, cx) = open(&cwd, (1400., 1000.), cx);
    for pane in ["conflict-current", "conflict-incoming", "conflict-result"] {
        assert!(cx.debug_bounds(pane).is_some(), "{pane}");
    }
    let original = result(&panel, cx);
    assert!(original.starts_with("<<<<<<< Current\none ours\n||||||| Base\none\n"));
    assert_eq!(statuses(&panel, cx), [Status::Unresolved; 2]);

    click("accept-current", cx);
    assert_eq!(
        statuses(&panel, cx),
        [Status::Resolved(Choice::Ours), Status::Unresolved]
    );
    assert!(result(&panel, cx).starts_with("one ours\n2\n"));

    // Undo and redo are the editor's own, and the conflicts follow.
    click("conflict-undo", cx);
    assert_eq!(result(&panel, cx), original);
    assert_eq!(statuses(&panel, cx), [Status::Unresolved; 2]);
    click("conflict-redo", cx);
    assert_eq!(statuses(&panel, cx)[0], Status::Resolved(Choice::Ours));

    click("conflict-next", cx);
    click("accept-both", cx);
    assert_eq!(
        statuses(&panel, cx),
        [
            Status::Resolved(Choice::Ours),
            Status::Resolved(Choice::Both)
        ]
    );
    click("reset-conflict", cx);
    assert_eq!(statuses(&panel, cx)[1], Status::Unresolved);
    // Marking resolved is off while a conflict remains.
    click("mark-resolved", cx);
    assert!(!cx.has_pending_prompt());

    // From the keyboard, with the result focused. The app's own bindings win over
    // the dialog, so none of them may use these chords.
    for chords in rakit_core::keybindings::parse(None).values() {
        for chord in chords.iter().map(ToString::to_string) {
            for taken in ["ctrl-alt-", "cmd-alt-"] {
                assert!(
                    !["0", "1", "2", "3"]
                        .iter()
                        .any(|key| chord == format!("{taken}{key}"))
                );
            }
        }
    }
    cx.simulate_keystrokes("secondary-alt-2");
    cx.run_until_parked();
    assert_eq!(statuses(&panel, cx)[1], Status::Resolved(Choice::Theirs));
    cx.simulate_keystrokes("alt-up secondary-alt-0");
    cx.run_until_parked();
    assert_eq!(statuses(&panel, cx)[0], Status::Unresolved);
    cx.simulate_keystrokes("secondary-alt-1");
    cx.run_until_parked();
    let resolved = result(&panel, cx);
    assert_eq!(resolved, "one ours\n2\n3\n4\n5\n6\nseven theirs\n");
    assert_eq!(
        std::fs::read(temp.path().join("f.rs")).unwrap(),
        marked_file
    );

    cx.simulate_keystrokes("secondary-s");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(temp.path().join("f.rs")).unwrap(),
        resolved
    );
    assert_eq!(result(&panel, cx), resolved, "saving adds nothing");
    cx.simulate_keystrokes("secondary-enter");
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(result(&panel, cx), resolved);
    click("save-result", cx);
    assert!(unmerged(&cwd), "saving does not stage");
    panel.read_with(cx, |panel, _| assert!(!panel.has_unsaved_resolution()));
    assert_eq!(result(&panel, cx), resolved, "the file stays on show");

    click("mark-resolved", cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(unmerged(&cwd));
    click("mark-resolved", cx);
    cx.simulate_prompt_answer("Continue");
    cx.run_until_parked();
    assert!(!unmerged(&cwd));
    panel.read_with(cx, |panel, _| {
        assert!(panel.resolvers.is_empty());
        assert!(panel.notice.is_some(), "{:?}", panel.error);
    });
    // The merge is left for the user to commit.
    assert!(git(&cwd, &["rev-parse", "--verify", "-q", "MERGE_HEAD"]));
}

#[gpui::test]
fn outside_changes_block_writing_and_keep_the_draft(cx: &mut TestAppContext) {
    let (temp, cwd) = conflicted();
    let file = temp.path().join("f.rs");
    let (panel, cx) = open(&cwd, (1400., 1000.), cx);
    click("accept-incoming", cx);
    let draft = result(&panel, cx);
    std::fs::write(&file, "edited in another editor\n").unwrap();
    click("save-result", cx);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "edited in another editor\n"
    );
    assert_eq!(result(&panel, cx), draft);
    panel.read_with(cx, |panel, _| {
        assert!(panel.has_unsaved_resolution());
        assert!(panel.resolver().unwrap().stale);
    });
    // A finished terminal command refreshes; the draft survives that too.
    panel.update(cx, |panel, cx| panel.set_target(Some((cwd.clone(), 2)), cx));
    cx.run_until_parked();
    assert_eq!(result(&panel, cx), draft);

    // Reading again asks first, then shows the file on disk.
    click("reload-conflict", cx);
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(result(&panel, cx), draft);
    click("reload-conflict", cx);
    cx.simulate_prompt_answer("Continue");
    cx.run_until_parked();
    assert_eq!(result(&panel, cx), "edited in another editor\n");
    assert!(cx.debug_bounds("start-over").is_some());
    click("start-over", cx);
    assert_eq!(statuses(&panel, cx), [Status::Unresolved; 2]);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "edited in another editor\n",
        "starting over only changes the draft"
    );
}

#[gpui::test]
fn small_windows_take_turns_and_closing_asks_about_drafts(cx: &mut TestAppContext) {
    let (_temp, cwd) = conflicted();
    // The smallest window RaKit allows.
    let (panel, cx) = open(&cwd, (640., 420.), cx);
    for control in [
        "accept-current",
        "accept-reversed",
        "reset-conflict",
        "conflict-undo",
        "conflict-redo",
        "conflict-result",
        "save-result",
        "mark-resolved",
    ] {
        let bounds = cx.debug_bounds(control).unwrap();
        assert!(
            bounds.right() <= px(640.) && bounds.bottom() <= px(420.),
            "{control} {bounds:?}"
        );
    }
    let editor = cx.debug_bounds("conflict-result").unwrap();
    assert!(editor.size.height >= px(60.), "{editor:?}");
    assert!(cx.debug_bounds("conflict-current").is_none());
    click("conflict-tab-1", cx);
    assert!(cx.debug_bounds("conflict-current").is_some());
    assert!(cx.debug_bounds("conflict-result").is_none());
    click("conflict-tab-3", cx);
    click("accept-current", cx);

    // The diff viewer compares the two sides.
    click("conflict-mode-1", cx);
    assert!(cx.debug_bounds("diff-old").is_some() && cx.debug_bounds("diff-new").is_some());
    click("conflict-mode-0", cx);
    assert!(cx.debug_bounds("conflict-result").is_some());

    let closed = std::rc::Rc::new(std::cell::Cell::new(false));
    let seen = closed.clone();
    cx.update(|_, cx| {
        cx.subscribe(&panel, move |_, event, _| {
            if matches!(event, crate::git::Event::Close) {
                seen.set(true);
            }
        })
        .detach();
    });
    // Escape first leaves the editor, then asks.
    click("conflict-result", cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!panel.read_with(cx, |panel, _| panel.is_closing()));
    panel.update(cx, |panel, cx| panel.close(cx));
    cx.run_until_parked();
    cx.simulate_prompt_answer("Discard changes");
    cx.run_until_parked();
    cx.executor().advance_clock(crate::git::view::LEAVE);
    cx.run_until_parked();
    assert!(closed.get());
}

#[gpui::test]
fn keeps_crlf_unicode_and_tabs_through_the_editor(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let cwd = temp.path().to_str().unwrap().to_owned();
    let file = temp.path().join("catatan é.txt");
    let write = |text: &str| std::fs::write(&file, text).unwrap();
    assert!(git(&cwd, &["init", "-q"]));
    write("\u{feff}awal\r\n\tsama 日本\r\nakhir");
    assert!(git(&cwd, &["add", "-A"]));
    assert!(git(&cwd, &["commit", "-qm", "base"]));
    assert!(git(&cwd, &["checkout", "-qb", "topic"]));
    write("\u{feff}awal 🍵\r\n\tsama 日本\r\nakhir");
    assert!(git(&cwd, &["commit", "-qam", "theirs"]));
    assert!(git(&cwd, &["checkout", "-q", "-"]));
    write("\u{feff}awal ☕\r\n\tsama 日本\r\nakhir");
    assert!(git(&cwd, &["commit", "-qam", "ours"]));
    assert!(!git(&cwd, &["merge", "topic"]));

    let (panel, cx) = open(&cwd, (1400., 1000.), cx);
    assert!(result(&panel, cx).contains("<<<<<<< Current\r\n"));
    click("accept-incoming", cx);
    // A new line typed in the editor takes the file's ending.
    cx.simulate_keystrokes("end enter");
    cx.simulate_input("baru");
    cx.run_until_parked();
    result(&panel, cx);
    click("save-result", cx);
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.starts_with("\u{feff}awal 🍵\r\n"), "{saved:?}");
    assert!(
        saved.ends_with("\tsama 日本\r\n\tbaru\r\nakhir"),
        "{saved:?}"
    );
    assert_eq!(
        saved.matches('\n').count(),
        saved.matches("\r\n").count(),
        "{saved:?}"
    );
    assert_eq!(
        saved.matches('\r').count(),
        saved.matches("\r\n").count(),
        "{saved:?}"
    );
}

#[gpui::test]
fn a_binary_conflict_is_chosen_after_confirming(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let cwd = temp.path().to_str().unwrap().to_owned();
    let write = |bytes: &[u8]| std::fs::write(temp.path().join("b"), bytes).unwrap();
    assert!(git(&cwd, &["init", "-q"]));
    write(b"\0base");
    assert!(git(&cwd, &["add", "-A"]));
    assert!(git(&cwd, &["commit", "-qm", "base"]));
    assert!(git(&cwd, &["checkout", "-qb", "topic"]));
    write(b"\0theirs");
    assert!(git(&cwd, &["commit", "-qam", "theirs"]));
    assert!(git(&cwd, &["checkout", "-q", "-"]));
    write(b"\0ours");
    assert!(git(&cwd, &["commit", "-qam", "ours"]));
    assert!(!git(&cwd, &["merge", "topic"]));

    let (panel, cx) = open(&cwd, (1400., 1000.), cx);
    assert!(cx.debug_bounds("accept-current").is_none());
    assert!(cx.debug_bounds("pick-delete").is_none());
    click("pick-incoming", cx);
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(std::fs::read(temp.path().join("b")).unwrap(), b"\0ours");
    click("pick-incoming", cx);
    cx.simulate_prompt_answer("Continue");
    cx.run_until_parked();
    assert_eq!(std::fs::read(temp.path().join("b")).unwrap(), b"\0theirs");
    assert!(
        !unmerged(&cwd),
        "{:?}",
        panel.read_with(cx, |p, _| p.error.clone())
    );
}

#[test]
fn places_sections_in_each_version() {
    let result = "a\n<<<<<<< x\nsame\n=======\nnew\n>>>>>>> y\nsame\nb\n<<<<<<< x\n=======\nadded\n>>>>>>> y\n";
    let regions = marked(result).unwrap();
    let theirs = "a\nnew\nsame\nb\nadded\n";
    let found = places(theirs, result, &regions, 2);
    let shown: Vec<_> = found
        .iter()
        .map(|range| &theirs[range.clone().unwrap()])
        .collect();
    assert_eq!(shown, ["new\n", "added\n"]);
    let ours = "a\nsame\nsame\nb\n";
    let found = places(ours, result, &regions, 1);
    assert_eq!(found, [Some(2..7), Some(14..14)]);
}
