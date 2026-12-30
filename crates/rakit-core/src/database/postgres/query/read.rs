use super::{
    PARAMS, PageRequest, READ_ONLY, ReadResult, cancel_statement, count_rows,
    errors::failed,
    paging::{PageSql, page_sql, wrapped},
    parse::read_query,
    projection::{Projection, projected_query},
    requested,
};
use crate::database::{
    postgres::{self, Target, with_client},
    sqlite::{
        COLUMNS as MAX_COLUMNS, Column, MAX_RESULT_BYTES, MAX_ROWS, Page, ROW_CELL_COST, Rows,
        projected::ResultPage,
    },
};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

async fn output_info(client: &postgres::Client, columns: &[tokio_postgres::Column]) -> Vec<Column> {
    let tables: Vec<_> = columns
        .iter()
        .map(|column| column.table_oid().unwrap_or(0))
        .collect();
    let attributes: Vec<_> = columns
        .iter()
        .map(|column| column.column_id().unwrap_or(0))
        .collect();
    let origins = client
        .query(
            "SELECT a.attnotnull,
             EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k
                 WHERE k.conrelid=a.attrelid AND k.contype='p' AND a.attnum=ANY(k.conkey))
         FROM pg_catalog.unnest($1::pg_catalog.oid[]) WITH ORDINALITY AS t(oid, pos)
         JOIN pg_catalog.unnest($2::pg_catalog.int2[]) WITH ORDINALITY AS c(attnum, pos) USING (pos)
         LEFT JOIN pg_catalog.pg_attribute a ON a.attrelid=t.oid AND a.attnum=c.attnum
         ORDER BY t.pos",
            &[&tables, &attributes],
        )
        .await
        .unwrap_or_default();
    columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let origin = origins.get(index);
            Column {
                name: column.name().to_owned(),
                data_type: column.type_().name().to_owned(),
                not_null: origin
                    .and_then(|row| row.try_get::<_, Option<bool>>(0).ok().flatten())
                    .unwrap_or(false),
                primary_key: origin.and_then(|row| row.try_get(1).ok()).unwrap_or(false),
                default_value: None,
                comment: None,
            }
        })
        .collect()
}

pub async fn run(
    target: &Target,
    password: &[u8],
    sql: &str,
    embedded: Option<&str>,
    page: Option<PageRequest>,
    canceled: &AtomicBool,
) -> Result<ReadResult, &'static str> {
    let (sql, plan) = read_query(sql)?;
    if canceled.load(Ordering::Acquire) {
        return Err("Query canceled.");
    }
    with_client(target, Some(password), async |client| {
        let read = execute(client, target.engine, sql, plan, embedded, page.as_ref());
        if target.engine != postgres::Engine::Postgres {
            return read.await;
        }
        tokio::select! {
            result = read => result,
            () = requested(canceled) => Err(cancel_statement(client, target).await),
        }
    })
    .await
}

