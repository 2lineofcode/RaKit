//! PostgreSQL target and catalog, adapted from RaKit's database/mod.rs (3cab6227).

pub mod diagram;
pub mod edit;
mod properties;
pub mod query;
use super::sqlite::{Column, Filter, Operator, Page, Rows, Sort, Structure};
use serde::{Deserialize, Serialize};
use std::{
    net::IpAddr,
    time::{Duration, Instant},
};
use tokio_postgres::{Client, config::SslMode, types::ToSql};

const AUTHENTICATION_FAILED: &str =
    "PostgreSQL authentication failed. Check the username and password.";

pub fn authentication_failed(error: &str) -> bool {
    error == AUTHENTICATION_FAILED
}

/// PostgreSQL is the only server engine (D33). Profiles of other kinds stay in the
/// vault untouched and are not opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Engine {
    #[default]
    Postgres,
}

impl Engine {
    pub fn from_kind(kind: &str) -> Option<Self> {
        (kind == "postgres").then_some(Self::Postgres)
    }

    pub fn kind(self) -> &'static str {
        "postgres"
    }

    pub fn label(self) -> &'static str {
        "PostgreSQL"
    }

    pub fn port(self) -> u16 {
        5432
    }

    pub fn quote(self, name: &str) -> String {
        identifier(name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Target {
    #[serde(skip)]
    pub engine: Engine,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub database: String,
    #[serde(default)]
    pub username: String,
    #[serde(default = "tls_default")]
    pub tls: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ca_pem: Option<String>,
}

fn tls_default() -> bool {
    true
}

impl Target {
    pub fn from_url(
        raw: &str,
        engine: Engine,
    ) -> Result<(Self, zeroize::Zeroizing<String>), &'static str> {
        let error = "Enter a PostgreSQL URL with one host, username, and database. Supported TLS modes are require, verify-full, and disable.";
        if raw.len() > 8192 {
            return Err(error);
        }
        let raw = raw.trim();
        let url = url::Url::parse(raw).map_err(|_| error)?;
        if !matches!(url.scheme(), "postgres" | "postgresql") || url.fragment().is_some() {
            return Err(error);
        }
        let mut tls = None;
        let mut seen = std::collections::HashSet::new();
        for (key, value) in url.query_pairs() {
            let key = key.to_ascii_lowercase();
            if !seen.insert(key.clone()) || key != "sslmode" {
                return Err(error);
            }
            tls = match value.as_ref() {
                "require" | "verify-full" => Some(true),
                "disable" => Some(false),
                _ => return Err(error),
            };
        }
        let tls = tls.unwrap_or(true);
        let database = url
            .path()
            .strip_prefix('/')
            .filter(|path| !path.contains('/'))
            .ok_or(error)?;
        let decode = |value: &str| {
            let bytes = value.as_bytes();
            if bytes.iter().enumerate().any(|(index, byte)| {
                *byte == b'%'
                    && !bytes
                        .get(index + 1..index + 3)
                        .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
            }) {
                return Err(error);
            }
            percent_encoding::percent_decode_str(value)
                .decode_utf8()
                .map(|value| value.into_owned())
                .map_err(|_| error)
        };
        let target = Self {
            engine,
            host: url
                .host_str()
                .ok_or(error)?
                .trim_matches(['[', ']'])
                .to_owned(),
            port: url.port().unwrap_or_else(|| engine.port()),
            database: decode(database)?,
            username: decode(url.username())?,
            tls,
            ca_pem: None,
        };
        let password = zeroize::Zeroizing::new(decode(url.password().unwrap_or_default())?);
        if !target.valid_address() || !valid_password(&password) {
            return Err(error);
        }
        Ok((target, password))
    }

    pub(super) fn certificate(&self) -> Result<Option<native_tls::Certificate>, &'static str> {
        self.ca_pem
            .as_ref()
            .map(|pem| {
                const CA: &str = "Enter a valid CA certificate and enable TLS.";
                if !self.tls || pem.len() > 16 * 1024 {
                    return Err(CA);
                }
                native_tls::Certificate::from_pem(pem.as_bytes()).map_err(|_| CA)
            })
            .transpose()
    }

    pub fn valid_address(&self) -> bool {
        let host = &self.host;
        let valid_host = host.parse::<IpAddr>().is_ok()
            || (!host.is_empty()
                && host.len() <= 253
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')));
        let valid_text = |text: &str| {
            !text.trim().is_empty() && text.len() <= 255 && !text.chars().any(char::is_control)
        };
        self.port != 0 && valid_host && valid_text(&self.database) && valid_text(&self.username)
    }
}

pub fn valid_password(password: &str) -> bool {
    password.len() <= 1023 && !password.contains(['\n', '\r', '\0'])
}

#[derive(Clone)]
pub struct Relation {
    pub schema: String,
    pub name: String,
    pub view: bool,
}

pub struct Catalog {
    pub search_path: Vec<String>,
    pub relations: Vec<Relation>,
    pub truncated: bool,
}

fn tls_connector(target: &Target) -> Result<postgres_native_tls::MakeTlsConnector, &'static str> {
    let mut builder = native_tls::TlsConnector::builder();
    if let Some(certificate) = target.certificate()? {
        builder.add_root_certificate(certificate);
    }
    builder
        .build()
        .map(postgres_native_tls::MakeTlsConnector::new)
        .map_err(|_| "Unable to initialize PostgreSQL TLS.")
}

