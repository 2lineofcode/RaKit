//! MySQL-compatible catalog metadata for the Properties tab.

use super::{Conn, Error, Queryable, Relation, columns, identifier};
use crate::database::sqlite::{ForeignKey, Index, Object, Structure};

const ERROR: &str = "Unable to read MySQL table structure.";

pub(super) async fn read(
    client: &mut Conn,
    relation: &Relation,
) -> Result<Structure, &'static str> {
    let columns = columns(client, relation)
        .await?
        .into_iter()
        .take(128)
        .map(|(column, _)| column)
        .collect();
    let args = (&relation.schema, &relation.name);
    let comment: Option<String> = client
        .exec_first(
            "SELECT LEFT(TABLE_COMMENT, 2048) FROM information_schema.TABLES
         WHERE BINARY TABLE_SCHEMA = BINARY ? AND BINARY TABLE_NAME = BINARY ?",
            args,
        )
        .await
        .map_err(|_| ERROR)?;
    let definition = definition(client, relation).await?;
    let foreign_keys = foreign_keys(client, relation).await?;
    let indexes = indexes(client, relation).await?;
    let triggers = triggers(client, relation).await?;
    Ok(Structure {
        truncated: Default::default(),
        definition_truncated: false,
        comment: comment.filter(|comment| !comment.is_empty()),
        definition,
        columns,
        foreign_keys,
        indexes,
        triggers,
    })
}

async fn definition(client: &mut Conn, relation: &Relation) -> Result<String, &'static str> {
    let source = format!(
        "{}.{}",
        identifier(&relation.schema),
        identifier(&relation.name)
    );
    let kind = if relation.view { "VIEW" } else { "TABLE" };
    let row: Option<mysql_async::Row> = match client
        .query_first(format!("SHOW CREATE {kind} {source}"))
        .await
    {
        Ok(row) => row,
        Err(Error::Server(error)) if matches!(error.code, 1142 | 1227 | 1356) => {
            return Ok(String::new());
        }
        Err(_) => return Err(ERROR),
    };
    Ok(row
        .and_then(|row| row.get_opt::<String, _>(1))
        .transpose()
        .map_err(|_| ERROR)?
        .unwrap_or_default()
        .chars()
        .take(32768)
        .collect())
}

async fn foreign_keys(
    client: &mut Conn,
    relation: &Relation,
) -> Result<Vec<ForeignKey>, &'static str> {
    type KeyPart = (String, String, String, String, String, String, String);
    let mut rows: Vec<KeyPart> = client
        .exec(
            "SELECT k.CONSTRAINT_NAME, k.COLUMN_NAME, k.REFERENCED_TABLE_SCHEMA,
                k.REFERENCED_TABLE_NAME, k.REFERENCED_COLUMN_NAME, r.UPDATE_RULE, r.DELETE_RULE
         FROM information_schema.KEY_COLUMN_USAGE k
         JOIN information_schema.REFERENTIAL_CONSTRAINTS r
           ON BINARY r.CONSTRAINT_SCHEMA = BINARY k.CONSTRAINT_SCHEMA
          AND BINARY r.CONSTRAINT_NAME = BINARY k.CONSTRAINT_NAME
          AND BINARY r.TABLE_NAME = BINARY k.TABLE_NAME
         WHERE BINARY k.TABLE_SCHEMA = BINARY ? AND BINARY k.TABLE_NAME = BINARY ?
           AND k.REFERENCED_TABLE_NAME IS NOT NULL
         ORDER BY BINARY k.CONSTRAINT_NAME, k.ORDINAL_POSITION LIMIT 513",
            (&relation.schema, &relation.name),
        )
        .await
        .map_err(|_| ERROR)?;
    if rows.len() > 512
        && let Some(next) = rows.pop()
    {
        while rows.last().is_some_and(|row| row.0 == next.0) {
            rows.pop();
        }
    }
    Ok(rows
        .into_iter()
        .map(
            |(_, column, schema, table, target, update_rule, delete_rule)| ForeignKey {
                name: None,
                editable_name: None,
                column,
                target_table: format!("{}.{}", identifier(&schema), identifier(&table)),
                target_column: Some(target),
                update_rule,
                delete_rule,
            },
        )
        .collect())
}

async fn indexes(client: &mut Conn, relation: &Relation) -> Result<Vec<Index>, &'static str> {
    type IndexPart = (String, Option<String>, Option<u64>, u64, String);
    let mut rows: Vec<IndexPart> = client
        .exec(
            "SELECT INDEX_NAME, COLUMN_NAME, SUB_PART, NON_UNIQUE, INDEX_TYPE
         FROM information_schema.STATISTICS
         WHERE BINARY TABLE_SCHEMA = BINARY ? AND BINARY TABLE_NAME = BINARY ?
         ORDER BY BINARY INDEX_NAME, SEQ_IN_INDEX LIMIT 513",
            (&relation.schema, &relation.name),
        )
        .await
        .map_err(|_| ERROR)?;
    if rows.len() > 512
        && let Some(next) = rows.pop()
    {
        while rows.last().is_some_and(|row| row.0 == next.0) {
            rows.pop();
        }
    }
    Ok(rows
        .chunk_by(|left, right| left.0 == right.0)
        .take(128)
        .map(|index| {
            let (name, _, _, non_unique, method) = &index[0];
            Index {
                name: name.clone(),
                columns: index
                    .iter()
                    .map(|(_, column, prefix, _, _)| match (column, prefix) {
                        (Some(column), Some(prefix)) => format!("{column}({prefix})"),
                        (Some(column), None) => column.clone(),
                        _ => "…".to_owned(),
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
                unique: *non_unique == 0,
                origin: if name == "PRIMARY" { "pk" } else { "c" }.to_owned(),
                method: Some(method.clone()),
                definition: None,
            }
        })
        .collect())
}

async fn triggers(client: &mut Conn, relation: &Relation) -> Result<Vec<Object>, &'static str> {
    let rows: Vec<(String, String, String, String)> = client
        .exec(
            "SELECT TRIGGER_NAME, ACTION_TIMING, EVENT_MANIPULATION, LEFT(ACTION_STATEMENT, 2048)
         FROM information_schema.TRIGGERS
         WHERE BINARY EVENT_OBJECT_SCHEMA = BINARY ? AND BINARY EVENT_OBJECT_TABLE = BINARY ?
         ORDER BY BINARY TRIGGER_NAME LIMIT 128",
            (&relation.schema, &relation.name),
        )
        .await
        .map_err(|_| ERROR)?;
    Ok(rows
        .into_iter()
        .map(|(name, timing, event, statement)| Object {
            name,
            definition: format!("{timing} {event} FOR EACH ROW {statement}"),
        })
        .collect())
}
