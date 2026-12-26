//! SQL suggestions from the active connection and statement.

use super::{Catalog, DatabaseView};
use gpui::{App, AppContext, Task, WeakEntity, Window};
use gpui_kit::component::input::{CompletionProvider, Rope, RopeExt};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit,
    Range, TextEdit,
};
use rakit_core::database::{sql, sqlite};
use regex::Regex;
use std::{cell::Cell, rc::Rc, sync::LazyLock};

const KEYWORDS: &str = "ALTER AND AS ASC BEGIN BETWEEN BY CASE COMMIT CREATE DELETE DESC DISTINCT DROP ELSE END EXCEPT EXISTS EXPLAIN FROM GROUP HAVING IN INDEX INNER INSERT INTERSECT IS JOIN LEFT LIKE LIMIT NOT NULL OFFSET ON OR ORDER PRAGMA RETURNING ROLLBACK SELECT SET TABLE THEN TRIGGER UNION UPDATE VALUES VIEW WHEN WHERE WITH";

static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)--[^\n]*|/\*.*?(?:\*/|\z)|'(?:[^']|'')*(?:'|\z)|"(?:[^"]|"")*(?:"|\z)|\x60[^\x60]*\x60|\[[^\]]*\]|[\p{L}\p{N}_$]+|[^\s]"#)
        .expect("valid SQL token pattern")
});

pub(super) fn ends_statement(sql: &str) -> bool {
    TOKENS
        .find_iter(sql)
        .map(|token| token.as_str())
        .filter(|token| !token.starts_with("--") && !token.starts_with("/*"))
        .last()
        .is_none_or(|token| token == ";")
}

pub(super) struct Provider {
    pub(super) profile: Cell<i64>,
    pub(super) relation: Option<String>,
    pub(super) view: WeakEntity<DatabaseView>,
    pub(super) templates: Rc<super::templates::Session>,
}

fn identifier(token: &str) -> String {
    match token.as_bytes() {
        [b'"', .., b'"'] => token[1..token.len() - 1].replace("\"\"", "\""),
        [0x60, .., 0x60] | [b'[', .., b']'] => token[1..token.len() - 1].to_owned(),
        _ => token.to_owned(),
    }
}

