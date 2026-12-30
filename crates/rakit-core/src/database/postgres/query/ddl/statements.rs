use super::{COLUMN_TYPES, CREATE_FAILED};
use crate::database::{
    postgres::{Engine, Relation, identifier, query::parse::pg_query_body},
    sqlite::schema::{Change, EVENTS, RULES, TIMINGS, default_value},
};

fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 63
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

pub(super) fn create_sql(
    engine: Engine,
    schema: &str,
    change: &Change,
) -> Result<String, &'static str> {
    if engine != Engine::Postgres
        || !valid_name(schema)
        || schema.starts_with("pg_")
        || schema == "information_schema"
    {
        return Err("Choose a valid database schema.");
    }
    let sql = match change {
        Change::CreateTable {
            name: table,
            columns,
        } => {
            if !valid_name(table) {
                return Err("Enter a valid table name.");
            }
            if !(1..=64).contains(&columns.len()) {
                return Err("A table needs between 1 and 64 columns.");
            }
            let mut names = std::collections::HashSet::new();
            let mut primary = Vec::new();
            let mut definitions = Vec::new();
            for column in columns {
                if !valid_name(&column.name) {
                    return Err("Enter a valid column name.");
                }
                if !names.insert(&column.name) {
                    return Err("Column names must be unique.");
                }
                let kind = COLUMN_TYPES
                    .get(column.kind)
                    .ok_or("Choose a valid column type.")?;
                let column_name = identifier(&column.name);
                let required = if column.required || column.primary {
                    " NOT NULL"
                } else {
                    ""
                };
                definitions.push(format!("{column_name} {kind}{required}"));
                if column.primary {
                    primary.push(column_name);
                }
            }
            if !primary.is_empty() {
                definitions.push(format!("PRIMARY KEY ({})", primary.join(", ")));
            }
            format!(
                "CREATE TABLE {}.{} ({})",
                identifier(schema),
                identifier(table),
                definitions.join(", ")
            )
        }
        Change::CreateView { name: view, query } => {
            if !valid_name(view) {
                return Err("Enter a valid view name.");
            }
            let query = pg_query_body(query)?;
            format!(
                "CREATE VIEW {}.{} AS {query}",
                identifier(schema),
                identifier(view)
            )
        }
        _ => return Err(CREATE_FAILED),
    };

    Ok(sql)
}

pub(super) struct Alter<'a> {
    pub(super) table: String,
    pub(super) existing_index: Option<&'a str>,
    pub(super) existing_trigger: Option<&'a str>,
    pub(super) existing_key: Option<&'a str>,
    pub(super) statements: Vec<String>,
}

