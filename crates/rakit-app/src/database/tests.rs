use super::super::{
    AddConnection, CONTEXT, Catalog, Command, Content, DatabaseView, dialog::Dialog,
};
use super::Step;
use crate::prefs::Prefs;
use gpui::{
    AppContext, KeyBinding, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px,
};
use rakit_core::{DataDir, database, settings::Settings};

fn settle(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

#[gpui::test]
fn sqlite_workspace_opens_catalog_pages_rows_and_runs_sql(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("demo.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE items(id INTEGER PRIMARY KEY, name TEXT NOT NULL,
             note TEXT, tag TEXT, a TEXT, b TEXT, c TEXT, d TEXT);
             WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<25)
             INSERT INTO items(id, name) SELECT i, 'item ' || i FROM n;
             UPDATE items SET note = replace(hex(zeroblob(300)), '0', 'é') WHERE id = 1;
             CREATE TABLE tags(label TEXT);
             INSERT INTO tags VALUES ('a'), ('a'), ('z');",
        )
        .unwrap();
    let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Settings::default()));
        cx.bind_keys([KeyBinding::new("cmd-n", AddConnection, Some(CONTEXT))]);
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

    cx.update(|window, cx| view.update(cx, |view, cx| view.focus_handle().focus(window, cx)));
    cx.simulate_keystrokes("cmd-n");
    settle(cx);
    view.read_with(cx, |view, cx| {
        let Some(Dialog::Wizard(wizard)) = &view.dialog else {
            panic!("expected wizard")
        };
        let name = wizard.name.read(cx);
        assert!(!name.presentation().placeholder().is_empty());
        assert!(name.value().is_empty());
    });
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.wizard_next(window, cx);
            view.wizard_go(Step::Driver, window, cx);
        })
    });
    settle(cx);
    cx.simulate_keystrokes("enter");
    settle(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            assert_eq!(view.wizard().unwrap().step, Step::Setup);
            view.wizard_choose(window, cx);
        })
    });
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| Some(vec![path.clone()]));
    settle(cx);
    cx.update(|_, cx| view.update(cx, |view, cx| view.wizard_test(cx)));
    settle(cx);
    assert!(view.read_with(
        cx,
        |view, _| matches!(&view.dialog, Some(Dialog::Wizard(wizard)) if wizard.tested)
    ));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.wizard_next(window, cx);
            assert_eq!(view.wizard().unwrap().step, Step::Review);
            view.wizard_go(Step::Setup, window, cx);
            assert!(view.wizard().unwrap().tested);
            view.wizard_next(window, cx);
            view.wizard_next(window, cx);
        })
    });
    settle(cx);
    let profile = database::profiles(&data).unwrap()[0].id;

    cx.update(|window, cx| view.update(cx, |view, cx| view.open_profile(profile, window, cx)));
    settle(cx);
    assert!(view.read_with(cx, |view, _| matches!(
        view.catalogs.get(&profile), Some(Catalog::Ready(catalog))
            if catalog.relations[0].name == "items"
    )));

    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.command(Command::Data(profile, "items".into()), window, cx);
        })
    });
    settle(cx);
    let tab = view.read_with(cx, |view, _| view.active.unwrap());
    assert_eq!(
        view.read_with(cx, |view, _| match &view.tabs[0].content {
            Content::Table(table) => table.page.as_ref().unwrap().total,
            _ => unreachable!(),
        }),
        Some(25)
    );

    let page_size = cx.debug_bounds("database-page-size-group").unwrap();
    cx.simulate_click(page_size.center(), Default::default());
    settle(cx);
    cx.simulate_keystrokes("up up up enter");
    settle(cx);
    assert_eq!(
        view.read_with(cx, |view, cx| view.grid_view(tab, cx).unwrap().grid.size),
        10
    );
    assert_eq!(
        view.read_with(cx, |view, _| match &view.tabs[0].content {
            Content::Table(table) => table.page.as_ref().unwrap().rows.rows.len(),
            _ => unreachable!(),
        }),
        10
    );

    let header = cx.debug_bounds("database-grid-pinned-header").unwrap();
    // Select All affects only visible rows, including when the selection is mixed.
    let select_all = point(header.left() + px(15.), header.center().y);
    let search = view.read_with(cx, |view, cx| {
        view.grid_view(tab, cx).unwrap().grid.search.clone()
    });
    let selected = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, cx| {
            view.grid_view(tab, cx).unwrap().grid.selected.clone()
        })
    };
    cx.update(|window, cx| {
        search.update(cx, |field, cx| field.set_value("item 1", window, cx));
        view.update(cx, |view, cx| {
            view.select_row(tab, Some(0), cx);
            view.select_row(tab, Some(1), cx);
        });
    });
    settle(cx);
    assert_eq!(
        view.read_with(cx, |view, cx| view.grid_view(tab, cx).unwrap().rows.len()),
        2
    );
    cx.simulate_click(select_all, Default::default());
    settle(cx);
    assert_eq!(selected(cx), [0, 1, 9].into());
    cx.simulate_click(select_all, Default::default());
    settle(cx);
    assert_eq!(selected(cx), [1].into());
    cx.update(|window, cx| {
        search.update(cx, |field, cx| field.set_value("", window, cx));
        view.update(cx, |view, cx| view.select_row(tab, Some(1), cx));
    });
    settle(cx);
    assert!(selected(cx).is_empty());

    let page_size = cx.debug_bounds("database-page-size-group").unwrap();
    let navigation = cx.debug_bounds("database-page-navigation").unwrap();
    assert!((page_size.center().y - navigation.center().y).abs() <= px(1.));
    let first = cx.debug_bounds("database-grid-column-0").unwrap();
    cx.simulate_event(ScrollEvent {
        position: first.center(),
        delta: ScrollDelta::Pixels(point(px(-80.), px(0.))),
        ..Default::default()
    });
    settle(cx);
    assert!(cx.debug_bounds("database-grid-column-0").unwrap().left() < first.left());
    assert_eq!(
        cx.debug_bounds("database-grid-pinned-header")
            .unwrap()
            .left(),
        header.left()
    );

    // A vertical wheel over the rows leaves the columns where they are.
    let scrolled = cx.debug_bounds("database-grid-column-0").unwrap();
    for delta in [-80., 80.] {
        cx.simulate_event(ScrollEvent {
            position: point(first.center().x, first.bottom() + px(20.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
            ..Default::default()
        });
        settle(cx);
        assert_eq!(
            cx.debug_bounds("database-grid-column-0").unwrap().left(),
            scrolled.left()
        );
    }

    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let grid = view.grid_mut(tab).unwrap();
            grid.active = Some((0, 0));
            grid.focus.focus(window, cx);
        })
    });
    cx.simulate_keystrokes("end");
    settle(cx);
    view.read_with(cx, |view, cx| {
        let grid = view.grid_view(tab, cx).unwrap().grid;
        assert_eq!(grid.active, Some((0, 7)));
        assert_eq!(grid.across.offset().x, -grid.across.max_offset().x);
    });
    assert_eq!(
        cx.debug_bounds("database-grid-pinned-header")
            .unwrap()
            .left(),
        header.left()
    );

    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.command(Command::EditCell(tab, 0, 1), window, cx);
            let Some(Dialog::Cell { input, .. }) = &view.dialog else {
                panic!("the grid did not open the cell editor");
            };
            input.update(cx, |input, cx| input.set_value("edited", window, cx));
        })
    });
    settle(cx);
    cx.simulate_keystrokes(if cfg!(target_os = "linux") {
        "ctrl-enter"
    } else {
        "cmd-enter"
    });
    settle(cx);
    let edited: String = rusqlite::Connection::open(&path)
        .unwrap()
        .query_row("SELECT name FROM items WHERE id = 1", [], |row| row.get(0))
        .unwrap();
    assert_eq!(edited, "edited");

    let csv = root.path().join("items.csv");
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.command(Command::CopyCell(tab, 0, 2), window, cx);
            assert_eq!(
                cx.read_from_clipboard().and_then(|item| item.text()),
                Some("é".repeat(600))
            );
            view.export_results(tab, database::export::Format::Csv, window, cx);
        })
    });
    cx.simulate_new_path_selection(|_| Some(csv.clone()));
    settle(cx);
    let exported = std::fs::read_to_string(csv).unwrap();
    assert_eq!(
        exported.lines().nth(1).unwrap(),
        format!("\"1\",\"edited\",\"{}\",,,,,", "é".repeat(600))
    );

    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.open_query(
                profile,
                "SELECT name, hex(zeroblob(10000)) FROM items WHERE id = 25;".into(),
                window,
                cx,
            );
        })
    });
    settle(cx);
    cx.simulate_keystrokes(if cfg!(target_os = "linux") {
        "ctrl-enter"
    } else {
        "cmd-enter"
    });
    settle(cx);
    assert_eq!(
        view.read_with(cx, |view, cx| {
            let result = view.grid_view(view.active.unwrap(), cx).unwrap();
            result.data.rows[0][0].clone()
        }),
        Some("item 25".to_owned())
    );

    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let id = view.active.unwrap();
            view.command(Command::CopyCell(id, 0, 0), window, cx);
            view.command(Command::CopyCell(id, 0, 1), window, cx);
            view.command(Command::CopyRow(id, 0), window, cx);
            assert_eq!(
                cx.read_from_clipboard()
                    .and_then(|item| item.text())
                    .as_deref(),
                Some("item 25")
            );
            view.export_results(id, database::export::Format::Csv, window, cx);
            assert!(view.result_export.is_none());
        })
    });
    for sql in [
        "SELECT DISTINCT label FROM tags ORDER BY label",
        "SELECT label FROM tags ORDER BY label LIMIT 2",
    ] {
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.open_query(profile, sql.into(), window, cx)
            })
        });
        settle(cx);
        cx.simulate_keystrokes(if cfg!(target_os = "linux") {
            "ctrl-enter"
        } else {
            "cmd-enter"
        });
        settle(cx);
        let id = view.read_with(cx, |view, _| view.active.unwrap());
        if sql.contains("DISTINCT") {
            view.read_with(cx, |view, cx| {
                let result = view.grid_view(id, cx).unwrap();
                assert!(!view.editable(&result));
                assert_eq!(
                    result.data.rows,
                    [vec![Some("a".into())], vec![Some("z".into())]]
                );
            });
        } else {
            cx.update(|_, cx| {
                view.update(cx, |view, cx| {
                    view.browse(id, cx, |grid| {
                        grid.sort = Some(database::sqlite::Sort {
                            column: "label".into(),
                            descending: true,
                        });
                    })
                })
            });
            settle(cx);
            view.read_with(cx, |view, cx| {
                let result = view.grid_view(id, cx).unwrap();
                assert_eq!(
                    result.data.rows,
                    [vec![Some("a".into())], vec![Some("a".into())]]
                );
            });
        }
    }

    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.open_query(profile, String::new(), window, cx)
        })
    });
    settle(cx);
    let editor = view.read_with(cx, |view, _| {
        view.query(view.active.unwrap()).unwrap().editor.clone()
    });
    cx.simulate_keystrokes("ctrl-space");
    settle(cx);
    assert!(editor.read_with(cx, |editor, _| {
        editor
            .completion_menu_state()
            .items
            .iter()
            .any(|item| item.label == "SELECT")
    }));
    cx.simulate_keystrokes("escape");
    settle(cx);
    cx.simulate_input("selg");
    settle(cx);
    assert!(editor.read_with(cx, |editor, _| {
        editor
            .completion_menu_state()
            .items
            .iter()
            .any(|item| item.label == "selg")
    }));
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.selections().len()),
        2,
        "{}",
        editor.read_with(cx, |editor, _| editor.value())
    );
    cx.simulate_input("id");
    settle(cx);
    cx.simulate_keystrokes("tab");
    settle(cx);
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.selected_value().to_string()),
        "table"
    );
    cx.simulate_input("items");
    settle(cx);
    cx.simulate_keystrokes("shift-tab");
    settle(cx);
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.selections().len()),
        2
    );
    cx.simulate_keystrokes("tab tab");
    settle(cx);
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.value().to_string()),
        "SELECT id, COUNT(*)\nFROM items\nGROUP BY id;"
    );

    let query = view.read_with(cx, |view, _| view.active.unwrap());
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_value(
                "select id from items where id in(1,2) limit 5 offset 3;",
                window,
                cx,
            );
        });
        view.update(cx, |view, cx| view.format_sql(query, window, cx));
    });
    settle(cx);
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.value().to_string()),
        "SELECT\n  id\nFROM\n  items\nWHERE\n  id IN (1, 2)\nLIMIT\n  5\nOFFSET\n  3;"
    );
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_value("select 'oops", window, cx)
        });
        view.update(cx, |view, cx| view.format_sql(query, window, cx));
    });
    settle(cx);
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.value().to_string()),
        "select 'oops"
    );
    assert!(view.read_with(cx, |view, _| {
        view.tabs
            .iter()
            .any(|tab| tab.id == query && tab.error.is_some())
    }));
}

