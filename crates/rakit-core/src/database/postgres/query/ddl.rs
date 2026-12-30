mod statements;
use super::errors::ddl_failed;
use crate::database::{
    postgres::{self, Target, with_client_for},
    sqlite::schema::Change,
};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

/// Index builds and table rewrites outlast the 5 s limit of a query.
const DDL_BEGIN: &str = "BEGIN READ WRITE; SET LOCAL standard_conforming_strings = on;
     SET LOCAL statement_timeout = '60s'; SET LOCAL lock_timeout = '3s'";
const DDL_LIMIT: Duration = Duration::from_secs(75);
const CREATE_FAILED: &str = "Unable to create the PostgreSQL relation. Check permissions and SQL.";
const UNKNOWN: &str = "PostgreSQL did not confirm the change. Refresh the catalog before retrying.";

pub const COLUMN_TYPES: [&str; 5] = ["BIGINT", "TEXT", "DOUBLE PRECISION", "BOOLEAN", "BYTEA"];

/// A dedicated connection rolls back if it closes before COMMIT.
pub async fn create_relation(
    target: &Target,
    password: &[u8],
    schema: &str,
    change: &Change,
) -> Result<(), &'static str> {
    let sql = statements::create_sql(target.engine, schema, change)?;
    let committing = AtomicBool::new(false);
    let result = with_client_for(target, Some(password), DDL_LIMIT, async |client| {
        let failed = |error| ddl_failed(error, CREATE_FAILED);
        client.batch_execute(DDL_BEGIN).await.map_err(failed)?;
        let statement = client.prepare(&sql).await.map_err(failed)?;
        client.execute(&statement, &[]).await.map_err(failed)?;
        committing.store(true, Ordering::Relaxed);
        client.batch_execute("COMMIT").await.map_err(|_| UNKNOWN)
    })
    .await;
    if result.is_err() && committing.load(Ordering::Relaxed) {
        return Err(UNKNOWN);
    }
    result
}

#[derive(Clone, PartialEq, Eq)]
pub struct SchemaPreview {
    pub sql: String,
    revision: String,
}

