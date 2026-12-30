use super::DatabaseView;
use crate::prefs::Prefs;
use gpui::TestAppContext;
use rakit_core::{DataDir, database};

#[gpui::test]
fn creates_a_sqlite_table_from_the_schema_dialog(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
    let path = root.path().join("catalog.db");
    let fixture = rusqlite::Connection::open(&path).unwrap();
    let profile = database::save_sqlite(&data, None, &path, Some("Catalog")).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Default::default()));
    });
    let (view, cx) = cx.add_window_view(|_, cx| DatabaseView::new(&data, cx));
    cx.executor().allow_parking();
    cx.run_until_parked();
    view.update_in(cx, |view, window, cx| {
        view.open_profile(profile, window, cx)
    });
    cx.run_until_parked();
    view.update_in(cx, |view, window, cx| {
        view.create_relation(profile, None, false, window, cx)
    });
    cx.run_until_parked();
    cx.simulate_input("orders");
    cx.run_until_parked();
    view.update_in(cx, |view, window, cx| view.submit_schema(window, cx));
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(view.dialog.is_none(), "{:?}", view.dialog_error)
    });
    let key: String = fixture
        .query_row(
            "SELECT name FROM pragma_table_info('orders') WHERE pk = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(key, "id");
}
