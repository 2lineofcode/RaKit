use super::formatting::toggle_mark;

use super::*;

#[test]
fn runbook_links_skip_code_and_preserve_multiline_commands() {
    let commands = [
        "pwd".to_owned(),
        "echo '```'\necho '[[private]]'".to_owned(),
    ];
    let body = runbook(&commands).unwrap() + "[[猫]] and `[[not a link]]`";
    let parsed = Document::parse(&body);
    assert_eq!(parsed.wiki.len(), 1);
    assert_eq!(&body[parsed.wiki[0].clone()], "[[猫]]");
    assert_eq!(
        parsed
            .shells
            .into_iter()
            .map(|(_, command)| command)
            .collect::<Vec<_>>(),
        commands
    );
    assert!(runbook(&[" secret".into()]).is_none());
    assert!(runbook(&vec!["x".repeat(8192); 8]).is_none());
    assert!(Document::parse("```python\nx\n```").shells.is_empty());
}

fn shown(text: &str, selection: Range<usize>) -> String {
    let document = Document::parse(text);
    let line = 0..line_end(text, 0);
    let (_, cuts) = document.runs(&line, Some(&selection));
    let mut out = String::new();
    let mut at = 0;
    for cut in cuts {
        out.push_str(&text[at..cut.range.start]);
        match cut.with {
            Replace::Hidden => {}
            Replace::Bullet => out.push('•'),
            Replace::Task(done) => out.push(if done { '☑' } else { '☐' }),
        }
        at = cut.range.end;
    }
    out.push_str(&text[at..line.end]);
    out
}

#[test]
fn inline_styles_cross_lines_and_keep_nested_markers() {
    let text = "**first *nested*\nsecond**\n\nafter";
    let document = Document::parse(text);
    let start = text.find("second").unwrap();
    let (runs, cuts) = document.runs(&(start..start + 8), Some(&(text.len()..text.len())));
    assert!(runs[0].1.bold && !runs[0].1.italic);
    assert_eq!(cuts[0].range, start + 6..start + 8);
}

#[test]
fn preview_hides_punctuation_away_from_the_cursor() {
    let away = |text: &str| {
        let text = format!("{text}\n\nx");
        shown(&text, text.len()..text.len())
    };
    assert_eq!(away("## Title"), "Title");
    assert_eq!(away("a **b** _c_ ~~d~~ `e`"), "a b c d e");
    assert_eq!(away("> quoted"), "quoted");
    assert_eq!(away("- item"), "• item");
    assert_eq!(away("- [x] done"), "☑ done");
    assert_eq!(away("- [ ]"), "☐");
    assert_eq!(shown("- [x] done", 10..10), "☑ done");
    assert_eq!(shown("**b**", 0..0), "**b**");
}

#[test]
fn widgets_open_under_the_cursor_but_tables_stay() {
    let text = "```\ncode\n```\n\n| a |\n| - |\n| 1 |";
    let document = Document::parse(text);
    assert_eq!(document.widgets(&(100..100)).count(), 2);
    let inside: Vec<_> = document.widgets(&(5..5)).map(|block| block.kind).collect();
    assert_eq!(inside, [BlockKind::Table]);
}

fn after(text: &str, edit: Edit) -> String {
    let mut text = text.to_owned();
    text.replace_range(edit.range, &edit.insert);
    text
}

#[test]
fn line_commands_and_list_markers_follow_codemirror() {
    assert_eq!(after("- a", delete_markup("- a", 2..2).unwrap()), "a");
    assert!(delete_markup("- a", 3..3).is_none());
    assert_eq!(
        after("1. a\n2. b\n2. c", renumber("1. a\n2. b\n2. c", 9).unwrap()),
        "1. a\n2. b\n3. c"
    );
    let down = move_lines("a\nb", 0..0, true, false).unwrap();
    assert_eq!(down.select, 2..2);
    assert_eq!(after("a\nb", down), "b\na");
    assert!(move_lines("a\nb", 0..0, false, false).is_none());
    assert_eq!(
        after("a", move_lines("a", 0..0, true, true).unwrap()),
        "a\na"
    );
    assert_eq!(after("a\nb\nc", delete_lines("a\nb\nc", 2..2)), "a\nc");
    assert_eq!(after("  ab", blank_line("  ab", 3)), "  ab\n  ");
}

#[test]
fn images_autolinks_and_formulas_in_lists() {
    let text = "# ![alt](https://x/y.png) <https://a.example>\n\nx";
    assert_eq!(shown(text, text.len()..text.len()), "alt https://a.example");
    let list = "- $a$\n\nx";
    assert_eq!(Document::parse(list).widgets(&(8..8)).count(), 1);
}

#[test]
fn enter_and_formatting_follow_markdown_structure() {
    assert_eq!(after("- a", newline("- a", 3..3)), "- a\n- ");
    assert_eq!(after("9. a", newline("9. a", 4..4)), "9. a\n10. ");
    assert_eq!(
        after("- [x] a", newline("- [x] a", 7..7)),
        "- [x] a\n- [ ] "
    );
    assert_eq!(after("- ", newline("- ", 2..2)), "");
    assert_eq!(after("# a", newline("# a", 3..3)), "# a\n");
    let bold = toggle_mark("a", 0..1, "**");
    assert_eq!(after("a", bold), "**a**");
    assert_eq!(after("**a**", toggle_mark("**a**", 2..3, "**")), "a");
    assert_eq!(
        after("# a\n> b", apply("# a\n> b", 0..7, Action::Numbered)),
        "1. a\n2. b"
    );
    assert_eq!(after("  x", indent("  x", 3..3, true)), "x");
    assert_eq!(after("x", apply("x", 1..1, Action::Rule)), "x\n\n---\n\n");
}
