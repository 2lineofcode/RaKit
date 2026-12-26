//! Bounded ClickHouse HTTP reads adapted from RaKit's database/clickhouse.rs.

mod sql;

use super::{Catalog, Engine, Relation, Target, valid_password};
use crate::database::sqlite::{
    Column, Filter, MAX_FILTERS, Operator, Outcome, Page, Rows, Sort, Structure,
};
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;
use serde_json::Value;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const READ: &str = "ClickHouse could not run the query. Check the SQL and permissions.";
const UNKNOWN: &str = "ClickHouse did not confirm the change. Refresh the data before retrying.";
const WRITE: &str = "ClickHouse could not save the changes. Check the SQL and permissions.";
const CONNECT: &str = "Unable to connect to ClickHouse. Check the address and TLS settings.";
pub(super) const AUTHENTICATION_FAILED: &str =
    "ClickHouse authentication failed or access was denied.";

pub(super) fn from_url(raw: &str) -> Result<(Target, Zeroizing<String>), &'static str> {
    const INVALID: &str =
        "Enter a ClickHouse HTTP or HTTPS URL with a host, username, and optional database path.";
    let raw = raw.trim();
    if raw.len() > 8192 || raw.contains('\\') {
        return Err(INVALID);
    }
    let url = Url::parse(raw).map_err(|_| INVALID)?;
    let tls = match url.scheme() {
        "https" => true,
        "http" => false,
        _ => return Err(INVALID),
    };
    if url.query().is_some() || url.fragment().is_some() {
        return Err(INVALID);
    }
    let path = url.path().strip_prefix('/').unwrap_or(url.path());
    let decode = |value: &str| {
        percent_encoding::percent_decode_str(value)
            .decode_utf8()
            .map(|text| text.into_owned())
            .map_err(|_| INVALID)
    };
    let authority = raw
        .split_once("://")
        .ok_or(INVALID)?
        .1
        .split('/')
        .next()
        .ok_or(INVALID)?;
    let host_port = authority.rsplit('@').next().ok_or(INVALID)?;
    let port = if host_port.ends_with(']') {
        None
    } else {
        host_port
            .rsplit_once(':')
            .map(|(_, port)| port.parse::<u16>().map_err(|_| INVALID))
            .transpose()?
    };
    let target = Target {
        mongo: None,
        engine: Engine::ClickHouse,
        host: url
            .host_str()
            .ok_or(INVALID)?
            .trim_matches(['[', ']'])
            .to_owned(),
        port: port.unwrap_or(if tls { 8443 } else { 8123 }),
        database: if path.is_empty() {
            "default".to_owned()
        } else {
            decode(path)?
        },
        username: decode(url.username())?,
        tls,
        ca_pem: None,
    };
    let password = Zeroizing::new(decode(url.password().unwrap_or_default())?);
    if !target.valid_address() || target.database.contains('/') || !valid_password(&password) {
        return Err(INVALID);
    }
    Ok((target, password))
}

#[derive(Deserialize)]
struct ResultSet {
    meta: Vec<Field>,
    data: Vec<Vec<Value>>,
}

#[derive(Deserialize)]
struct Field {
    name: String,
}

struct Connection<'a> {
    client: Client,
    url: Url,
    target: &'a Target,
    password: &'a str,
}

