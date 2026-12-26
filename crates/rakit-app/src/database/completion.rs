//! SQL suggestions from the active connection and statement.

use super::{Catalog, Content, DatabaseView, PostgresJob};
use gpui::{App, AppContext, Task, WeakEntity, Window};
use gpui_kit::component::input::{CompletionProvider, Rope, RopeExt};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit,
    Range, TextEdit,
};
use rakit_core::database::{postgres, sql, sqlite};
use regex::Regex;
use std::{cell::Cell, rc::Rc, sync::LazyLock};

const KEYWORDS: &str = "ALTER AND AS ASC BEGIN BETWEEN BY CASE COMMIT CREATE DELETE DESC DISTINCT DROP ELSE END EXCEPT EXISTS EXPLAIN FROM GROUP HAVING IN INDEX INNER INSERT INTERSECT IS JOIN LEFT LIKE LIMIT NOT NULL OFFSET ON OR ORDER PRAGMA RETURNING ROLLBACK SELECT SET TABLE THEN TRIGGER UNION UPDATE VALUES VIEW WHEN WHERE WITH";

static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)--[^\n]*|/\*.*?(?:\*/|\z)|'(?:[^']|'')*(?:'|\z)|"(?:[^"]|"")*(?:"|\z)|\x60[^\x60]*\x60|\[[^\]]*\]|[\p{L}\p{N}_$]+|[^\s]"#)
        .expect("valid SQL token pattern")
});

fn tokens(sql: &str, postgres: bool) -> impl Iterator<Item = (std::ops::Range<usize>, bool)> {
    let mut offset = 0;
    std::iter::from_fn(move || {
        let token = TOKENS.find_at(sql, offset)?;
        let opaque = postgres
            .then(|| postgres::query::quoted_or_comment_end(sql, token.start()))
            .flatten();
        offset = opaque.unwrap_or(token.end());
        Some((token.start()..offset, opaque.is_some()))
    })
}

pub(super) fn ends_statement(sql: &str, postgres: bool) -> bool {
    tokens(sql, postgres)
        .map(|(range, _)| &sql[range])
        .filter(|token| !token.starts_with("--") && !token.starts_with("/*"))
        .last()
        .is_none_or(|token| token == ";")
}

#[derive(Clone)]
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

