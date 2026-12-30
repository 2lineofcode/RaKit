use crate::{
    database::{Command, DatabaseView, dialog::Dialog},
    prefs::Prefs,
};
use gpui::{AppContext, Modifiers, TestAppContext, VisualTestContext, point, px};
use rakit_core::{DataDir, database, settings::Settings};

fn settle(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

#[gpui::test]
fn startup_restores_database_tab_order_and_active_table(cx: &mut TestAppContext) {
    use crate::workspace::state::{Database, DatabaseContent, DatabaseTab};
    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(root.path())).unwrap();
    let path = root.path().join("items.sqlite");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE items(id INTEGER PRIMARY KEY)")
        .unwrap();
    let profile = database::save_sqlite(&data, None, &path, Some("Items")).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Settings::default()));
    });
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut view = DatabaseView::new(&data, cx);
        view.restore_view(Some(Database {
            width: Some(280.),
            tabs: vec![
                DatabaseTab {
                    profile,
                    content: DatabaseContent::Query,
                    table: None,
                    diagram: None,
                },
                DatabaseTab {
                    profile,
                    content: DatabaseContent::Table {
                        name: "items".into(),
                        properties: true,
                        diagram: false,
                    },
                    table: None,
                    diagram: None,
                },
            ],
            active: Some(1),
            ..Default::default()
        }));
        view
    });
    cx.executor().allow_parking();
    settle(cx);
    view.read_with(cx, |view, cx| {
        let saved = view.saved_view(cx).unwrap();
        assert_eq!(saved.width, Some(280.));
        assert_eq!(saved.active, Some(1));
        assert_eq!(saved.tabs[0].content, DatabaseContent::Query);
        assert!(matches!(&saved.tabs[1].content,
                DatabaseContent::Table { name, properties: true, .. } if name == "items"));
    });
}

#[gpui::test]
fn pages_and_edits_the_projected_query_source(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("rows.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE items(id INTEGER PRIMARY KEY, name TEXT NOT NULL);
             WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<25)
             INSERT INTO items SELECT i, 'item ' || i FROM n;",
    )
    .unwrap();
    let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
    let profile = database::save_sqlite(&data, None, &path, Some("Query")).unwrap();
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
    cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.open_query(profile, "SELECT id, name AS title FROM items WHERE id > 3 ORDER BY id DESC LIMIT 12 OFFSET 2;".into(), window, cx);
            });
        });
    settle(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let id = view.active.unwrap();
            view.run_editor(id, true, window, cx);
        })
    });
    settle(cx);
    view.read_with(cx, |view, _| {
        let query = view.query(view.active.unwrap()).unwrap();
        assert!(query.ran.starts_with(super::super::plan::SQLITE_PREFIX));
        assert!(
            query.rows.as_ref().unwrap().rows[0][3]
                .as_deref()
                .unwrap()
                .starts_with("SEARCH")
        );
    });
    cx.simulate_keystrokes(if cfg!(target_os = "linux") {
        "ctrl-enter"
    } else {
        "cmd-enter"
    });
    settle(cx);
    let id = view.read_with(cx, |view, _| view.active.unwrap());
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.command(Command::PageSize(id, 10), window, cx)
        });
    });
    settle(cx);
    assert_eq!(
        view.read_with(cx, |view, cx| {
            let grid = view.grid_view(id, cx).unwrap();
            (grid.data.rows.len(), grid.data.rows[0][0].clone())
        }),
        (10, Some("23".to_owned()))
    );
    cx.update(|_, cx| {
        view.update(cx, |view, cx| view.browse(id, cx, |grid| grid.offset = 10));
    });
    settle(cx);
    assert_eq!(
        view.read_with(cx, |view, cx| {
            let grid = view.grid_view(id, cx).unwrap();
            (grid.data.rows.len(), grid.data.rows[0][0].clone())
        }),
        (2, Some("13".to_owned()))
    );
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.command(Command::EditCell(id, 0, 1), window, cx)
        });
    });
    settle(cx);
    let dialog = cx.debug_bounds("database-dialog").unwrap();
    cx.simulate_click(dialog.center(), Modifiers::default());
    assert!(view.read_with(cx, |view, _| matches!(
        view.dialog,
        Some(Dialog::Cell { .. })
    )));
    cx.simulate_click(point(px(4.), px(4.)), Modifiers::default());
    assert!(view.read_with(cx, |view, _| view.dialog.is_none()));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.command(Command::EditCell(id, 0, 1), window, cx);
            let Some(Dialog::Cell { input, name, .. }) = &view.dialog else {
                panic!("projected cell editor did not open");
            };
            assert_eq!(name, "name");
            input.update(cx, |input, cx| input.set_value("changed", window, cx));
        });
    });
    settle(cx);
    cx.simulate_keystrokes(if cfg!(target_os = "linux") {
        "ctrl-enter"
    } else {
        "cmd-enter"
    });
    settle(cx);
    let changed: String = db
        .query_row("SELECT name FROM items WHERE id=13", [], |row| row.get(0))
        .unwrap();
    assert_eq!(changed, "changed");
}

#[test]
fn pagination_only_recognizes_the_generated_table_select() {
    use super::{page_from_select, table_statement};
    let select = |size, offset| table_statement(None, "sales\"2026", size, offset);
    let prefix = select(0, 0);
    let page = select(25, 50);
    assert_eq!(
        page,
        r#"SELECT * FROM "main"."sales""2026" LIMIT 25 OFFSET 50;"#
    );
    assert_eq!(page_from_select(&prefix, &page), Some((25, 50)));
    assert_eq!(page_from_select(&prefix, &select(100, 0)), Some((100, 0)));
    assert_eq!(page_from_select(&prefix, &select(13, 0)), None);
    assert_eq!(
        page_from_select(&prefix, &format!("{page} SELECT 1;")),
        None
    );
    assert_eq!(
        page_from_select(&prefix, &page.replace("2026", "2025")),
        None
    );
}