#[gpui::test]
#[ignore = "needs a local PostgreSQL server with RAKIT_TEST_PG and RAKIT_TEST_PG_PASSWORD"]
async fn postgres_workspace_copies_and_exports_long_text(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
    let ca_pem =
        std::env::var_os("RAKIT_TEST_PG_CA").map(|path| std::fs::read_to_string(path).unwrap());
    let target = database::postgres::Target {
        engine: Default::default(),
        host: "127.0.0.1".into(),
        port: std::env::var("RAKIT_TEST_PG").unwrap().parse().unwrap(),
        database: "postgres".into(),
        username: "postgres".into(),
        tls: ca_pem.is_some(),
        ca_pem,
    };
    let profile = database::save_postgres(&data, None, "Local test", &target).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Settings::default()));
    });
    let view = cx.new(|cx| DatabaseView::new(&data, cx));
    let (_, cx) =
        cx.add_window_view(|window, cx| gpui_kit::base::Root::new(view.clone(), window, cx));
    cx.executor().allow_parking();
    settle(cx);
    cx.update(|window, cx| view.update(cx, |view, cx| view.open_profile(profile, window, cx)));
    settle(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let Some(Dialog::PostgresPassword {
                input, remember, ..
            }) = &mut view.dialog
            else {
                panic!("expected login")
            };
            *remember = false;
            input.update(cx, |input, cx| {
                input.set_value(std::env::var("RAKIT_TEST_PG_PASSWORD").unwrap(), window, cx)
            });
        })
    });
    cx.simulate_keystrokes("enter");
    cx.condition(&view, |view, _| !view.busy).await;
    assert_eq!(
        view.read_with(cx, |view, _| view.connected_profile()),
        Some(profile)
    );
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.open_query(profile, "SELECT repeat('é',600) AS body".into(), window, cx)
        })
    });
    settle(cx);
    cx.simulate_keystrokes(if cfg!(target_os = "linux") {
        "ctrl-enter"
    } else {
        "cmd-enter"
    });
    cx.condition(&view, |view, _| !view.query_in_progress())
        .await;
    let csv = root.path().join("body.csv");
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let id = view.active.unwrap();
            view.command(Command::CopyCell(id, 0, 0), window, cx);
            assert_eq!(
                cx.read_from_clipboard().and_then(|item| item.text()),
                Some("é".repeat(600))
            );
            view.export_results(id, database::export::Format::Csv, window, cx);
        })
    });
    cx.simulate_new_path_selection(|_| Some(csv.clone()));
    settle(cx);
    assert_eq!(
        std::fs::read_to_string(csv).unwrap(),
        format!("\"body\"\r\n\"{}\"", "é".repeat(600))
    );
}
