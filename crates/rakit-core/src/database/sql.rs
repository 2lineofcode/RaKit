//! Editing helpers for the SQL editor: which statement to run, and formatting.

use regex::Regex;
use std::sync::LazyLock;

static FORMAT_TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"(?s)(?<comment>--[^\r\n]*|/\*.*?\*/)|(?<quoted>[xX]?'(?:''|[^'])*'|"(?:""|[^"])*"|\x60(?:\x60\x60|[^\x60])*\x60|\[[^\]]*\])|"#,
        r#"(?<parameter>\?[0-9]*|[:@][\p{L}\p{N}_$]+|\$[\p{L}\p{N}_$]+(?:::[\p{L}\p{N}_$]+)*(?:\([^)]*\))?)|"#,
        r#"(?<number>0[xX][0-9a-fA-F_]+|(?:[0-9][0-9_]*(?:\.[0-9_]*)?|\.[0-9][0-9_]*)(?:[eE][+-]?[0-9_]+)?)|"#,
        r#"(?<word>[\p{L}\p{N}_$]+)|->>|->|\|\||<<|>>|<=|>=|==|<>|!=|(?<unfinished>/\*|['"\x60\[])|\S"#,
    ))
    .expect("valid SQLite formatting token pattern")
});

/// The ranges of the statements in `sql`, each with its closing semicolon.
/// Semicolons in strings, names, comments, and trigger bodies do not split.
fn statements(sql: &str) -> Vec<(usize, usize)> {
    let bytes = sql.as_bytes();
    let mut ranges = Vec::new();
    let (mut start, mut end, mut at) = (None, 0, 0);
    let (mut nesting, mut trigger_depth) = (0usize, 0usize);
    let (mut create, mut trigger, mut words) = (false, false, 0usize);
    let skip = |from: usize, delimiter: &str| {
        sql[from..]
            .find(delimiter)
            .map_or(sql.len(), |found| from + found + delimiter.len())
    };
    while at < bytes.len() {
        let token_start = at;
        match bytes[at] {
            byte if byte.is_ascii_whitespace() => {
                at += 1;
                continue;
            }
            b'-' if bytes.get(at + 1) == Some(&b'-') => {
                at += 2;
                at = sql[at..]
                    .find(['\r', '\n'])
                    .map_or(sql.len(), |end| at + end);
                continue;
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at = skip(at + 2, "*/");
                continue;
            }
            b';' if nesting == 0 && trigger_depth == 0 => {
                at += 1;
                if let Some(start) = start.take() {
                    ranges.push((start, at));
                }
                (create, trigger, words) = (false, false, 0);
                continue;
            }
            b'(' => {
                nesting += 1;
                at += 1;
            }
            b')' => {
                nesting = nesting.saturating_sub(1);
                at += 1;
            }
            b'\'' => at = skip(at + 1, "'"),
            b'"' => at = skip(at + 1, "\""),
            b'`' => at = skip(at + 1, "`"),
            b'[' => at = skip(at + 1, "]"),
            _ => {
                let first = sql[at..].chars().next().expect("non-empty SQL tail");
                let word_char = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '$');
                if word_char(first) {
                    at = sql[at..]
                        .find(|ch| !word_char(ch))
                        .map_or(sql.len(), |end| at + end);
                    let word = &sql[token_start..at];
                    if words == 0 {
                        create = start.is_none() && word.eq_ignore_ascii_case("CREATE");
                    }
                    trigger |= create && words < 3 && word.eq_ignore_ascii_case("TRIGGER");
                    if trigger {
                        if word.eq_ignore_ascii_case("BEGIN") || word.eq_ignore_ascii_case("CASE") {
                            trigger_depth += 1;
                        } else if word.eq_ignore_ascii_case("END") {
                            trigger_depth = trigger_depth.saturating_sub(1);
                        }
                    }
                    words += 1;
                } else {
                    at += first.len_utf8();
                    if first.is_whitespace() {
                        continue;
                    }
                }
            }
        }
        start.get_or_insert(token_start);
        end = at;
    }
    if let Some(start) = start {
        ranges.push((start, end));
    }
    ranges
}

/// Pick the previous statement when the cursor is between two statements.
pub fn statement_at(sql: &str, cursor: usize) -> &str {
    let ranges = statements(sql);
    let next = ranges.partition_point(|&(_, end)| end < cursor);
    let selected = match ranges.get(next) {
        Some(&(start, _)) if next > 0 && cursor < start => ranges.get(next - 1),
        Some(range) => Some(range),
        None => ranges.last(),
    };
    selected.map_or("", |&(start, end)| &sql[start..end])
}

