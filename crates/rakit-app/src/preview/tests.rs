use super::{
    Editor, EditorState, FilePreview, FoldRange, enclosing_fold, language, selected_lines,
};
use gpui::{
    AppContext, Context, Entity, HeadlessAppContext, IntoElement, Render, Window, px, size,
};
use std::collections::HashMap;
use std::sync::Arc;

#[test]
fn matching_file_names_show_only_the_needed_folders() {
    let paths = [
        "/repo/api/src/main.rs",
        "/repo/web/src/main.rs",
        "/tests/main.rs",
        "/main.rs",
    ];
    for (path, label) in paths.into_iter().zip(["api/src", "web/src", "tests", "/"]) {
        assert_eq!(super::distinguishing_folder(path, paths.into_iter()), label);
    }
}

fn preview_context() -> HeadlessAppContext {
    let mut cx = HeadlessAppContext::with_platform(
        #[cfg(target_os = "macos")]
        Arc::new(gpui_platform_apple::AppleTextSystem::new()),
        #[cfg(target_os = "linux")]
        gpui_platform::current_platform(true).text_system(),
        Arc::new(crate::icons::Assets),
        gpui_platform::current_headless_renderer,
    );
    cx.update(gpui_kit::init);
    cx.update(|cx| cx.set_global(super::Prefs::new(Default::default())));
    cx
}

#[test]
fn preview_tabs_reuse_paths_and_close_individually() {
    let mut cx = preview_context();
    let handle = cx
        .open_window(size(px(360.), px(180.)), |window, cx| {
            let view = cx.new(FilePreview::new);
            view.update(cx, |view, cx| {
                for path in ["/a.png", "/b.png", "/a.png"] {
                    view.open("/".into(), path.into(), window, cx);
                }
                assert_eq!(view.tabs.len(), 2);
                view.close(window, cx);
                assert_eq!(view.path().as_deref(), Some("/b.png"));
                view.close(window, cx);
                assert!(view.path().is_none());

                let source = super::Source::Local("/".into());
                let read = || rakit_terminal::explorer::Preview {
                    text: "original".into(),
                    truncated: false,
                };
                view.begin_tab(source.clone(), "/a.txt".into(), cx);
                view.show(source.clone(), "/a.txt".into(), read(), window, cx);
                view.show_editor("/a.txt", "edited".into(), window, cx);
                let editor = view.editor.clone();
                view.open("/".into(), "/b.png".into(), window, cx);
                assert!(view.has_drafts(cx));
                view.select_tab(0, window, cx);
                assert_eq!(view.path().as_deref(), Some("/a.txt"));
                view.select_tab(1, window, cx);
                assert_eq!(view.path().as_deref(), Some("/b.png"));
                view.begin_tab(source.clone(), "/a.txt".into(), cx);
                view.show(
                    source.clone(),
                    "/a.txt".into(),
                    rakit_terminal::explorer::Preview {
                        text: "external".into(),
                        truncated: true,
                    },
                    window,
                    cx,
                );
                assert!(view.dirty(cx));
                view.select_tab(1, window, cx);
                assert!(view.has_drafts(cx));
                view.begin_tab(source.clone(), "/a.txt".into(), cx);
                view.show(source, "/a.txt".into(), read(), window, cx);
                assert_eq!(view.text(cx).as_deref(), Some("edited"));
                assert!(view.dirty(cx));
                assert_eq!(view.editor, editor);
                view.move_tab("/a.txt", "/b.png", cx);
                assert_eq!(view.tabs[1].key, "/a.txt");
                assert_eq!(view.path().as_deref(), Some("/a.txt"));
                assert_eq!(view.editor, editor);
                assert!(view.dirty(cx));
                view.move_tab("/a.txt", "/b.png", cx);
                assert_eq!(view.tabs[0].key, "/a.txt");
                view.request_close("/b.png".into(), "/b.png".into(), window, cx);
                assert_eq!(view.tabs.len(), 1);
                assert_eq!(view.path().as_deref(), Some("/a.txt"));
                view.begin_tab(super::Source::Local("/".into()), "/other/a.txt".into(), cx);
                view.show(
                    super::Source::Local("/".into()),
                    "/other/a.txt".into(),
                    read(),
                    window,
                    cx,
                );
            });
            view
        })
        .unwrap();
    cx.capture_screenshot(handle.into()).unwrap();
}

