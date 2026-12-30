//! Headless render of the Notes page: the parts unit tests cannot reach.

use super::{NotesView, document::Action};
use crate::prefs::Prefs;
use gpui::{TestAppContext, VisualTestContext};
use rakit_core::{DataDir, settings::Settings};

const NOTE: &str = "# Heading\n\nSome **bold**, *italic*, ~~old~~, `code` and [a link](https://example.com).\n\n- item\n- [ ] task\n> quote\n\n```rust\nfn main() {}\n```\n\n| a | b |\n| --- | ---: |\n| 1 | 2 |\n\n$$\nx^2\n$$\n\n---\nemoji 👍 é";

fn settle(cx: &mut VisualTestContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

#[gpui::test]
fn notes_render_edit_and_reach_the_disk(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("notes/Work")).unwrap();
    std::fs::write(root.path().join("notes/Work/Sample.md"), NOTE).unwrap();
    let data = DataDir::new(root.path(), Some(root.path())).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::notes::bind(cx);
        let keys = rakit_core::keybindings::parse(None);
        cx.bind_keys(crate::workspace::bindings(&keys, cx));
        cx.set_global(Prefs::new(Settings::default()));
    });
    let (view, cx) = cx.add_window_view(|window, cx| NotesView::new(&data, window, cx));
    cx.executor().allow_parking();
    settle(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.set_visible(true, window, cx);
            view.focus(window, cx);
        })
    });
    settle(cx);
    let editor = view.read_with(cx, |view, _| view.editor.clone());
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.text().to_owned()),
        NOTE
    );

    for expected in [false, true] {
        cx.simulate_keystrokes("cmd-b");
        settle(cx);
        assert_eq!(view.read_with(cx, |view, _| view.sidebar), expected);
    }

    // Move through every line, so each block opens and closes once.
    for _ in 0..30 {
        cx.simulate_keystrokes("down");
        settle(cx);
    }
    let reached = editor.read_with(cx, |editor, _| editor.selection().start);
    assert!(reached > NOTE.find("$$").unwrap(), "stopped at {reached}");
    for _ in 0..30 {
        cx.simulate_keystrokes("up");
    }
    cx.simulate_keystrokes("cmd-up");
    cx.simulate_input("X ");
    settle(cx);
    cx.simulate_keystrokes("cmd-down enter");
    cx.simulate_input("end");
    settle(cx);
    let saved = std::fs::read_to_string(root.path().join("notes/Work/Sample.md")).unwrap();
    assert!(saved.starts_with("X # Heading"), "{saved}");
    assert!(saved.ends_with("é\nend"), "{saved}");

    cx.simulate_keystrokes("cmd-z cmd-z cmd-z");
    settle(cx);
    // A cell edit and Tab past the last cell rewrite the same Markdown table.
    let start = editor.read_with(cx, |editor, _| editor.text().find("| a |").unwrap());
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            super::table::open(editor, start, 1, 1, window, cx)
        })
    });
    settle(cx);
    cx.simulate_input("9");
    settle(cx);
    cx.simulate_keystrokes("tab");
    settle(cx);
    cx.simulate_input("new");
    settle(cx);
    let text = editor.read_with(cx, |editor, _| editor.text().to_owned());
    assert!(
        text.contains("| 1 | 29 |\n| new |  |") || text.contains("| 1 | 92 |\n| new |  |"),
        "{text}"
    );
    cx.update(|window, cx| view.update(cx, |view, cx| window.focus(&view.explorer.focus, cx)));
    settle(cx);
    assert!(!editor.read_with(cx, |editor, _| editor.table.editing()));
    cx.update(|_, cx| editor.update(cx, |editor, cx| editor.command(Action::Table, cx)));
    settle(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.live = false;
            view.editor
                .update(cx, |editor, cx| editor.set_live(false, cx));
            view.toggle_reading(window, cx);
        })
    });
    settle(cx);
    cx.update(|window, cx| view.update(cx, |view, cx| view.create(None, window, cx)));
    settle(cx);
    assert!(root.path().join("notes/Untitled note.md").exists());

    // Refocusing a filtered tree must never let Cmd+Delete trash the hidden note.
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.search
                .update(cx, |search, cx| search.set_value("Sample", window, cx));
            window.focus(&view.explorer.focus, cx);
        })
    });
    settle(cx);
    cx.simulate_keystrokes("cmd-backspace");
    settle(cx);
    assert!(root.path().join("notes/Untitled note.md").exists());
    assert!(!root.path().join("notes/Work/Sample.md").exists());
}