pub(super) fn alter_sql<'a>(
    engine: Engine,
    relation: &Relation,
    change: &'a Change,
) -> Result<Alter<'a>, &'static str> {
    const INVALID: &str = "Check the schema change fields.";
    if engine != Engine::Postgres
        || relation.view
        || relation.schema.starts_with("pg_")
        || relation.schema == "information_schema"
    {
        return Err(INVALID);
    }
    let checked = |name: &str| valid_name(name).then(|| identifier(name)).ok_or(INVALID);
    checked(&relation.schema)?;
    checked(&relation.name)?;
    let table = relation.qualified();
    let existing_index = match change {
        Change::SaveIndex { existing, .. } => existing.as_deref(),
        Change::DropIndex(name) => Some(name.as_str()),
        _ => None,
    };
    let existing_trigger = match change {
        Change::SavePostgresTrigger { existing, .. } => existing.as_deref(),
        Change::DropTrigger(name) => Some(name.as_str()),
        _ => None,
    };
    let existing_key = match change {
        Change::SaveForeignKey { existing, .. } => existing.as_deref(),
        Change::DropForeignKey(name) => Some(name.as_str()),
        _ => None,
    };
    let mut statements = Vec::new();
    if let Some(name) = existing_key {
        statements.push(format!(
            "ALTER TABLE {table} DROP CONSTRAINT {}",
            checked(name)?
        ));
    }
    if let Some(name) = existing_trigger {
        statements.push(format!("DROP TRIGGER {} ON {table}", checked(name)?));
    }
    if let Some(name) = existing_index {
        statements.push(format!(
            "DROP INDEX {}.{}",
            checked(&relation.schema)?,
            checked(name)?
        ));
    }
    let sql = match change {
        Change::SaveIndex {
            name,
            columns,
            unique,
            ..
        } => {
            if !(1..=32).contains(&columns.len()) {
                return Err(INVALID);
            }
            let columns = columns
                .iter()
                .map(|column| checked(column))
                .collect::<Result<Vec<_>, _>>()?
                .join(", ");
            let unique = if *unique { "UNIQUE " } else { "" };
            Some(format!(
                "CREATE {unique}INDEX {} ON {table} ({columns})",
                checked(name)?
            ))
        }
        Change::SavePostgresTrigger {
            name,
            timing,
            event,
            function_schema,
            function_name,
            ..
        } => {
            let timing = TIMINGS.get(*timing).ok_or(INVALID)?;
            let event = EVENTS.get(*event).ok_or(INVALID)?;
            Some(format!(
                "CREATE TRIGGER {} {timing} {event} ON {table} FOR EACH ROW EXECUTE FUNCTION {}.{}()",
                checked(name)?,
                checked(function_schema)?,
                checked(function_name)?
            ))
        }
        Change::SaveForeignKey {
            name,
            columns,
            target_schema,
            target_table,
            target_columns,
            update,
            delete,
            ..
        } => {
            if columns.len() != target_columns.len() {
                return Err("Select the same number of source and referenced columns.");
            }
            if !(1..=32).contains(&columns.len())
                || target_schema.starts_with("pg_")
                || target_schema == "information_schema"
            {
                return Err(INVALID);
            }
            let names = |columns: &[String]| {
                columns
                    .iter()
                    .map(|name| checked(name))
                    .collect::<Result<Vec<_>, _>>()
                    .map(|names| names.join(", "))
            };
            let update = RULES.get(*update).ok_or(INVALID)?;
            let delete = RULES.get(*delete).ok_or(INVALID)?;
            Some(format!(
                "ALTER TABLE {table} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {}.{} ({}) ON UPDATE {update} ON DELETE {delete}",
                checked(name)?,
                names(columns)?,
                checked(target_schema)?,
                checked(target_table)?,
                names(target_columns)?
            ))
        }
        Change::DropIndex(_) | Change::DropTrigger(_) | Change::DropForeignKey(_) => None,
        change => Some(match change {
            Change::RenameTable(name) => {
                format!("ALTER TABLE {table} RENAME TO {}", checked(name)?)
            }
            Change::RenameColumn { column, name } => {
                format!(
                    "ALTER TABLE {table} RENAME COLUMN {} TO {}",
                    checked(column)?,
                    checked(name)?
                )
            }
            Change::DropColumn(column) => {
                format!("ALTER TABLE {table} DROP COLUMN {}", checked(column)?)
            }
            Change::AddColumn { column, default } => {
                let name = checked(&column.name)?;
                let kind = COLUMN_TYPES.get(column.kind).ok_or(INVALID)?;
                let required = if column.required { " NOT NULL" } else { "" };
                let default = if default.trim().is_empty() {
                    String::new()
                } else {
                    format!(" DEFAULT {}", default_value(default)?)
                };
                format!("ALTER TABLE {table} ADD COLUMN {name} {kind}{required}{default}")
            }
            Change::ColumnType { column, kind } => {
                let kind = COLUMN_TYPES.get(*kind).ok_or(INVALID)?;
                format!(
                    "ALTER TABLE {table} ALTER COLUMN {} TYPE {kind}",
                    checked(column)?
                )
            }
            Change::ColumnDefault { column, value } => {
                let action = if value.trim().is_empty() {
                    "DROP DEFAULT".to_owned()
                } else {
                    format!("SET DEFAULT {}", default_value(value)?)
                };
                format!(
                    "ALTER TABLE {table} ALTER COLUMN {} {action}",
                    checked(column)?
                )
            }
            Change::ColumnRequired { column, required } => {
                let action = if *required { "SET" } else { "DROP" };
                format!(
                    "ALTER TABLE {table} ALTER COLUMN {} {action} NOT NULL",
                    checked(column)?
                )
            }
            Change::Comment { column, text } => {
                if text.len() > 4096 || text.contains('\0') {
                    return Err(INVALID);
                }
                let literal = format!("E'{}'", text.replace('\\', "\\\\").replace('\'', "''"));
                match column {
                    Some(column) => format!(
                        "COMMENT ON COLUMN {table}.{} IS {literal}",
                        checked(column)?
                    ),
                    None => format!("COMMENT ON TABLE {table} IS {literal}"),
                }
            }
            _ => return Err(INVALID),
        }),
    };
    statements.extend(sql);
    Ok(Alter {
        table,
        existing_index,
        existing_trigger,
        existing_key,
        statements,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_requires_one_read_and_a_user_schema() {
        let view = |schema, sql: &str| {
            create_sql(
                Engine::Postgres,
                schema,
                &Change::CreateView {
                    name: "weekly report".into(),
                    query: sql.into(),
                },
            )
        };
        assert_eq!(
            view("sales", "SELECT 1;").unwrap(),
            r#"CREATE VIEW "sales"."weekly report" AS SELECT 1"#
        );
        assert!(view("pg_catalog", "SELECT 1").is_err());
        assert!(view("sales", "SELECT 1; SELECT 2").is_err());
        assert!(view("sales", "DELETE FROM items").is_err());
    }

    #[test]
    fn index_replacement_keeps_the_old_name_and_quotes_each_identifier() {
        let relation = Relation {
            schema: "sales".into(),
            name: "line items".into(),
            view: false,
        };
        let change = Change::SaveIndex {
            existing: Some("old key".into()),
            name: "new key".into(),
            columns: vec!["sku".into(), "a\"b".into()],
            unique: true,
        };
        let plan = alter_sql(Engine::Postgres, &relation, &change).unwrap();
        assert_eq!(plan.existing_index, Some("old key"));
        assert_eq!(
            plan.statements,
            [
                r#"DROP INDEX "sales"."old key""#,
                r#"CREATE UNIQUE INDEX "new key" ON "sales"."line items" ("sku", "a""b")"#,
            ]
        );
        assert!(
            alter_sql(
                Engine::Postgres,
                &relation,
                &Change::RenameTable(" ".into())
            )
            .is_err()
        );
    }
}