impl<'a> Connection<'a> {
    fn new(target: &'a Target, password: Option<&'a [u8]>) -> Result<Self, &'static str> {
        if !target.valid_address() || target.engine != Engine::ClickHouse {
            return Err(CONNECT);
        }
        target.certificate()?;
        let password = std::str::from_utf8(password.unwrap_or_default()).map_err(|_| CONNECT)?;
        let host = if target.host.contains(':') {
            format!("[{}]", target.host)
        } else {
            target.host.clone()
        };
        let scheme = if target.tls { "https" } else { "http" };
        let url =
            Url::parse(&format!("{scheme}://{host}:{}/", target.port)).map_err(|_| CONNECT)?;
        let mut client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .connect_timeout(Duration::from_secs(4));
        if let Some(pem) = &target.ca_pem {
            client = client.add_root_certificate(
                reqwest::Certificate::from_pem(pem.as_bytes()).map_err(|_| CONNECT)?,
            );
        }
        Ok(Self {
            client: client.build().map_err(|_| CONNECT)?,
            url,
            target,
            password,
        })
    }

    fn request(&self, sql: &str) -> reqwest::RequestBuilder {
        self.client
            .post(self.url.clone())
            .basic_auth(&self.target.username, Some(self.password))
            .query(&[
                ("database", self.target.database.as_str()),
                ("wait_end_of_query", "1"),
            ])
            .body(sql.to_owned())
    }

    async fn write(&self, sql: &str) -> Result<Option<u64>, &'static str> {
        #[derive(Deserialize)]
        struct Summary {
            written_rows: String,
        }
        let mut response = self
            .request(sql)
            .timeout(Duration::from_secs(18))
            .query(&[
                ("mutations_sync", "1"),
                ("lightweight_deletes_sync", "1"),
                ("async_insert", "0"),
                ("max_execution_time", "15"),
            ])
            .send()
            .await
            .map_err(|error| if error.is_connect() { CONNECT } else { UNKNOWN })?;
        check_status(&response, true)?;
        let rows = response
            .headers()
            .get("x-clickhouse-summary")
            .and_then(|header| serde_json::from_slice::<Summary>(header.as_bytes()).ok())
            .and_then(|summary| summary.written_rows.parse().ok());
        // A mutation can fail after the server sends the HTTP headers.
        while let Some(chunk) = response.chunk().await.map_err(|_| UNKNOWN)? {
            if !chunk.iter().all(u8::is_ascii_whitespace) {
                return Err(UNKNOWN);
            }
        }
        Ok(rows)
    }

    async fn read(
        &self,
        sql: &str,
        params: &[&str],
        limit: usize,
    ) -> Result<ResultSet, &'static str> {
        const MAX_RESPONSE: usize = 8 * 1024 * 1024;
        let mut response = self
            .request(sql)
            .timeout(Duration::from_secs(8))
            .query(&[
                ("readonly", "1"),
                ("default_format", "JSONCompact"),
                ("output_format_json_quote_64bit_integers", "1"),
                ("output_format_json_quote_decimals", "1"),
                ("max_execution_time", "5"),
                ("max_result_bytes", "8388608"),
                ("max_block_size", "256"),
                ("result_overflow_mode", "break"),
                ("cancel_http_readonly_queries_on_client_close", "1"),
            ])
            .query(&[("max_result_rows", limit)])
            .query(
                &params
                    .iter()
                    .enumerate()
                    .map(|(index, value)| {
                        (
                            format!("param_r{}", index + 1),
                            value
                                .replace('\\', "\\\\")
                                .replace('\t', "\\t")
                                .replace('\n', "\\n")
                                .replace('\r', "\\r"),
                        )
                    })
                    .collect::<Vec<_>>(),
            )
            .send()
            .await
            .map_err(|error| {
                if error.is_timeout() {
                    "Query timed out."
                } else {
                    CONNECT
                }
            })?;
        check_status(&response, false)?;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| READ)? {
            if chunk.len() > MAX_RESPONSE - body.len() {
                return Err("ClickHouse results exceed the 8 MiB limit.");
            }
            body.extend_from_slice(&chunk);
        }
        let mut result: ResultSet = serde_json::from_slice(&body).map_err(|_| READ)?;
        result.data.truncate(limit);
        if result.data.iter().any(|row| row.len() != result.meta.len()) {
            return Err(READ);
        }
        Ok(result)
    }
}

fn check_status(response: &reqwest::Response, write: bool) -> Result<(), &'static str> {
    let exception = response
        .headers()
        .get("x-clickhouse-exception-code")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u32>().ok());
    let status = response.status();
    match (status, exception) {
        (status, None | Some(0)) if status.is_success() => Ok(()),
        (StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN, _) | (_, Some(516)) => {
            Err(AUTHENTICATION_FAILED)
        }
        (_, None | Some(159 | 209 | 236 | 319 | 999)) if write => Err(UNKNOWN),
        (_, _) if write => Err(WRITE),
        (_, Some(159)) => Err("Query timed out."),
        _ => Err(READ),
    }
}

pub(super) use sql::{identifier, is_write};