/// The whole time allowed for connecting and one operation.
const READ_LIMIT: Duration = Duration::from_secs(8);

async fn with_client<T>(
    target: &Target,
    password: Option<&[u8]>,
    read: impl AsyncFnOnce(&Client) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    with_client_for(target, password, READ_LIMIT, read).await
}

async fn with_client_for<T>(
    target: &Target,
    password: Option<&[u8]>,
    limit: Duration,
    read: impl AsyncFnOnce(&Client) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    if !target.valid_address() {
        return Err("Enter a valid PostgreSQL host, port, database, and username.");
    }
    let tls = tls_connector(target)?;
    let mut config = tokio_postgres::Config::new();
    config
        .host(&target.host)
        .port(target.port)
        .dbname(&target.database)
        .user(&target.username)
        .application_name("RaKit")
        .ssl_mode(if target.tls {
            SslMode::Require
        } else {
            SslMode::Disable
        });
    config.options("-c default_transaction_read_only=on -c statement_timeout=5000");
    if let Some(password) = password.filter(|password| !password.is_empty()) {
        config.password(password);
    }
    tokio::time::timeout(limit, async {
        let (client, connection) = config.connect(tls).await.map_err(|error| {
            match error.code().map(|code| code.code()) {
                Some("28P01" | "28000") => AUTHENTICATION_FAILED,
                Some("3D000") => "The PostgreSQL database does not exist.",
                _ => "Unable to connect to PostgreSQL. Check the host, port, and TLS settings.",
            }
        })?;
        tokio::pin!(connection);
        tokio::select! {
            result = async {
                read(&client).await
            } => result,
            _ = &mut connection => Err("PostgreSQL disconnected while reading data."),
        }
    })
    .await
    .map_err(|_| "PostgreSQL connection timed out.")?
}

pub async fn catalog(target: &Target, password: Option<&[u8]>) -> Result<Catalog, &'static str> {
    const ERROR: &str = "Unable to read the PostgreSQL schema.";
    with_client(target, password, async |client| {
        let sql = "SELECT schemaname, tablename, false FROM pg_catalog.pg_tables
              WHERE schemaname NOT IN ('pg_catalog', 'information_schema') AND schemaname NOT LIKE 'pg_toast%'
             UNION ALL
             SELECT schemaname, viewname, true FROM pg_catalog.pg_views
              WHERE schemaname NOT IN ('pg_catalog', 'information_schema') AND schemaname NOT LIKE 'pg_toast%'
             ORDER BY 1, 2 LIMIT 501";
        let rows = client.query(sql, &[]).await.map_err(|_| ERROR)?;
        let truncated = rows.len() > 500;
        let relations = rows.into_iter().take(500).map(|row| {
            Ok(Relation { schema: row.try_get(0)?, name: row.try_get(1)?, view: row.try_get(2)? })
        }).collect::<Result<_, tokio_postgres::Error>>().map_err(|_| ERROR)?;
        let search_path = client.query_one("SELECT pg_catalog.current_schemas(false)::pg_catalog.text[]", &[])
            .await.and_then(|row| row.try_get(0)).map_err(|_| ERROR)?;
        Ok(Catalog { search_path, relations, truncated })
    }).await
}

fn identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

impl Relation {
    pub fn qualified(&self) -> String {
        format!("{}.{}", identifier(&self.schema), identifier(&self.name))
    }

    pub fn sql_name(&self, engine: Engine) -> String {
        format!(
            "{}.{}",
            engine.quote(&self.schema),
            engine.quote(&self.name)
        )
    }