/// Format without changing SQLite tokens. The native formatter recognizes
/// keywords from other dialects, so preserve source spelling where necessary.
pub fn format(sql: &str) -> Option<String> {
    let original: Vec<_> = FORMAT_TOKENS.captures_iter(sql).collect();
    if original
        .iter()
        .any(|token| token.name("unfinished").is_some())
    {
        return None;
    }
    let options = sqlformat::FormatOptions {
        indent: sqlformat::Indent::Spaces(2),
        uppercase: Some(true),
        lines_between_queries: 2,
        ..Default::default()
    };
    let formatted = sqlformat::format(sql, &sqlformat::QueryParams::None, &options);
    let formatted_tokens: Vec<_> = FORMAT_TOKENS.captures_iter(&formatted).collect();
    if original.len() != formatted_tokens.len() {
        return None;
    }
    let mut result = String::with_capacity(formatted.len());
    let mut end = 0;
    let mut previous = "";
    let mut indent = "";
    let mut depth = 0usize;
    let mut limit_depth = None;
    let mut offset_break = false;
    let mut cte_levels = Vec::new();
    let mut pragma = false;
    for (original, formatted_token) in original.iter().zip(formatted_tokens) {
        let token = formatted_token.get(0)?;
        let original_text = original.get(0)?.as_str();
        let word = original.name("word").is_some() && formatted_token.name("word").is_some();
        let comment =
            original.name("comment").is_some() && formatted_token.name("comment").is_some();
        if original_text != token.as_str()
            && !(word && original_text.eq_ignore_ascii_case(token.as_str()))
            && !(comment
                && original_text
                    .split_whitespace()
                    .eq(token.as_str().split_whitespace()))
        {
            return None;
        }
        let gap = &formatted[end..token.start()];
        let current = token.as_str();
        let statement_start = matches!(previous, "" | ";" | "(");
        let starts_cte = word && current.eq_ignore_ascii_case("WITH") && statement_start;
        let recursive = word && current.eq_ignore_ascii_case("RECURSIVE") && previous == "WITH";
        if cte_levels.last() == Some(&depth)
            && previous == ")"
            && matches!(
                current,
                "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "REPLACE" | "VALUES"
            )
        {
            cte_levels.pop();
        }
        let starts_pragma = word && current.eq_ignore_ascii_case("PRAGMA") && statement_start;
        pragma |= starts_pragma;
        let cte_binding = cte_levels.last() == Some(&depth)
            && matches!(previous, "WITH" | "RECURSIVE")
            && !recursive;
        let align = |text: &mut String| {
            for _ in &cte_levels {
                text.push_str("  ");
            }
        };
        if gap.contains('\n') || end == 0 {
            indent = gap.rsplit('\n').next().unwrap_or("");
        }
        if word
            && token.as_str() == "OFFSET"
            && limit_depth == Some(depth)
            && !gap.contains('\n')
            && !gap.is_empty()
        {
            result.push('\n');
            result.push_str(indent.strip_suffix("  ").unwrap_or(indent));
            align(&mut result);
            result.push_str("OFFSET\n");
            result.push_str(indent);
            align(&mut result);
            offset_break = true;
            previous = "OFFSET";
        } else {
            if cte_binding && !gap.contains('\n') {
                result.push('\n');
                result.push_str(indent);
                align(&mut result);
            } else if previous == "UNION" && matches!(current, "ALL" | "DISTINCT") {
                result.push(' ');
            } else if current == "("
                && gap.is_empty()
                && (previous == "IN" || pragma || cte_levels.last() == Some(&depth))
            {
                result.push(' ');
            } else if !offset_break || gap.contains('\n') {
                result.push_str(gap);
                if gap.contains('\n') {
                    align(&mut result);
                }
            }
            offset_break = false;
            let text = if starts_cte {
                "WITH"
            } else if recursive {
                "RECURSIVE"
            } else if starts_pragma {
                "PRAGMA"
            } else if word && ["LIKE", "GLOB", "REGEXP", "MATCH"].contains(&current) {
                original_text
            } else {
                current
            };
            result.push_str(text);
            if !comment {
                previous = text;
            }
        }
        if starts_cte {
            cte_levels.push(depth);
        }
        match current {
            "(" => depth += 1,
            ")" => {
                depth = depth.saturating_sub(1);
                if limit_depth.is_some_and(|level| level > depth) {
                    limit_depth = None;
                }
                cte_levels.retain(|&level| level <= depth);
            }
            "LIMIT" => limit_depth = Some(depth),
            ";" => {
                limit_depth = None;
                cte_levels.clear();
                pragma = false;
            }
            _ => {}
        }
        end = token.end();
    }
    result.push_str(&formatted[end..]);
    Some(result)
}

