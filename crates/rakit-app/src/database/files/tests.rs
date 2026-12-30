use super::{Change, Command, DatabaseView, Dialog, FileCommand, Source};
use crate::prefs::Prefs;
use gpui::{AppContext, EntityInputHandler, TestAppContext};
use rakit_core::{DataDir, database, settings::Settings};
use std::time::Duration;

#[gpui::test]
fn query_files_autosave_and_flush_before_closing(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("demo.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE reports(id INTEGER);")
        .unwrap();
    let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
    let owner = database::save_sqlite(&data, None, &path, Some("Demo")).unwrap();
    let source = Source::local(owner);
    let query_root = data.root().join("queries").join(owner.to_string());
    std::fs::create_dir_all(&query_root).unwrap();
    let report = query_root.join("report.sql");
    std::fs::write(&report, "SELECT 1").unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Settings::default()));
    });
    let mut view = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let database = cx.new(|cx| DatabaseView::new(&data, cx));
        view = Some(database.clone());
        gpui_kit::base::Root::new(database, window, cx)
    });
    let view = view.unwrap();
    cx.executor().allow_parking();
    cx.run_until_parked();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.command(
                Command::Files(FileCommand::Toggle(source.clone(), None)),
                window,
                cx,
            );
        })
    });
    cx.run_until_parked();
    let file = view.read_with(cx, |view, _| view.documents.snapshots[&source].notes[0].id);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.command(
                Command::Files(FileCommand::Open(source.clone(), file)),
                window,
                cx,
            );
        })
    });
    cx.run_until_parked();
    let editor = view.read_with(cx, |view, _| {
        view.query(view.active.unwrap()).unwrap().editor.clone()
    });
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_text_in_range(Some(0..8), "SELECT 2", window, cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&report).unwrap(), "SELECT 1");
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&report).unwrap(), "SELECT 2");
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_text_in_range(Some(0..8), "SELECT 3", window, cx)
        });
        view.update(cx, |view, cx| {
            view.close_active(cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&report).unwrap(), "SELECT 3");
    assert!(view.read_with(cx, |view, _| view.active.is_none()));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.command(
                Command::Files(FileCommand::Open(source.clone(), file)),
                window,
                cx,
            );
        })
    });
    assert_eq!(
        view.read_with(cx, |view, cx| view
            .query(view.active.unwrap())
            .unwrap()
            .editor
            .read(cx)
            .value()
            .to_string()),
        "SELECT 3",
    );
    let editor = view.read_with(cx, |view, _| {
        view.query(view.active.unwrap()).unwrap().editor.clone()
    });
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_text_in_range(Some(0..8), "SELECT 4", window, cx);
        })
    });
    cx.simulate_keystrokes("cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&report).unwrap(), "SELECT 4");

    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_text_in_range(Some(0..8), "SELECT 5", window, cx);
        })
    });
    let wait = cx.update(|_, cx| view.update(cx, |view, cx| view.prepare_query_quit(cx).unwrap()));
    cx.run_until_parked();
    assert_eq!(wait.try_recv(), Ok(()));
    assert_eq!(std::fs::read_to_string(&report).unwrap(), "SELECT 5");
    std::fs::write(&report, "SELECT 6").unwrap();
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_text_in_range(Some(0..8), "SELECT 7", window, cx);
        });
        view.update(cx, |view, cx| {
            view.close_active(cx);
        });
    });
    cx.run_until_parked();
    assert!(view.read_with(cx, |view, _| matches!(
        &view.dialog,
        Some(Dialog::QueryFile(form)) if matches!(form.change, Change::Discard(_))
    )));
    cx.update(|window, cx| view.update(cx, |view, cx| view.submit_file_form(window, cx)));
    assert!(view.read_with(cx, |view, _| view.active.is_none()));
    assert_eq!(std::fs::read_to_string(&report).unwrap(), "SELECT 6");
}