fn sql_identifier(token: &str, postgres: bool) -> String {
    if postgres && !token.starts_with('"') {
        token.to_ascii_lowercase()
    } else {
        identifier(token)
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

fn source(
    statement: &str,
    qualifier: Option<&str>,
    postgres: bool,
) -> Option<(Option<String>, String)> {
    let name_of = |token: &str| sql_identifier(token, postgres);
    let mut depth = 0usize;
    let tokens: Vec<_> = tokens(statement, postgres)
        .map(|(range, _)| &statement[range])
        .filter(|token| match *token {
            "(" => {
                depth += 1;
                depth == 1
            }
            ")" => {
                depth = depth.saturating_sub(1);
                depth == 0
            }
            _ => depth == 0 && !token.starts_with("--") && !token.starts_with("/*"),
        })
        .collect();
    for (index, token) in tokens.iter().enumerate() {
        if !["FROM", "JOIN", "INTO", "UPDATE"]
            .iter()
            .any(|keyword| keyword.eq_ignore_ascii_case(token))
        {
            continue;
        }
        let mut index = index + 1;
        let schema = if tokens.get(index + 1) == Some(&".") {
            let schema = name_of(tokens[index]);
            index += 2;
            Some(schema)
        } else {
            None
        };
        let Some(name) = tokens.get(index).filter(|name| **name != "(") else {
            continue;
        };
        let name = name_of(name);
        let alias = tokens
            .get(index + 1)
            .and_then(|next| {
                if next.eq_ignore_ascii_case("AS") {
                    tokens.get(index + 2).copied()
                } else {
                    let clause = [
                        "CROSS",
                        "FETCH",
                        "FOR",
                        "FULL",
                        "GROUP",
                        "HAVING",
                        "INNER",
                        "JOIN",
                        "LEFT",
                        "LIMIT",
                        "NATURAL",
                        "OFFSET",
                        "ON",
                        "ORDER",
                        "RETURNING",
                        "RIGHT",
                        "SET",
                        "TABLESAMPLE",
                        "UNION",
                        "EXCEPT",
                        "INTERSECT",
                        "USING",
                        "VALUES",
                        "WHERE",
                        "WINDOW",
                    ];
                    (!clause.iter().any(|word| next.eq_ignore_ascii_case(word))).then_some(*next)
                }
            })
            .filter(|alias| {
                alias.chars().next().is_some_and(|first| {
                    first.is_alphabetic() || matches!(first, '_' | '"' | '`' | '[')
                })
            });
        if qualifier.is_none_or(|qualifier| {
            let exposed = alias.map_or_else(|| name.clone(), name_of);
            if postgres {
                exposed == qualifier
            } else {
                exposed.eq_ignore_ascii_case(qualifier)
            }
        }) {
            return Some((schema, name));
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
        let request = self.clone();
        let rope = rope.clone();
        // An editor action can request completions while DatabaseView is leased.
        cx.spawn(async move |cx| {
            let task = cx.update(|cx| request.collect(&rope, offset, cx));
            task.await
        })
    }

    fn is_completion_trigger(&self, _: usize, text: &str, _: &mut App) -> bool {
        !text.is_empty()
            && text
                .chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$' | '.'))
    }
}

impl Provider {
    fn collect(
        &self,
        rope: &Rope,
        offset: usize,
        cx: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let text = rope.to_string();
        let Some(before) = text.get(..offset) else {
            return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        };
        let profile = self.profile.get();
        let view = self.view.upgrade();
        let engine = view
            .as_ref()
            .and_then(|view| view.read(cx).server_engine(profile));
        let postgres = engine == Some(postgres::Engine::Postgres);
        if tokens(&text, postgres).any(|(range, opaque)| {
            range.start < offset
                && offset <= range.end
                && (opaque
                    || text[range.clone()].starts_with(['\'', '"', char::from(0x60), '['])
                    || text[range.clone()].starts_with("--")
                    || text[range].starts_with("/*"))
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
            .map(|token| sql_identifier(token.as_str(), postgres));
        let statement = match engine {
            Some(engine) => postgres::query::statement_at(engine, &text, offset),
            None => sql::statement_at(&text, offset),
        };
        let templates = if qualifier.is_none() && ends_statement(&text[..start], postgres) {
            self.templates.offer(start..offset, &prefix)
        } else {
            Vec::new()
        };
        let source = source(statement, qualifier.as_deref(), postgres);
        let embedded = self.relation.as_ref().filter(|_| qualifier.is_none());
        let search_path = view
            .as_ref()
            .and_then(|view| match view.read(cx).catalogs.get(&profile) {
                Some(Catalog::Postgres(catalog)) if postgres => Some(catalog.search_path.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let default_schema = postgres.then(|| {
            embedded
                .and_then(|relation| postgres::Relation::from_qualified(relation))
                .map(|relation| relation.schema)
                .or_else(|| search_path.first().cloned())
                .unwrap_or_else(|| "public".to_owned())
        });
        let range = Range::new(
            rope.offset_to_position(start),
            rope.offset_to_position(offset),
        );
        let (path, relations, postgres, cached, lookup) = view.map_or_else(
            || (None, Vec::new(), Vec::new(), None, None),
            |view| {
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
                let relation = (engine == Some(postgres::Engine::Postgres))
                    .then(|| {
                        if let Some((schema, name)) = &source {
                            if let Some(schema) = schema {
                                postgres
                                    .iter()
                                    .find(|entry| &entry.name == name && &entry.schema == schema)
                                    .cloned()
                            } else {
                                search_path.iter().find_map(|schema| {
                                    postgres
                                        .iter()
                                        .find(|entry| {
                                            &entry.name == name && &entry.schema == schema
                                        })
                                        .cloned()
                                })
                            }
                        } else {
                            postgres::Relation::from_qualified(embedded?)
                        }
                    })
                    .flatten();
                let cached = relation.as_ref().and_then(|relation| {
                    let name = relation.qualified();
                    view.explorer
                        .loaded_structure(profile, &name)
                        .or_else(|| {
                            view.tabs.iter().find_map(|tab| match &tab.content {
                                Content::Table(table)
                                    if tab.profile == profile && table.name == name =>
                                {
                                    table.structure.as_ref()
                                }
                                _ => None,
                            })
                        })
                        .map(|structure| structure.columns.clone())
                        .or_else(|| {
                            view.explorer
                                .completion_columns(profile, &name)
                                .map(<[_]>::to_vec)
                        })
                });
                let lookup = relation.filter(|_| cached.is_none()).and_then(|relation| {
                    let target = view
                        .profiles
                        .iter()
                        .find(|entry| entry.id == profile)?
                        .postgres
                        .clone()?;
                    let password = view.postgres_passwords.get(&profile)?.clone();
                    Some((
                        target,
                        password,
                        relation,
                        view.explorer.completion_revision,
                    ))
                });
                (view.path(profile), relations, postgres, cached, lookup)
            },
        );
        let relation = source.map(|(_, name)| name).or_else(|| embedded.cloned());
        // SQLite structures are read once per table until the catalog changes.
        let (cached_sqlite, revision) = match (&self.view.upgrade(), &relation) {
            (Some(view), Some(name)) if engine.is_none() => {
                let explorer = &view.read(cx).explorer;
                let cached = explorer
                    .loaded_structure(profile, name)
                    .map(|structure| structure.columns.clone())
                    .or_else(|| {
                        explorer
                            .completion_columns(profile, name)
                            .map(<[_]>::to_vec)
                    });
                (cached, explorer.completion_revision)
            }
            _ => (None, 0),
        };
        let view = self.view.clone();
        cx.spawn(async move |cx| {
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
                let extra = if engine == Some(postgres::Engine::Postgres) {
                    "CONFLICT CONSTRAINT FULL ILIKE LATERAL MATERIALIZED SCHEMA TRUNCATE"
                } else {
                    ""
                };
                for keyword in KEYWORDS
                    .split_whitespace()
                    .chain(extra.split_whitespace())
                    .filter(|keyword| *keyword != "PRAGMA" || path.is_some())
                {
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
            if qualifier.is_none() && engine == Some(postgres::Engine::Postgres) {
                let mut schemas = std::collections::BTreeSet::new();
                for relation in &postgres {
                    if schemas.insert(&relation.schema) {
                        add(
                            &relation.schema,
                            postgres::Engine::Postgres.quote(&relation.schema),
                            CompletionItemKind::MODULE,
                            None,
                        );
                    }
                }
            }
            for relation in postgres {
                let text = match &qualifier {
                    None if default_schema.as_ref() == Some(&relation.schema) => {
                        engine.unwrap_or_default().quote(&relation.name)
                    }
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
            let sqlite_columns = if let Some(columns) = cached_sqlite {
                columns
            } else if let (Some(path), Some(name)) = (path, relation) {
                let read = name.clone();
                match cx
                    .background_spawn(async move { sqlite::structure(&path, &read) })
                    .await
                {
                    Ok(structure) => {
                        let columns = structure.columns;
                        let _ = view.update(cx, |view, _| {
                            view.explorer.remember_completion_columns(
                                revision,
                                profile,
                                name,
                                columns.clone(),
                            );
                        });
                        columns
                    }
                    Err(_) => Vec::new(),
                }
            } else {
                Vec::new()
            };
            for column in sqlite_columns {
                add(
                    &column.name,
                    quoted(&column.name),
                    CompletionItemKind::FIELD,
                    Some(column.data_type),
                );
            }
            let postgres_columns = if let Some(columns) = cached {
                columns
            } else if let Some((target, password, relation, revision)) = lookup
                && let Some(runtime) = crate::pane::terminal_ai_runtime()
            {
                let name = relation.qualified();
                let mut job = PostgresJob(runtime.spawn(async move {
                    postgres::structure(&target, &password, &relation).await
                }));
                if let Ok(Ok(structure)) = (&mut job.0).await {
                    let columns = structure.columns;
                    let _ = view.update(cx, |view, _| {
                        view.explorer.remember_completion_columns(
                            revision,
                            profile,
                            name,
                            columns.clone(),
                        );
                    });
                    columns
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            for column in postgres_columns {
                add(
                    &column.name,
                    postgres::Engine::Postgres.quote(&column.name),
                    CompletionItemKind::FIELD,
                    Some(column.data_type),
                );
            }
            Ok(CompletionResponse::Array(items))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{quoted, source};

    #[test]
    fn resolves_qualified_columns_and_quotes_sqlite_names() {
        let query =
            r#"SELECT t. FROM main."Order Items" AS t JOIN categories c ON c.id = t.category"#;
        assert_eq!(
            source(query, Some("t"), false),
            Some((Some("main".into()), "Order Items".into()))
        );
        assert_eq!(
            source(query, Some("c"), false),
            Some((None, "categories".into()))
        );
        assert_eq!(
            source("SELECT 'FROM bogus' FROM items", None, false),
            Some((None, "items".into()))
        );
        assert_eq!(quoted("order items"), "\"order items\"");
        assert_eq!(quoted("item_id"), "item_id");
    }
}
