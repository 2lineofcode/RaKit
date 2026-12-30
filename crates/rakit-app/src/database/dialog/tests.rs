use super::super::SWITCH_BLOCKED;
use super::{Catalog, DatabaseView, Dialog, valid_cell};
use crate::prefs::Prefs;
use gpui::{AppContext, Task, TestAppContext, VisualTestContext};
use rakit_core::{
    DataDir,
    database::{self, postgres, sqlite},
    settings::Settings,
};
use std::sync::{Arc, atomic::AtomicBool};

fn settle(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn server(id: i64) -> database::Profile {
    database::Profile {
        id,
        label: format!("server {id}"),
        kind: "postgres".into(),
        path: None,
        postgres: Some(
            postgres::Target::from_url(
                "postgresql://me@localhost:1/db",
                postgres::Engine::Postgres,
            )
            .unwrap()
            .0,
        ),
        has_credential: false,
    }
}

#[gpui::test]
fn password_login_keeps_one_connection_and_cancels(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("demo.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE items(id INTEGER)")
        .unwrap();
    let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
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
    settle(cx);
    let catalog = || Catalog::Ready(sqlite::catalog(&path).unwrap());
    let password = || Arc::new(zeroize::Zeroizing::new(b"secret".to_vec()));

    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.profiles = vec![server(1), server(2)];
            view.catalogs.insert(1, catalog());
            view.open_query(1, "SELECT 1".into(), window, cx);
            let tab = view.active.unwrap();
            view.query_mut(tab).unwrap().running = Some(Arc::new(AtomicBool::new(false)));

            view.open_postgres_password(2, window, cx);
            view.submit_dialog(window, cx);
            assert_eq!(view.dialog_error, Some(SWITCH_BLOCKED));
            assert!(!view.busy);
            assert!(!view.accept_login(2, password(), catalog(), cx));
            assert!(!view.postgres_passwords.contains_key(&2));

            view.query_mut(tab).unwrap().running = None;
            assert!(view.accept_login(2, password(), catalog(), cx));
            assert!(view.catalogs.keys().eq([&2]));

            let Some(Dialog::PostgresPassword { connect, .. }) = &mut view.dialog else {
                panic!("the password dialog closed");
            };
            *connect = Some(Task::ready(()));
            view.busy = true;
            view.close_dialog(window, cx);
            assert!(view.dialog.is_none() && !view.busy);

            // A rejected password is dropped and asked for again, once.
            view.tab(tab).unwrap().profile = 2;
            view.tab(tab).unwrap().error =
                Some("PostgreSQL authentication failed. Check the username and password.");
            view.reprompt_rejected_password(window, cx);
            assert!(view.postgres_passwords.is_empty());
            assert!(matches!(view.dialog, Some(Dialog::PostgresPassword { .. })));
            view.close_dialog(window, cx);
            view.reprompt_rejected_password(window, cx);
            assert!(view.dialog.is_none());
        })
    });
}

#[gpui::test]
fn row_detail_text_can_be_selected(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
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
    settle(cx);
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.show(
                Dialog::Details {
                    tab: 0,
                    number: 1,
                    fields: vec![("name".into(), Some("selectable value".into()))],
                },
                cx,
            );
        })
    });
    settle(cx);
    // Let the dialog finish sliding in.
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    settle(cx);
    let value = cx.debug_bounds("database-detail-value-0").unwrap();
    let y = value.top() + gpui::px(6.);
    let from = gpui::point(value.left() + gpui::px(1.), y);
    let to = gpui::point(value.right() - gpui::px(1.), y);
    cx.simulate_mouse_down(from, gpui::MouseButton::Left, Default::default());
    cx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Default::default());
    cx.simulate_mouse_up(to, gpui::MouseButton::Left, Default::default());
    settle(cx);
    cx.update(|window, cx| {
        assert!(!gpui_kit::base::TextSelection::selected_text(window, cx).is_empty());
    });
    cx.simulate_keystrokes(if cfg!(target_os = "linux") {
        "ctrl-c"
    } else {
        "cmd-c"
    });
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert!(copied.is_some_and(|text| text.starts_with("selectable")));
    assert!(view.read_with(cx, |view, _| view.dialog.is_some()));
}

#[test]
fn cell_text_limit() {
    assert!(valid_cell(&"a".repeat(16 * 1024)));
    assert!(!valid_cell(&"a".repeat(16 * 1024 + 1)));
    assert!(!valid_cell("a\0b"));
}

#[gpui::test]
fn escape_cancels_a_pending_sql_write_without_changing_data(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
    let path = root.path().join("write.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE items(id INTEGER PRIMARY KEY); INSERT INTO items VALUES (1);")
        .unwrap();
    let profile = database::save_sqlite(&data, None, &path, Some("Items")).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Settings::default()));
    });
    let view = cx.new(|cx| DatabaseView::new(&data, cx));
    let (_, cx) =
        cx.add_window_view(|window, cx| gpui_kit::base::Root::new(view.clone(), window, cx));
    cx.executor().allow_parking();
    settle(cx);
    view.update_in(cx, |view, window, cx| {
        view.open_query(profile, "DELETE FROM items;".into(), window, cx);
    });
    settle(cx);
    cx.simulate_keystrokes(if cfg!(target_os = "linux") {
        "ctrl-enter"
    } else {
        "cmd-enter"
    });
    settle(cx);
    view.read_with(cx, |view, _| {
        assert!(matches!(view.dialog, Some(Dialog::Write { .. })))
    });
    cx.simulate_keystrokes("escape");
    settle(cx);
    view.read_with(cx, |view, _| {
        assert!(view.dialog.is_none());
        assert!(!view.query_in_progress());
    });
    assert_eq!(
        db.query_row("SELECT count(*) FROM items", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );
}