    pub fn from_qualified(mut text: &str) -> Option<Self> {
        fn part(text: &mut &str) -> Option<String> {
            let mut tail = text.strip_prefix('"')?;
            let mut name = String::new();
            loop {
                let (part, rest) = tail.split_once('"')?;
                name.push_str(part);
                if let Some(rest) = rest.strip_prefix('"') {
                    name.push('"');
                    tail = rest;
                } else {
                    *text = rest;
                    return (!name.is_empty()).then_some(name);
                }
            }
        }
        let schema = part(&mut text)?;
        text = text.strip_prefix('.')?;
        let name = part(&mut text)?;
        text.is_empty().then_some(Self {
            schema,
            name,
            view: false,
        })
    }
}

const READ_ERROR: &str = "Unable to read PostgreSQL table data.";

async fn relation_oid(client: &Client, relation: &Relation) -> Result<u32, &'static str> {
    client
        .query_one(
            "SELECT c.oid FROM pg_catalog.pg_class c
             JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
             WHERE n.nspname::pg_catalog.text = $1 AND c.relname::pg_catalog.text = $2
               AND c.relkind IN ('r', 'p', 'v', 'm', 'f')",
            &[&relation.schema, &relation.name],
        )
        .await
        .and_then(|row| row.try_get(0))
        .map_err(|_| READ_ERROR)
}

async fn columns(client: &Client, oid: u32) -> Result<Vec<Column>, &'static str> {
    client
        .query(
            "SELECT a.attname::pg_catalog.text, pg_catalog.format_type(a.atttypid, a.atttypmod),
                    EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k
                            WHERE k.conrelid = a.attrelid AND k.contype = 'p' AND a.attnum = ANY(k.conkey)),
                    a.attnotnull,
                    CASE WHEN a.attgenerated = '' THEN pg_catalog.left(pg_catalog.pg_get_expr(d.adbin, d.adrelid), 257) END,
                    pg_catalog.left(pg_catalog.col_description(a.attrelid, a.attnum::pg_catalog.int4), 257)
             FROM pg_catalog.pg_attribute a
             LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
             WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped
             ORDER BY a.attnum LIMIT 129",
            &[&oid],
        )
        .await
        .map_err(|_| READ_ERROR)?
        .iter()
        .map(|row| {
            Ok(Column {
                name: row.try_get(0)?,
                data_type: row.try_get(1)?,
                primary_key: row.try_get(2)?,
                not_null: row.try_get(3)?,
                default_value: row.try_get(4)?,
                comment: row.try_get(5)?,
            })
        })
        .collect::<Result<_, tokio_postgres::Error>>()
        .map_err(|_| READ_ERROR)
}

pub async fn structure(
    target: &Target,
    password: &[u8],
    relation: &Relation,
) -> Result<Structure, &'static str> {
    with_client(target, Some(password), async |client| {
        client
            .batch_execute("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .await
            .map_err(|_| "Unable to read PostgreSQL table structure.")?;
        let oid = relation_oid(client, relation).await?;
        properties::read(client, oid).await
    })
    .await
}

/// Keep the page size while bounding the displayed values and rejecting
/// edits based on shortened rows.
fn clip_page(
    rows: &mut [Vec<Option<String>>],
    snapshots: &mut [Option<super::sqlite::edit::Row>],
) -> bool {
    let slots = rows.iter().map(Vec::len).sum::<usize>();
    let budget = (512 * 1024usize).saturating_sub(slots * 6);
    let bytes = rows
        .iter()
        .flatten()
        .flatten()
        .map(String::len)
        .sum::<usize>();
    if bytes <= budget {
        return false;
    }
    let populated = rows.iter().flatten().flatten().count();
    let per_cell = budget / populated;
    for (index, row) in rows.iter_mut().enumerate() {
        for value in row
            .iter_mut()
            .flatten()
            .filter(|value| value.len() > per_cell)
        {
            let marker = if per_cell >= '…'.len_utf8() {
                "…"
            } else {
                ""
            };
            value.truncate(value.floor_char_boundary(per_cell - marker.len()));
            value.push_str(marker);
            if let Some(snapshot) = snapshots.get_mut(index) {
                *snapshot = None;
            }
        }
    }
    true
}