#[test]
fn saving_one_tab_does_not_block_the_next() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let files = [root.join("a.txt"), root.join("b.txt")];
    for file in &files {
        std::fs::write(file, "original").unwrap();
    }
    let mut cx = preview_context();
    let source = super::Source::Local(root.to_str().unwrap().into());
    let preview = cx.update(|cx| cx.new(FilePreview::new));
    cx.open_window(size(px(420.), px(180.)), |window, cx| {
        let view = preview.clone();
        view.update(cx, |view, cx| {
            for file in &files {
                let path = file.to_str().unwrap();
                view.begin_tab(source.clone(), path.into(), cx);
                view.show(
                    source.clone(),
                    path.into(),
                    rakit_terminal::explorer::Preview {
                        text: "original".into(),
                        truncated: false,
                    },
                    window,
                    cx,
                );
                view.show_editor(path, "edited".into(), window, cx);
                view.save(window, cx);
                view.close(window, cx);
                assert_eq!(view.path().as_deref(), Some(path));
            }
            assert_eq!(view.saving.len(), 2);
            view.select_tab(0, window, cx);
            assert_eq!(view.text(cx).as_deref(), Some("edited"));
            view.show_editor(files[0].to_str().unwrap(), "newer".into(), window, cx);
            view.select_tab(1, window, cx);
            assert_eq!(view.text(cx).as_deref(), Some("edited"));
        });
        view
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let view = preview.read(cx);
        assert!(view.saving.is_empty());
        assert!(!view.dirty(cx));
        assert_eq!(
            view.drafts[files[0].to_str().unwrap()],
            ("edited".into(), "newer".into())
        );
    });
    for file in files {
        assert_eq!(std::fs::read_to_string(file).unwrap(), "edited");
    }
}

#[test]
fn editor_paints_syntax_colors() {
    struct Code(Entity<EditorState>);

    impl Render for Code {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Editor::new(&self.0)
        }
    }

    let mut cx = preview_context();
    for (language, code) in [
        (
            "sql",
            "SELECT 'café', 42, 3.5 FROM items WHERE id = ?; -- note",
        ),
        (language("query.sql"), "SELECT $$café$$::text, $1; -- note"),
        (
            language("file.tsx"),
            "const node = <div>{42}</div>; // note",
        ),
        (language("file.sh"), "if true; then\n  echo 'hello'\nfi"),
        (language("file.rs"), "fn main() {\n    let x = 42;\n}"),
    ] {
        let mut capture = |syntax| {
            let handle = cx
                .open_window(size(px(440.0), px(96.0)), |window, cx| {
                    let editor = cx.new(|cx| {
                        EditorState::new(window, cx)
                            .language(syntax)
                            .default_value(code)
                    });
                    cx.new(|_| Code(editor))
                })
                .unwrap();
            cx.run_until_parked();
            cx.capture_screenshot(handle.into()).unwrap()
        };
        assert_ne!(
            capture(language),
            capture("text"),
            "missing highlighting for {language}"
        );
    }
}

#[test]
fn folds_the_inner_block_and_keeps_the_next_visible_row_outside_it() {
    let folds = [FoldRange::new(1, 9), FoldRange::new(3, 6)];
    assert_eq!(enclosing_fold(&folds, 4), Some(3));
    assert_eq!(enclosing_fold(&folds, 6), Some(1));
    assert_eq!(enclosing_fold(&folds, 9), None);
}

#[test]
fn counts_selected_lines() {
    let text = "one\ntwo\nthree\n";
    assert_eq!(selected_lines(text, 4..7), Some((2, 2)));
    assert_eq!(selected_lines(text, 4..8), Some((2, 2)));
    assert_eq!(selected_lines(text, 0..9), Some((1, 3)));
}

#[test]
fn late_save_keeps_newer_local_edits() {
    let path = "/project/file.txt";
    let mut drafts = HashMap::from([(path.into(), ("original".into(), "newer edit".into()))]);

    FilePreview::acknowledge_draft_save(&mut drafts, path, "original", "saved".into());
    assert_eq!(drafts[path], ("saved".into(), "newer edit".into()));

    FilePreview::acknowledge_draft_save(&mut drafts, path, "saved", "newer edit".into());
    assert!(drafts.is_empty());
}

#[gpui::test]
fn saving_after_an_external_change_keeps_both_versions(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let path = root.join("sample.txt");
    std::fs::write(&path, "original").unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(super::Prefs::new(Default::default()));
    });
    let (view, cx) = cx.add_window_view(|_, cx| FilePreview::new(cx));
    cx.executor().allow_parking();
    view.update_in(cx, |view, window, cx| {
        view.open(
            root.to_str().unwrap().into(),
            path.to_str().unwrap().into(),
            window,
            cx,
        );
    });
    cx.run_until_parked();
    view.update_in(cx, |view, window, cx| {
        let editor = view.editor.as_ref().unwrap();
        editor.update(cx, |editor, cx| editor.set_value("draft", window, cx));
    });
    std::fs::write(&path, "outside").unwrap();
    view.update_in(cx, |view, window, cx| view.save(window, cx));
    cx.run_until_parked();
    view.read_with(cx, |view, cx| {
        assert_eq!(view.error.as_deref(), Some(super::CHANGED));
        assert!(view.dirty(cx));
        assert_eq!(view.text(cx).as_deref(), Some("draft"));
    });
    assert_eq!(std::fs::read_to_string(path).unwrap(), "outside");
}