fn quoted(name: &str) -> String {
    if name.starts_with(|ch: char| ch.is_ascii_lowercase() || ch == '_')
        && name
            .bytes()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == b'_')
        && !KEYWORDS
            .split_whitespace()
            .any(|word| word.eq_ignore_ascii_case(name))
    {
        name.to_owned()
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

fn source(statement: &str, qualifier: Option<&str>) -> Option<String> {
    let tokens: Vec<_> = TOKENS
        .find_iter(statement)
        .map(|token| token.as_str())
        .filter(|token| !token.starts_with("--") && !token.starts_with("/*"))
        .collect();
    for (index, token) in tokens.iter().enumerate() {
        if !["FROM", "JOIN", "INTO", "UPDATE"]
            .iter()
            .any(|keyword| keyword.eq_ignore_ascii_case(token))
        {
            continue;
        }
        let mut index = index + 1;
        if tokens.get(index + 1) == Some(&".") {
            index += 2;
        }
        let Some(name) = tokens.get(index).filter(|name| **name != "(") else {
            continue;
        };
        let name = identifier(name);
        let alias = tokens.get(index + 1).and_then(|next| {
            if next.eq_ignore_ascii_case("AS") {
                tokens.get(index + 2)
            } else {
                Some(next)
            }
        });
        if qualifier.is_none_or(|qualifier| {
            name.eq_ignore_ascii_case(qualifier)
                || alias.is_some_and(|alias| identifier(alias).eq_ignore_ascii_case(qualifier))
        }) {
            return Some(name);
        }
    }
    None
}

impl CompletionProvider for Provider {
    fn completions(
        &self,
        rope: &Rope,
        offset: usize,
        _: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let text = rope.to_string();
        let Some(before) = text.get(..offset) else {
            return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        };
        if TOKENS.find_iter(&text).any(|token| {
            token.start() < offset
                && offset <= token.end()
                && (token
                    .as_str()
                    .starts_with(['\'', '"', char::from(0x60), '['])
                    || token.as_str().starts_with("--")
                    || token.as_str().starts_with("/*"))
        }) {
            return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        }
        let start = before
            .trim_end_matches(|ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$')
            .len();
        let prefix = before[start..].to_lowercase();
        let qualifier = before[..start]
            .strip_suffix('.')
            .and_then(|before| TOKENS.find_iter(before).last())
            .map(|token| identifier(token.as_str()));
        let statement = sql::statement_at(&text, offset);
        let templates = if qualifier.is_none() && ends_statement(&text[..start]) {
            self.templates.offer(start..offset, &prefix)
        } else {
            Vec::new()
        };
        let relation = source(statement, qualifier.as_deref())
            .or_else(|| qualifier.is_none().then(|| self.relation.clone()).flatten());
        let range = Range::new(
            rope.offset_to_position(start),
            rope.offset_to_position(offset),
        );
        let profile = self.profile.get();
        let (path, relations, postgres, engine) =
            self.view
                .upgrade()
                .map_or((None, Vec::new(), Vec::new(), None), |view| {
                    let view = view.read(cx);
                    let relations = match view.catalogs.get(&profile) {
                        Some(Catalog::Ready(catalog)) => {
                            catalog.relations.iter().map(|r| r.name.clone()).collect()
                        }
                        _ => Vec::new(),
                    };
                    let postgres = match view.catalogs.get(&profile) {
                        Some(Catalog::Postgres(catalog)) => catalog.relations.clone(),
                        _ => Vec::new(),
                    };
                    (
                        view.path(profile),
                        relations,
                        postgres,
                        view.server_engine(profile),
                    )
                });
        cx.background_spawn(async move {
            let mut items = Vec::new();
            let mut add = |label: &str, new_text, kind, detail| {
                if label.to_lowercase().starts_with(&prefix) {
                    items.push(CompletionItem {
                        label: label.to_owned(),
                        kind: Some(kind),
                        detail,
                        text_edit: Some(CompletionTextEdit::Edit(TextEdit { range, new_text })),
                        ..Default::default()
                    });
                }
            };
            if qualifier.is_none() {
                for (label, detail, text) in templates {
                    add(
                        label,
                        text,
                        CompletionItemKind::SNIPPET,
                        Some(rakit_core::i18n::t(detail).into()),
                    );
                }
                for keyword in KEYWORDS.split_whitespace() {
                    add(
                        keyword,
                        keyword.to_owned(),
                        CompletionItemKind::KEYWORD,
                        None,
                    );
                }
                if path.is_some() {
                    add("main", "main".to_owned(), CompletionItemKind::MODULE, None);
                }
            }
            if qualifier
                .as_ref()
                .is_none_or(|name| name.eq_ignore_ascii_case("main"))
            {
                for name in relations {
                    add(
                        &name,
                        quoted(&name),
                        CompletionItemKind::CLASS,
                        Some("main".to_owned()),
                    );
                }
            }
            for relation in postgres {
                let text = match &qualifier {
                    None => relation.sql_name(engine.unwrap_or_default()),
                    Some(schema) if schema == &relation.schema => {
                        engine.unwrap_or_default().quote(&relation.name)
                    }
                    Some(_) => continue,
                };
                add(
                    &relation.name,
                    text,
                    CompletionItemKind::CLASS,
                    Some(relation.schema),
                );
            }
            if let (Some(path), Some(relation)) = (path, relation)
                && let Ok(structure) = sqlite::structure(&path, &relation)
            {
                for column in structure.columns {
                    add(
                        &column.name,
                        quoted(&column.name),
                        CompletionItemKind::FIELD,
                        Some(column.data_type),
                    );
                }
            }
            Ok(CompletionResponse::Array(items))
        })
    }

    fn is_completion_trigger(&self, _: usize, text: &str, _: &mut App) -> bool {
        !text.is_empty()
            && text
                .chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$' | '.'))
    }
}

#[cfg(test)]
mod tests {
    use super::{quoted, source};

    #[test]
    fn resolves_qualified_columns_and_quotes_sqlite_names() {
        let query =
            r#"SELECT t. FROM main."Order Items" AS t JOIN categories c ON c.id = t.category"#;
        assert_eq!(source(query, Some("t")).as_deref(), Some("Order Items"));
        assert_eq!(source(query, Some("c")).as_deref(), Some("categories"));
        assert_eq!(
            source("SELECT 'FROM bogus' FROM items", None).as_deref(),
            Some("items")
        );
        assert_eq!(quoted("order items"), "\"order items\"");
        assert_eq!(quoted("item_id"), "item_id");
    }
}