pub async fn preview(
    target: &Target,
    password: &[u8],
    relation: &Relation,
    offset: u32,
    size: u32,
    sort: Option<&Sort>,
    filters: &[Filter],
) -> Result<Page, &'static str> {
    with_client(target, Some(password), async |client| {
        let start = Instant::now();
        client.batch_execute("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .await.map_err(|_| READ_ERROR)?;
        let oid = relation_oid(client, relation).await?;
        let mut info = columns(client, oid).await?;
        let columns_truncated = info.len() > 128;
        info.truncate(128);
        let has_column = |name: &str| info.iter().any(|column| column.name == name);
        let mut predicate = Vec::new();
        let mut values: Vec<&(dyn ToSql + Sync)> = Vec::new();
        if filters.len() > super::sqlite::MAX_FILTERS {
            return Err(READ_ERROR);
        }
        for filter in filters {
            if !has_column(&filter.column) {
                return Err(READ_ERROR);
            }
            if filter.operator.needs_value() && (filter.value.len() > 2048 || filter.value.contains('\0')) {
                return Err("A filter value must be at most 2 KiB and contain no NUL characters.");
            }
            let column = identifier(&filter.column);
            let index = values.len() + 1;
            let cast = format!("{column}::pg_catalog.text");
            let bind = format!("${index}");
            predicate.push(match filter.operator {
                Operator::Contains => {
                    values.push(&filter.value);
                    format!("pg_catalog.strpos(pg_catalog.lower({cast}), pg_catalog.lower({bind})) > 0")
                }
                Operator::Equals => {
                    values.push(&filter.value);
                    format!("{cast} = {bind}")
                }
                Operator::IsNull => format!("{column} IS NULL"),
                Operator::IsNotNull => format!("{column} IS NOT NULL"),
            });
        }
        let mut order = Vec::new();
        if let Some(sort) = sort {
            if !has_column(&sort.column) {
                return Err(READ_ERROR);
            }
            let direction = if sort.descending { "DESC" } else { "ASC" };
            order.push(format!("{} {direction}", identifier(&sort.column)));
        }
        let can_page = !columns_truncated && info.iter().any(|column| column.primary_key);
        order.extend(
            info.iter()
                .filter(|column| column.primary_key && sort.is_none_or(|sort| sort.column != column.name))
                .map(|column| identifier(&column.name)),
        );
        if offset != 0 && !can_page {
            return Err("Pagination requires a primary key.");
        }
        let (snapshot_fields, postgres_writes, update) = if !relation.view && !columns_truncated {
            edit::fields(client, oid).await.unwrap_or_default()
        } else {
            (Vec::new(), None, false)
        };
        let mut projection = info.iter().map(|column| {
            let name = identifier(&column.name);
            format!("pg_catalog.left({name}::pg_catalog.text, 257)")
        }).collect::<Vec<_>>().join(", ");
        if !snapshot_fields.is_empty() {
            projection.push_str(", _rakit_source.tableoid, _rakit_source.ctid::pg_catalog.text, _rakit_source.xmin::pg_catalog.text");
        }
        let mut source = format!("FROM {} AS _rakit_source", relation.qualified());
        if !predicate.is_empty() {
            source.push_str(&format!(" WHERE {}", predicate.join(" AND ")));
        }
        let mut sql = format!("SELECT {projection} {source}");
        if !order.is_empty() {
            sql.push_str(&format!(" ORDER BY {}", order.join(", ")));
        }
        let size = size.clamp(1, 200) as usize;
        sql.push_str(&format!(" LIMIT {} OFFSET {offset}", size + 1));
        let result = client.query(&sql, &values).await.map_err(|_| READ_ERROR)?;
        let has_extra = result.len() > size;
        let total = if can_page && has_extra {
            query::count_rows(client, &format!("SELECT 1 {source}"), &values).await?
        } else if !has_extra && (offset == 0 || !result.is_empty()) {
            Some(u64::from(offset) + result.len() as u64)
        } else {
            None
        };
        let mut truncated = columns_truncated || (!can_page && has_extra);
        let mut rows = result.iter().take(size).map(|row| {
            (0..info.len()).map(|index| {
                let value: Option<&str> = row.try_get(index)?;
                Ok(value.map(|text| match text.char_indices().nth(256) {
                    Some((end, _)) => {
                        truncated = true;
                        format!("{}…", &text[..end])
                    }
                    None => text.to_owned(),
                }))
            }).collect::<Result<Vec<_>, tokio_postgres::Error>>()
        }).collect::<Result<Vec<_>, _>>().map_err(|_| READ_ERROR)?;
        let mut snapshots: Vec<_> = match &postgres_writes {
            Some(writes) if !snapshot_fields.is_empty() => {
                result.iter().take(size).map(|row| edit::snapshot(row, oid, &snapshot_fields, writes)).collect()
            }
            _ => Vec::new(),
        };
        truncated |= clip_page(&mut rows, &mut snapshots);
        Ok(Page {
            total,
            more: can_page && has_extra,
            rows: Rows {
                columns: info.iter().map(|column| column.name.clone()).collect(),
                info: Vec::new(),
                rows,
                truncated,
                more_columns: columns_truncated,
                elapsed_ms: start.elapsed().as_millis() as u64,
            },
            info,
            fields: if update { snapshot_fields } else { Vec::new() },
            postgres_writes,
            snapshots,
        })
    }).await
}