async fn execute(
    client: &postgres::Client,
    engine: postgres::Engine,
    sql: &str,
    plan: bool,
    embedded: Option<&str>,
    page: Option<&PageRequest>,
) -> Result<ReadResult, &'static str> {
    let start = Instant::now();
    let begin = "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY; SET LOCAL standard_conforming_strings = on";
    client.batch_execute(begin).await.map_err(failed)?;
    let original = client.prepare(sql).await.map_err(failed)?;
    if !original.params().is_empty() {
        return Err(PARAMS);
    }
    if plan {
        use futures_lite::StreamExt;
        let data = client
            .query_raw(&original, std::iter::empty::<&str>())
            .await
            .map_err(failed)?;
        tokio::pin!(data);
        let mut result = Rows {
            columns: vec!["QUERY PLAN".into()],
            ..Rows::default()
        };
        let mut remaining = MAX_RESULT_BYTES;
        while let Some(row) = data.next().await {
            let row = row.map_err(failed)?;
            let line: &str = row.try_get(0).map_err(failed)?;
            if line.len() > remaining || result.rows.len() == MAX_ROWS {
                result.truncated = true;
                break;
            }
            remaining -= line.len();
            result.rows.push(vec![Some(line.to_owned())]);
        }
        // The dedicated read-only connection closes here, including a truncated stream.
        result.elapsed_ms = start.elapsed().as_millis() as u64;
        return Ok(ReadResult::Raw(result));
    }
    let count = original.columns().len();
    if count == 0 {
        return Err(READ_ONLY);
    }

    let mut projected = None;
    if count <= MAX_COLUMNS {
        client
            .batch_execute("SAVEPOINT rakit_projection")
            .await
            .map_err(failed)?;
        projected = projected_query(client, sql, &original, embedded)
            .await
            .ok()
            .flatten();
        client
            .batch_execute("ROLLBACK TO SAVEPOINT rakit_projection")
            .await
            .map_err(failed)?;
    }
    let size = page.map_or_else(
        || projected.as_ref().map_or(100, |projection| projection.size),
        |page| page.size.clamp(1, 100),
    );
    let mut offset = page.map_or_else(
        || projected.as_ref().map_or(0, |projection| projection.offset),
        |page| page.offset,
    );

    let raw = || format!("{} LIMIT {}", wrapped(sql, count, false, 0), MAX_ROWS + 1);
    let mut total = None;
    let data = if let Some(projection) = &projected {
        let PageSql {
            paged,
            ordering,
            args,
        } = page_sql(projection, count, page)?;
        let at = |offset| {
            format!(
                "{paged} ORDER BY {ordering} LIMIT {} OFFSET {offset}",
                size + 1
            )
        };
        client
            .batch_execute("SAVEPOINT rakit_stamped")
            .await
            .map_err(failed)?;
        let data = match client.query(&at(offset), &args).await {
            Ok(data) if data.is_empty() && offset > 0 => {
                offset = 0;
                client.query(&at(0), &args).await.map_err(failed)?
            }
            Ok(data) => data,
            Err(error) if page.is_some() => return Err(failed(error)),
            Err(_) => {
                projected = None;
                client
                    .batch_execute("ROLLBACK TO SAVEPOINT rakit_stamped")
                    .await
                    .map_err(failed)?;
                client.query(&raw(), &[]).await.map_err(failed)?
            }
        };
        if projected.is_some() && data.len() > size as usize {
            total = count_rows(client, &paged, &args).await?;
        }
        data
    } else {
        if page.is_some() {
            return Err("Unable to read table data.");
        }
        client.query(&raw(), &[]).await.map_err(failed)?
    };
    let info = if engine == postgres::Engine::Postgres {
        client
            .batch_execute("SAVEPOINT rakit_output_info")
            .await
            .map_err(failed)?;
        let info = output_info(client, &original.columns()[..count.min(MAX_COLUMNS)]).await;
        client
            .batch_execute("ROLLBACK TO SAVEPOINT rakit_output_info")
            .await
            .map_err(failed)?;
        info
    } else {
        Vec::new()
    };
    client.batch_execute("ROLLBACK").await.map_err(failed)?;
    let mut result = Rows {
        info,
        columns: original
            .columns()
            .iter()
            .take(MAX_COLUMNS)
            .map(|column| column.name().to_owned())
            .collect(),
        truncated: count > MAX_COLUMNS || data.len() > MAX_ROWS,
        more_columns: count > MAX_COLUMNS,
        elapsed_ms: start.elapsed().as_millis() as u64,
        ..Rows::default()
    };
    let page_size = if projected.is_some() {
        size as usize
    } else {
        MAX_ROWS
    };
    let mut remaining = if projected.is_some() {
        usize::MAX
    } else {
        MAX_RESULT_BYTES
    };
    for row in data.iter().take(page_size) {
        let mut values = Vec::with_capacity(result.columns.len());
        let mut bytes = result.columns.len();
        for index in 0..result.columns.len() {
            let value: Option<&str> = row.try_get(index).map_err(failed)?;
            bytes += value.map_or(0, |v| v.len().min(ROW_CELL_COST));
            values.push(value.map(str::to_owned));
        }
        if bytes > remaining {
            result.truncated = true;
            break;
        }
        remaining -= bytes;
        result.rows.push(values);
    }
    let Some(Projection {
        table,
        fields,
        writes,
        ..
    }) = projected
    else {
        result.limit_values(&mut []);
        return Ok(ReadResult::Raw(result));
    };
    let mut snapshots: Vec<_> = writes.as_ref().map_or_else(Vec::new, |writes| {
        data.iter()
            .take(result.rows.len())
            .map(|row| postgres::edit::snapshot(row, writes.oid, &fields, writes))
            .collect()
    });
    let fields = if writes.is_some() && fields.iter().any(|field| !field.generated) {
        fields
    } else {
        Vec::new()
    };
    result.limit_values(&mut snapshots);
    let more = data.len() > page_size;
    // Rows are bounded by the outer projection and page size.
    Ok(ReadResult::Projected(Box::new(ResultPage {
        postgres: true,
        table,
        size,
        offset,
        fields: fields.clone(),
        page: Page {
            total: total
                .or_else(|| (!more).then_some(u64::from(offset) + result.rows.len() as u64)),
            rows: result,
            more,
            info: Vec::new(),
            fields,
            postgres_writes: writes,
            snapshots,
        },
    })))
}
