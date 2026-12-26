use gpui_component::highlighter::LanguageRegistry;

pub fn init() {
    let registry = LanguageRegistry::singleton();
    let Some(mut sql) = registry.language("sql") else {
        return;
    };
    // Fix the Lua digit patterns and match numbers before the literal fallback.
    sql.highlights = sql
        .highlights
        .replace(
            r#"(literal) @string
(comment) @comment @spell
(marginalia) @comment

((literal) @number
   (#match? @number "^[-+]?%d+$"))

((literal) @float
  (#match? @float "^[-+]?%d*\.%d*$"))"#,
            r#"((literal) @number
   (#match? @number "^[-+]?(?:[0-9]+(?:\\.[0-9]*)?|\\.[0-9]+)$"))
(literal) @string
(comment) @comment @spell
(marginalia) @comment"#,
        )
        .into();
    registry.register("sql", &sql);
}

#[cfg(test)]
mod tests {
    use gpui_component::{
        Rope,
        highlighter::{HighlightTheme, SyntaxHighlighter},
    };

    #[test]
    fn sql_highlights_sqlite_and_postgres() {
        super::init();
        let theme = HighlightTheme::default_dark();
        for (sql, tokens) in [
            (
                "SELECT 'café', 42, 3.5 FROM items WHERE id = ?; -- note",
                [
                    ("SELECT", "keyword"),
                    ("'café'", "string"),
                    ("42", "number"),
                    ("3.5", "number"),
                    ("-- note", "comment"),
                ],
            ),
            (
                "SELECT $$café$$::text, $1, 3.5 FROM items WHERE id = 42; -- note",
                [
                    ("FROM", "keyword"),
                    ("$$café$$", "string"),
                    ("42", "number"),
                    ("3.5", "number"),
                    ("-- note", "comment"),
                ],
            ),
        ] {
            let mut highlighter = SyntaxHighlighter::new("sql");
            highlighter.update(None, &Rope::from(sql), None);
            let styles = highlighter.styles(&(0..sql.len()), &*theme);
            for (token, name) in tokens {
                let start = sql.find(token).unwrap();
                let expected = theme.style.syntax.style(name).unwrap();
                assert!(
                    styles.iter().any(|(range, style)| {
                        range.start <= start
                            && range.end >= start + token.len()
                            && *style == expected
                    }),
                    "expected {name} for {token:?} in {sql:?}"
                );
            }
        }
    }
}