#[gpui::test]
fn stalled_quit_expires_without_discarding_work(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(root.path())).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Settings::default()));
    });
    let (view, cx) = cx.add_window_view(|window, cx| NotesView::new(&data, window, cx));
    cx.executor().allow_parking();
    settle(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            // Pretend the filesystem worker is still waiting for I/O.
            view.running = true;
            assert!(!view.ready_to_quit(window, cx));
        });
    });
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(60));
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(view.quit_wait.is_none());
        assert!(view.running);
    });
}

#[gpui::test]
fn ime_commit_is_one_undo_step_and_rejected_text_keeps_the_mark(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;

    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(root.path())).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::notes::bind(cx);
        cx.set_global(Prefs::new(Settings::default()));
    });
    std::fs::create_dir_all(root.path().join("notes")).unwrap();
    std::fs::write(root.path().join("notes/IME.md"), "👍").unwrap();
    let (view, cx) = cx.add_window_view(|window, cx| NotesView::new(&data, window, cx));
    cx.executor().allow_parking();
    settle(cx);
    let editor = view.read_with(cx, |view, _| view.editor.clone());
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_and_mark_text_in_range(Some(2..2), "ni", None, window, cx);
            editor.replace_and_mark_text_in_range(None, "に", None, window, cx);
            assert_eq!(editor.marked_text_range(window, cx), Some(2..3));

            let oversized = "x".repeat(65_536);
            editor.replace_and_mark_text_in_range(None, &oversized, None, window, cx);
            assert_eq!(editor.marked_text_range(window, cx), Some(2..3));

            editor.replace_text_in_range(None, "日", window, cx);
            assert_eq!(editor.text(), "👍日");
            assert_eq!(editor.marked_text_range(window, cx), None);
            editor.undo_cell(false, cx);
            assert_eq!(editor.text(), "👍");
        })
    });
}

#[gpui::test]
fn wiki_tab_completion_backlink_and_runbook_review(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("notes");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("A.md"), "").unwrap();
    std::fs::write(dir.join("Target.md"), "Target text").unwrap();
    let data = DataDir::new(root.path(), Some(root.path())).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::notes::bind(cx);
        cx.set_global(Prefs::new(Settings::default()));
    });
    let (view, cx) = cx.add_window_view(|window, cx| NotesView::new(&data, window, cx));
    cx.executor().allow_parking();
    settle(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.set_visible(true, window, cx);
            view.follow("A", window, cx);
        })
    });
    settle(cx);
    cx.simulate_input("[[Tar");
    settle(cx);
    cx.simulate_keystrokes("tab");
    settle(cx);
    assert_eq!(
        std::fs::read_to_string(dir.join("A.md")).unwrap(),
        "[[Target]]"
    );
    cx.update(|window, cx| view.update(cx, |view, cx| view.follow("Target", window, cx)));
    settle(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            assert_eq!(view.backlinks.len(), 1);
            view.review_runbook(&["pwd".into(), "ls".into()], window, cx);
        })
    });
    settle(cx);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let Some(super::Dialog::Runbook(body)) = &view.dialog else {
                panic!()
            };
            view.create_body(None, body.clone(), window, cx);
        })
    });
    settle(cx);
    assert_eq!(
        view.read_with(cx, |view, cx| view.editor.read(cx).document.shells.len()),
        2
    );
}

#[gpui::test]
fn switching_notes_flushes_the_draft_to_its_own_file(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("notes");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("First.md"), "one").unwrap();
    std::fs::write(folder.join("Second.md"), "two").unwrap();
    let data = DataDir::new(root.path(), Some(root.path())).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Settings::default()));
    });
    let (view, cx) = cx.add_window_view(|window, cx| NotesView::new(&data, window, cx));
    cx.executor().allow_parking();
    settle(cx);
    view.update_in(cx, |view, window, cx| {
        view.set_visible(true, window, cx);
        view.open_note(Vec::new(), "First".into(), window, cx);
        view.focus(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-up");
    cx.simulate_input("updated ");
    view.update_in(cx, |view, window, cx| {
        view.open_note(Vec::new(), "Second".into(), window, cx);
        assert_eq!(view.editor.read(cx).text(), "two");
    });
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(folder.join("First.md")).unwrap(),
        "updated one"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("Second.md")).unwrap(),
        "two"
    );
}