pub(super) fn qualified(relation: &Relation) -> String {
    format!(
        "{}.{}",
        sql::identifier(&relation.schema),
        sql::identifier(&relation.name)
    )
}

pub(super) async fn catalog(
    target: &Target,
    password: Option<&[u8]>,
) -> Result<Catalog, &'static str> {
    let connection = Connection::new(target, password)?;
    let result = connection
        .read(
            "SELECT name, engine FROM system.tables WHERE database = currentDatabase()
           AND NOT is_temporary AND NOT startsWith(name, '.inner') ORDER BY name LIMIT 501",
            &[],
            501,
        )
        .await?;
    let truncated = result.data.len() > 500;
    let relations = result
        .data
        .iter()
        .take(500)
        .map(|row| {
            let [Value::String(name), Value::String(engine)] = row.as_slice() else {
                return Err(READ);
            };
            Ok(Relation {
                schema: target.database.clone(),
                name: name.clone(),
                view: matches!(
                    engine.as_str(),
                    "View" | "MaterializedView" | "LiveView" | "WindowView"
                ),
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(Catalog {
        search_path: Vec::new(),
        relations,
        truncated,
    })
}

async fn columns(
    connection: &Connection<'_>,
    relation: &Relation,
) -> Result<Vec<Column>, &'static str> {
    let result = connection.read(
        "SELECT name, type, toString(is_in_primary_key), leftUTF8(default_expression, 257), leftUTF8(comment, 257)
         FROM system.columns WHERE database=currentDatabase() AND table={r1:String} ORDER BY position LIMIT 129",
        &[&relation.name], 129,
    ).await?;
    if result.data.is_empty() {
        return Err(READ);
    }
    result
        .data
        .into_iter()
        .map(|row| {
            let [
                Value::String(name),
                Value::String(data_type),
                Value::String(key),
                Value::String(default),
                Value::String(comment),
            ]: [Value; 5] = row.try_into().map_err(|_| READ)?
            else {
                return Err(READ);
            };
            let not_null = !data_type.starts_with("Nullable(")
                && !data_type.starts_with("LowCardinality(Nullable(");
            Ok(Column {
                name,
                data_type,
                not_null,
                primary_key: key == "1",
                default_value: (!default.is_empty()).then_some(default),
                comment: (!comment.is_empty()).then_some(comment),
            })
        })
        .collect()
}

pub(super) async fn structure(
    target: &Target,
    password: &[u8],
    relation: &Relation,
) -> Result<Structure, &'static str> {
    let connection = Connection::new(target, Some(password))?;
    let columns = columns(&connection, relation)
        .await?
        .into_iter()
        .take(128)
        .collect();
    let mut result = connection
        .read(
            "SELECT leftUTF8(create_table_query, 32768), leftUTF8(comment, 2048)
           FROM system.tables WHERE database=currentDatabase() AND name={r1:String} LIMIT 1",
            &[&relation.name],
            1,
        )
        .await?
        .data;
    let [Value::String(definition), Value::String(comment)]: [Value; 2] =
        result.pop().ok_or(READ)?.try_into().map_err(|_| READ)?
    else {
        return Err(READ);
    };
    Ok(Structure {
        truncated: Default::default(),
        definition_truncated: false,
        comment: (!comment.is_empty()).then_some(comment),
        definition,
        columns,
        foreign_keys: Vec::new(),
        indexes: Vec::new(),
        triggers: Vec::new(),
    })
}

pub(super) async fn preview(
    target: &Target,
    password: &[u8],
    relation: &Relation,
    offset: u32,
    size: u32,
    sort: Option<&Sort>,
    filters: &[Filter],
) -> Result<Page, &'static str> {
    let start = Instant::now();
    let connection = Connection::new(target, Some(password))?;
    let mut info = columns(&connection, relation).await?;
    let columns_truncated = info.len() > 128;
    info.truncate(128);
    let column = |name: &str| {
        info.iter()
            .find(|column| column.name == name)
            .map(|_| sql::identifier(name))
            .ok_or(READ)
    };
    if filters.len() > MAX_FILTERS {
        return Err(READ);
    }
    let mut params = Vec::new();
    let mut conditions = Vec::new();
    for filter in filters {
        let name = column(&filter.column)?;
        if filter.operator.needs_value() {
            if filter.value.len() > 2048 || filter.value.contains('\0') {
                return Err("A filter value must be at most 2 KiB and contain no NUL characters.");
            }
            params.push(filter.value.as_str());
        }
        let bind = format!("{{r{}:String}}", params.len());
        conditions.push(match filter.operator {
            Operator::Contains => {
                format!("positionCaseInsensitiveUTF8(toString({name}), {bind}) > 0")
            }
            Operator::Equals => format!("toString({name}) = {bind}"),
            Operator::IsNull => format!("isNull({name})"),
            Operator::IsNotNull => format!("isNotNull({name})"),
        });
    }
    let projection = info
        .iter()
        .map(|column| sql::identifier(&column.name))
        .collect::<Vec<_>>()
        .join(", ");
    let mut query = format!("SELECT {projection} FROM {}", qualified(relation));
    if !conditions.is_empty() {
        query.push_str(&format!(" WHERE {}", conditions.join(" AND ")));
    }
    if let Some(sort) = sort {
        let direction = if sort.descending { "DESC" } else { "ASC" };
        query.push_str(&format!(" ORDER BY {} {direction}", column(&sort.column)?));
    }
    let size = size.clamp(1, 200) as usize;
    query.push_str(&format!(" LIMIT {} OFFSET {offset}", size + 1));
    let mut result = connection.read(&query, &params, size + 1).await?;
    let more = result.data.len() > size;
    let total = (!more && (offset == 0 || !result.data.is_empty()))
        .then_some(u64::from(offset) + result.data.len() as u64);
    result.data.truncate(size);
    let mut rows = output(result, size, start);
    rows.truncated |= columns_truncated;
    Ok(Page {
        rows,
        more,
        total,
        info,
        fields: Vec::new(),
        postgres_writes: None,
        search_documents: None,
        mongo_fingerprints: Vec::new(),
        mongo_collection: None,
        snapshots: Vec::new(),
    })
}

