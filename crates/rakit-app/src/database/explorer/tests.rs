use crate::{
    database::{Command, Content, DatabaseView},
    prefs::Prefs,
};
use gpui::{AppContext, TestAppContext};
use rakit_core::{DataDir, database, settings::Settings};

#[gpui::test]
fn explorer_opens_a_filtered_table_and_collapse_all_clears_filters(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
    let path = root.path().join("catalog.db");
    rusqlite::Connection::open(&path).unwrap().execute_batch(
        "CREATE TABLE authors(id INTEGER PRIMARY KEY); CREATE TABLE books(id INTEGER PRIMARY KEY);"
    ).unwrap();
    let profile = database::save_sqlite(&data, None, &path, Some("Catalog")).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Settings::default()));
    });
    let view = cx.new(|cx| DatabaseView::new(&data, cx));
    let (_, cx) =
        cx.add_window_view(|window, cx| gpui_kit::base::Root::new(view.clone(), window, cx));
    cx.executor().allow_parking();
    cx.run_until_parked();
    view.update_in(cx, |view, window, cx| {
        view.open_profile(profile, window, cx)
    });
    cx.run_until_parked();
    view.update_in(cx, |view, window, cx| view.filter_objects(window, cx));
    cx.run_until_parked();
    cx.simulate_input("book");
    cx.run_until_parked();
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        let tab = view
            .tabs
            .iter()
            .find(|tab| Some(tab.id) == view.active)
            .unwrap();
        assert!(matches!(&tab.content, Content::Table(table) if table.name == "books"));
    });

    view.update_in(cx, |view, window, cx| {
        for kind in [super::Kind::Tables, super::Kind::Views] {
            view.toggle_group_filter((profile, None, kind), window, cx);
        }
        view.filter_objects(window, cx);
        assert!(view.explorer.search.is_some());
        assert_eq!(view.explorer.filters.len(), 2);
        view.command(Command::CollapseAll, window, cx);
        assert!(view.collapsed.contains(&profile));
        assert!(view.explorer.search.is_none());
        assert!(view.explorer.filters.is_empty());
    });
}