pub async fn alter_relation(
    target: &Target,
    password: &[u8],
    relation: &postgres::Relation,
    change: &Change,
    confirmation: Option<&SchemaPreview>,
) -> Result<Option<SchemaPreview>, &'static str> {
    const READ: &str = "Unable to read the current schema.";
    const WRITE: &str =
        "Unable to apply the schema change. Check permissions, dependencies, and existing data.";
    let statements::Alter {
        table,
        existing_index,
        existing_trigger,
        existing_key,
        statements,
    } = statements::alter_sql(target.engine, relation, change)?;
    let sql = statements.join(";\n");
    let committing = AtomicBool::new(false);
    let limit = if confirmation.is_some() {
        DDL_LIMIT
    } else {
        postgres::READ_LIMIT
    };
    let result = with_client_for(target, Some(password), limit, async |client| {
        let failed = |error| ddl_failed(error, WRITE);
        let begin = if confirmation.is_some() {
            DDL_BEGIN
        } else {
            "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY"
        };
        client.batch_execute(begin).await.map_err(failed)?;
        if confirmation.is_some() {
            client.batch_execute(&format!("LOCK TABLE {table} IN ACCESS EXCLUSIVE MODE"))
                .await.map_err(failed)?;
        }
        let row = client.query_opt(
            "SELECT pg_catalog.concat_ws('|', c.oid, c.xmin::pg_catalog.text,
                (SELECT pg_catalog.string_agg(pg_catalog.concat_ws(':', i.indexrelid, pg_catalog.pg_get_indexdef(i.indexrelid)), ',' ORDER BY i.indexrelid)
                 FROM pg_catalog.pg_index i WHERE i.indrelid=c.oid),
                (SELECT pg_catalog.string_agg(a.xmin::pg_catalog.text, ',' ORDER BY a.attnum) FROM pg_catalog.pg_attribute a WHERE a.attrelid=c.oid),
                (SELECT pg_catalog.string_agg(d.xmin::pg_catalog.text, ',' ORDER BY d.oid) FROM pg_catalog.pg_attrdef d WHERE d.adrelid=c.oid),
                (SELECT pg_catalog.string_agg(pg_catalog.concat_ws(':', t.oid, t.xmin::pg_catalog.text), ',' ORDER BY t.oid)
                 FROM pg_catalog.pg_trigger t WHERE t.tgrelid=c.oid),
                (SELECT pg_catalog.string_agg(k.xmin::pg_catalog.text, ',' ORDER BY k.oid) FROM pg_catalog.pg_constraint k WHERE k.conrelid=c.oid),
                (SELECT pg_catalog.string_agg(d.xmin::pg_catalog.text, ',' ORDER BY d.objsubid) FROM pg_catalog.pg_description d
                 WHERE d.objoid=c.oid AND d.classoid='pg_catalog.pg_class'::pg_catalog.regclass)), c.oid
             FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
             WHERE n.nspname::pg_catalog.text=$1 AND c.relname::pg_catalog.text=$2 AND c.relkind IN ('r','p')",
            &[&relation.schema, &relation.name],
        ).await.map_err(|_| READ)?.ok_or("This table is unavailable for schema editing.")?;
        let oid: u32 = row.try_get(1).map_err(|_| READ)?;
        if let Some(name) = existing_key {
            client.query_opt(
                "SELECT oid FROM pg_catalog.pg_constraint
                 WHERE conrelid=$1 AND conname::pg_catalog.text=$2 AND contype='f' AND conparentid=0",
                &[&oid, &name],
            ).await.map_err(|_| READ)?.ok_or("This foreign key is unavailable for schema editing.")?;
        }
        if let Some(name) = existing_trigger {
            client.query_opt(
                "SELECT oid FROM pg_catalog.pg_trigger
                 WHERE tgrelid=$1 AND tgname::pg_catalog.text=$2 AND NOT tgisinternal AND tgparentid=0",
                &[&oid, &name],
            ).await.map_err(|_| READ)?.ok_or("This trigger is unavailable for schema editing.")?;
        }
        let index_oid = if let Some(name) = existing_index {
            let index = client.query_opt(
                "SELECT i.indexrelid FROM pg_catalog.pg_index i
                 JOIN pg_catalog.pg_class c ON c.oid=i.indexrelid
                 WHERE i.indrelid=$1 AND c.relname::pg_catalog.text=$2
                 AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k
                     WHERE k.conindid=i.indexrelid AND k.contype IN ('p','u','x'))",
                &[&oid, &name],
            ).await.map_err(|_| READ)?.ok_or("This index is unavailable for schema editing.")?;
            Some(index.try_get::<_, u32>(0).map_err(|_| READ)?)
        } else {
            None
        };
        let mut revision: String = row.try_get(0).map_err(|_| READ)?;
        if let Change::SavePostgresTrigger { function_schema, function_name, .. } = change {
            let function = client.query_opt(
                "SELECT pg_catalog.concat_ws(':', p.oid, p.xmin::pg_catalog.text)
                 FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid=p.pronamespace
                 WHERE n.nspname::pg_catalog.text=$1 AND p.proname::pg_catalog.text=$2
                    AND p.pronargs=0 AND p.prorettype='pg_catalog.trigger'::pg_catalog.regtype",
                &[function_schema, function_name],
            ).await.map_err(|_| READ)?.ok_or("Choose an existing PostgreSQL trigger function.")?;
            revision.push('|');
            revision.push_str(function.try_get::<_, &str>(0).map_err(|_| READ)?);
        }
        let preview = SchemaPreview { sql, revision };
        let Some(confirmation) = confirmation else { return Ok(Some(preview)); };
        if confirmation != &preview {
            return Err("The schema changed. Generate a new preview before applying.");
        }
        for sql in &statements {
            let statement = client.prepare(sql).await.map_err(failed)?;
            client.execute(&statement, &[]).await.map_err(failed)?;
        }
        if let Some(oid) = index_oid
            && client.query_opt("SELECT oid FROM pg_catalog.pg_class WHERE oid=$1", &[&oid])
                .await.map_err(|_| READ)?.is_some()
        {
            return Err("The schema changed. Generate a new preview before applying.");
        }
        committing.store(true, Ordering::Relaxed);
        let result = client.batch_execute("COMMIT").await;
        if result.as_ref().is_err_and(postgres::commit_uncertain) {
            return Err(UNKNOWN);
        }
        committing.store(false, Ordering::Relaxed);
        result.map_err(failed)?;
        Ok(None)
    }).await;
    if result.is_err() && committing.load(Ordering::Relaxed) {
        Err(UNKNOWN)
    } else {
        result
    }
}
