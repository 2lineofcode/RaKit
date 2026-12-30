use crate::{
    database::{Command, Content, DatabaseView},
    prefs::Prefs,
};
use gpui::{Focusable, TestAppContext, VisualTestContext};
use rakit_core::{DataDir, database, settings::Settings};

fn settle(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

#[gpui::test]
fn opens_uses_and_refreshes_sqlite_diagrams(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("catalog.db");
    let fixture = rusqlite::Connection::open(&path).unwrap();
    fixture
        .execute_batch(
            "CREATE TABLE parent(id INTEGER PRIMARY KEY);
         CREATE TABLE child(parent_id INTEGER REFERENCES parent);",
        )
        .unwrap();
    let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
    let profile = database::save_sqlite(&data, None, &path, Some("Relationships")).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Settings::default()));
    });
    let (view, cx) = cx.add_window_view(|_, cx| DatabaseView::new(&data, cx));
    cx.executor().allow_parking();
    settle(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.command(Command::Open(profile), window, cx)
        });
    });
    settle(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.command(Command::Diagram(profile, None), window, cx)
        });
    });
    settle(cx);
    let overview = view.read_with(cx, |view, _| match &view.tabs[0].content {
        Content::Diagram(diagram) => diagram.clone(),
        _ => panic!("expected a connection diagram"),
    });
    assert_eq!(
        overview.read_with(cx, |diagram, _| diagram.data.keys.len()),
        1
    );
    cx.update(|window, cx| {
        overview.update(cx, |diagram, cx| {
            diagram.search.focus_handle(cx).focus(window, cx)
        });
    });
    cx.simulate_input("child");
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert!(
        overview.read_with(cx, |diagram, _| diagram.selected.as_deref()
            == Some("child"))
    );

    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.command(
                Command::Diagram(profile, Some("parent".to_owned())),
                window,
                cx,
            );
        });
    });
    settle(cx);
    let table_diagram = view.read_with(cx, |view, _| match &view.tabs[1].content {
        Content::Table(table) if table.show_diagram => table.diagram.clone().unwrap(),
        _ => panic!("expected a table diagram"),
    });
    assert_eq!(
        table_diagram.read_with(cx, |diagram, _| diagram.data.tables.len()),
        2
    );
    fixture
        .execute_batch("CREATE TABLE other(parent_id INTEGER REFERENCES parent);")
        .unwrap();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.command(Command::Open(profile), window, cx)
        });
    });
    settle(cx);
    for diagram in [overview, table_diagram] {
        assert_eq!(
            diagram.read_with(cx, |diagram, _| diagram.data.keys.len()),
            2
        );
    }
}
