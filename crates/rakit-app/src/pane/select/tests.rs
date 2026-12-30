// Not `*`: GPUI's prelude has its own `test`.
use super::{
    Pos, Selection, double_click, links,
    paths::remote_path,
    tokens::{path_of, word},
};

#[test]
fn remote_words_resolve_against_the_server() {
    let path =
        |token, cwd, home| remote_path(token, cwd, home).map(|path| path.display().to_string());
    assert_eq!(path("src/../a.rs", Some("/w"), ""), Some("/w/a.rs".into()));
    assert_eq!(
        path("/etc/hosts", Some("/w"), ""),
        Some("/etc/hosts".into())
    );
    assert_eq!(path("~/x", None, "/home/u"), Some("/home/u/x".into()));
    assert_eq!(path("~", None, "/home/u"), Some("/home/u".into()));
    assert_eq!(path("~/x", Some("/w"), ""), None);
    assert_eq!(path("x", None, "/home/u"), None);
}

#[test]
fn double_click_follows_smart_select() {
    let text = "see https://a.io/x?y=1, or src/main.rs:12 (foo-bar)";
    let take = |at: &str, smart, allow| {
        let byte = text.find(at).unwrap();
        &text[double_click(text, byte, smart, allow)]
    };
    assert_eq!(take("a.io", true, ""), "https://a.io/x?y=1");
    assert_eq!(take("main", true, ""), "src/main.rs");
    assert_eq!(take("bar", true, ""), "foo-bar");
    assert_eq!(take("bar", false, ""), "bar");
    assert_eq!(take("main", false, "./"), "src/main.rs");
}

// From RaKit's `terminal-mouse-selection.test.mjs`.
#[test]
fn smart_select_follows_the_legacy_precedence() {
    for (text, at, expected) in [
        (
            "'https://example.com/a-file.ts?q=one#part.'",
            "file",
            "https://example.com/a-file.ts?q=one#part",
        ),
        (
            "(user.name+tag@example.co.id)",
            "tag",
            "user.name+tag@example.co.id",
        ),
        ("value=-6.02e+23;", "02", "-6.02e+23"),
        ("value=-٦.٠٢e+٢٣;", "٠٢", "-٦.٠٢e+٢٣"),
        ("cat ~/src/my-file.ts", "file", "~/src/my-file.ts"),
        ("cat 日本/実験ファイル.txt", "実験", "日本/実験ファイル.txt"),
        (r"日本C:\path", "path", r"\path"),
        ("echo e\u{301}quipe-name", "quipe", "e\u{301}quipe-name"),
        ("(foo-bar.baz)", "bar", "foo-bar.baz"),
        ("--foo--bar", "bar", "bar"),
        ("foo + bar", "+", ""),
    ] {
        let range = double_click(text, text.find(at).unwrap(), true, "");
        assert_eq!(&text[range], expected, "{text}");
    }
    let long = "a".repeat(4_000);
    assert_eq!(double_click(&long, 2_000, true, ""), 0..long.len());
    assert_eq!(double_click("", 0, true, ""), 0..0);
    let text = "cat ~/src/foo-bar.txt next";
    let take = |smart, allow| &text[double_click(text, text.find("bar").unwrap(), smart, allow)];
    assert_eq!(take(false, ""), "bar");
    assert_eq!(take(false, "-.~/\\ \t\n"), "~/src/foo-bar.txt");
}

#[test]
fn selects_across_lines_and_finds_tokens() {
    let at = |line, byte| Pos {
        block: 1,
        part: 1,
        line,
        byte,
    };
    let selection = Selection {
        anchor: at(2, 3),
        head: at(0, 4),
        dragging: false,
    };
    assert_eq!(selection.range(1, 1, 0, 10), Some(4..10));
    assert_eq!(selection.range(1, 1, 1, 5), Some(0..5));
    assert_eq!(selection.range(1, 1, 2, 9), Some(0..3));
    assert_eq!(selection.range(1, 1, 3, 9), None);
    assert_eq!(
        &"see (src/a.rs:3:1) now"[word("see (src/a.rs:3:1) now", 8)],
        "src/a.rs:3:1"
    );
    assert_eq!(path_of("src/a.rs:3:1:"), "src/a.rs");
    assert_eq!(links("open https://a.dev/x. now").first(), Some(&(5..20)));
}

#[test]
fn blank_space_beside_a_name_is_not_a_path() {
    use super::tokens::path_word;
    let line = "go    flutter";
    assert_eq!(path_word(line, 0), Some(0..2));
    assert_eq!(path_word(line, 3), None);
    assert_eq!(path_word(line, line.len()), None);
    assert_eq!(path_word(line, 8), Some(6..13));
}

#[gpui::test]
fn backward_drag_joins_wraps_and_preserves_blank_lines(cx: &mut gpui::TestAppContext) {
    use rakit_terminal::{Block, OutputLine, Size, Terminal};
    let size = Size { cols: 80, rows: 24 };
    let (terminal, _events, _worker) = Terminal::disconnected_ssh(size).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::prefs::Prefs::new(Default::default()));
        cx.set_global(crate::history::History::default());
    });
    let (pane, cx) = cx.add_window_view(|window, cx| super::Pane::new(terminal, size, window, cx));
    pane.update(cx, |pane, cx| {
        pane.history.blocks = vec![std::sync::Arc::new(Block {
            id: 1,
            command: String::new(),
            cwd: None,
            remote_session: 0,
            exit_status: None,
            seconds: None,
            lines: ["abé", "漢c", "", "Z!"]
                .into_iter()
                .enumerate()
                .map(|(i, text)| OutputLine {
                    text: text.into(),
                    wrapped: i == 0,
                    ..Default::default()
                })
                .collect(),
        })];
        let at = |line, byte| Pos {
            block: 1,
            part: 1,
            line,
            byte,
        };
        pane.press_text(
            at(3, 1),
            &gpui::MouseDownEvent {
                click_count: 1,
                ..Default::default()
            },
            cx,
        );
        pane.drag_text(at(0, 2), cx);
        pane.history.scroll_by(gpui::px(10.));
        assert_eq!(pane.selected_text().as_deref(), Some("é漢c\n\nZ"));
    });
}