fn output(result: ResultSet, limit: usize, start: Instant) -> Rows {
    let mut truncated = result.meta.len() > 128 || result.data.len() > limit;
    let rows = result
        .data
        .into_iter()
        .take(limit)
        .map(|row| {
            row.into_iter()
                .take(128)
                .map(|value| {
                    let text = match value {
                        Value::Null => return None,
                        Value::String(text) => text,
                        value => value.to_string(),
                    };
                    Some(match text.char_indices().nth(256) {
                        Some((end, _)) => {
                            truncated = true;
                            format!("{}…", &text[..end])
                        }
                        None => text,
                    })
                })
                .collect()
        })
        .collect();
    Rows {
        more_columns: false,
        columns: result
            .meta
            .into_iter()
            .take(128)
            .map(|column| column.name)
            .collect(),
        info: Vec::new(),
        rows,
        truncated,
        elapsed_ms: start.elapsed().as_millis() as u64,
    }
}

pub(super) fn read_statement(sql: &str) -> Result<&str, &'static str> {
    sql::read_statement(sql)
}

pub(super) async fn run(target: &Target, password: &[u8], sql: &str) -> Result<Rows, &'static str> {
    let start = Instant::now();
    let sql = read_statement(sql)?;
    let result = Connection::new(target, Some(password))?
        .read(sql, &[], 201)
        .await?;
    Ok(output(result, 200, start))
}

pub(super) async fn write(
    target: &Target,
    password: &[u8],
    sql: &str,
    canceled: &AtomicBool,
) -> Result<Outcome, &'static str> {
    let (sql, insert) = sql::write_statement(sql)?;
    let connection = Connection::new(target, Some(password))?;
    if canceled.load(Ordering::Acquire) {
        return Err("Query canceled.");
    }
    let start = Instant::now();
    let rows = connection.write(&sql).await?;
    let elapsed_ms = start.elapsed().as_millis() as u64;
    Ok(match rows.filter(|_| insert) {
        Some(rows) => Outcome::Changed {
            rows: usize::try_from(rows).unwrap_or(usize::MAX),
            elapsed_ms,
        },
        None => Outcome::Applied { elapsed_ms },
    })
}