/// Format PostgreSQL while preserving quoted text, operators, and string continuation.
pub fn format_postgres(sql: &str) -> Option<String> {
    use sqlparser::{
        dialect::PostgreSqlDialect,
        tokenizer::{Token, Tokenizer, Whitespace},
    };

    let tokens = |text: &str| {
        let tokens = Tokenizer::new(&PostgreSqlDialect {}, text)
            .with_unescape(false)
            .tokenize()
            .ok()?;
        let mut normalized = Vec::new();
        let mut previous_quoted = false;
        let mut newline = false;
        for mut token in tokens {
            match &mut token {
                Token::Whitespace(Whitespace::Space | Whitespace::Tab) => continue,
                Token::Whitespace(Whitespace::Newline) => {
                    newline = true;
                    continue;
                }
                Token::Whitespace(
                    Whitespace::SingleLineComment { comment, .. }
                    | Whitespace::MultiLineComment(comment),
                ) => {
                    newline |= comment.contains('\n');
                    normalized.push((token, false));
                    continue;
                }
                Token::Word(word) if word.quote_style.is_none() => {
                    word.value.make_ascii_lowercase()
                }
                _ => {}
            }
            // PostgreSQL concatenates adjacent single-quoted literals across a newline.
            let quoted = token.to_string().ends_with('\'');
            normalized.push((token, quoted && previous_quoted && newline));
            previous_quoted = quoted;
            newline = false;
        }
        Some(normalized)
    };
    let original = tokens(sql)?;
    let options = sqlformat::FormatOptions {
        indent: sqlformat::Indent::Spaces(2),
        uppercase: Some(true),
        lines_between_queries: 2,
        ..Default::default()
    };
    let formatted = sqlformat::format(sql, &sqlformat::QueryParams::None, &options);
    (original == tokens(&formatted)?).then_some(formatted)
}

#[cfg(test)]
mod tests {
    use super::{format, statement_at};

    #[test]
    fn matches_legacy_sqlite_ctes_and_pragmas() {
        for (query, expected) in [
            (
                "with x as (select 1), y as (select 2) select * from x,y;",
                "WITH\n  x AS (\n    SELECT\n      1\n  ),\n  y AS (\n    SELECT\n      2\n  )\nSELECT\n  *\nFROM\n  x,\n  y;",
            ),
            (
                "with recursive x(n) as (select 1 union all select n+1 from x where n<3) select * from x;",
                "WITH RECURSIVE\n  x (n) AS (\n    SELECT\n      1\n    UNION ALL\n    SELECT\n      n + 1\n    FROM\n      x\n    WHERE\n      n < 3\n  )\nSELECT\n  *\nFROM\n  x;",
            ),
            (
                "select * from (with x as (select 1) select * from x)",
                "SELECT\n  *\nFROM\n  (\n    WITH\n      x AS (\n        SELECT\n          1\n      )\n    SELECT\n      *\n    FROM\n      x\n  )",
            ),
            (
                "pragma table_info('items'); pragma foreign_keys=on; pragma main.index_list('x');",
                "PRAGMA table_info ('items');\n\nPRAGMA foreign_keys = ON;\n\nPRAGMA main.index_list ('x');",
            ),
            (
                "SELECT 'WITH x AS (SELECT 1)', 'PRAGMA foo(1)'",
                "SELECT\n  'WITH x AS (SELECT 1)',\n  'PRAGMA foo(1)'",
            ),
        ] {
            assert_eq!(format(query).as_deref(), Some(expected), "{query}");
        }
    }

    #[test]
    fn formats_sqlite_clauses_without_rewriting_literals() {
        assert_eq!(
            format("select id from items where id in(1,2) and name like 'a%' limit 5 offset 3;")
                .as_deref(),
            Some(
                "SELECT\n  id\nFROM\n  items\nWHERE\n  id IN (1, 2)\n  AND name like 'a%'\nLIMIT\n  5\nOFFSET\n  3;"
            )
        );
        assert_eq!(
            format("select :param, @another, $param, ?1;").as_deref(),
            Some("SELECT\n  :param,\n  @another,\n  $param,\n  ?1;")
        );
        assert!(format("select 'oops").is_none());
    }

    #[test]
    fn picks_the_statement_under_the_cursor() {
        let sql = "SELECT ';' FROM a; -- ;\nSELECT 2;";
        assert_eq!(statement_at(sql, 0), "SELECT ';' FROM a;");
        assert_eq!(
            statement_at(sql, sql.find("--").unwrap()),
            "SELECT ';' FROM a;"
        );
        assert_eq!(statement_at(sql, sql.len()), "SELECT 2;");
        let trigger = "CREATE TRIGGER t AFTER INSERT ON a BEGIN DELETE FROM b; END;";
        assert_eq!(statement_at(trigger, 5), trigger);
        assert_eq!(statement_at(" -- comment\r/* note */ ; ", 6), "");
        let quoted = "/* setup */ SELECT 'café'';雪', [a;b] /* trailing */";
        assert_eq!(
            statement_at(quoted, quoted.len()),
            "SELECT 'café'';雪', [a;b]"
        );
        let nested = "SELECT (1; 2); SELECT 3;";
        assert_eq!(statement_at(nested, 11), "SELECT (1; 2);");
    }
}
