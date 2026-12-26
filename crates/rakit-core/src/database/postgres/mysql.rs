//! MySQL protocol catalog and grid queries, adapted from RaKit's database/mysql.rs.

mod properties;
pub(super) mod query;

use super::{Catalog, Engine, Relation, Target};
use crate::database::sqlite::{Column, Filter, MAX_FILTERS, Operator, Page, Rows, Sort, Structure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use mysql_async::{Conn, Error, IoError, OptsBuilder, Params, SslOpts, Value, prelude::Queryable};
use std::time::{Duration, Instant};
use tokio::time::{timeout, timeout_at};

const READ: &str = "Unable to read MySQL table data.";
pub(super) const AUTHENTICATION_FAILED: &str = "MySQL rejected the username or password.";

async fn connect<T>(
    target: &Target,
    password: Option<&[u8]>,
    operation: impl AsyncFnOnce(&mut Conn) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    if !target.valid_address() {
        return Err("Enter a valid MySQL host, port, database, and username. TLS is required.");
    }
    let password = std::str::from_utf8(password.unwrap_or_default())
        .map_err(|_| "Enter a valid MySQL database password.")?;
    target.certificate()?;
    let mut roots = Vec::new();
    if let Some(pem) = &target.ca_pem {
        let error = "Enter one PEM-encoded MySQL CA certificate.";
        let body = pem
            .trim()
            .strip_prefix("-----BEGIN CERTIFICATE-----")
            .and_then(|body| body.strip_suffix("-----END CERTIFICATE-----"))
            .ok_or(error)?;
        roots.push(
            STANDARD
                .decode(body.split_ascii_whitespace().collect::<String>())
                .map_err(|_| error)?
                .into(),
        );
    }
    let options = OptsBuilder::default()
        .ip_or_hostname(&target.host)
        .tcp_port(target.port)
        .prefer_socket(false)
        .user(Some(&target.username))
        .pass(Some(password))
        .db_name(Some(&target.database))
        .max_allowed_packet(Some(1024 * 1024))
        .ssl_opts(Some(SslOpts::default().with_root_certs(roots)));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let expired = "MySQL connection timed out.";
    let mut client = timeout_at(deadline, Conn::new(options))
        .await
        .map_err(|_| expired)?
        .map_err(connection_error)?;
    let result = timeout_at(deadline, async {
        match target.engine {
            Engine::Mariadb | Engine::Tidb => {
                let version: String = client
                    .query_first("SELECT VERSION()")
                    .await
                    .map_err(connection_error)?
                    .ok_or(READ)?;
                let version = version.to_ascii_lowercase();
                if target.engine == Engine::Mariadb {
                    if !version.contains("mariadb") {
                        return Err("This server is not MariaDB.");
                    }
                    client
                        .query_drop("SET SESSION max_statement_time = 5")
                        .await
                        .map_err(connection_error)?;
                } else {
                    if !version.contains("-tidb") {
                        return Err("This server is not TiDB.");
                    }
                    client
                        .query_drop("SET SESSION max_execution_time = 5000")
                        .await
                        .map_err(connection_error)?;
                }
            }
            _ => client
                .query_drop("SET SESSION max_execution_time = 5000")
                .await
                .map_err(connection_error)?,
        }
        operation(&mut client).await
    })
    .await
    .unwrap_or(Err(expired));
    let _ = timeout(Duration::from_millis(250), client.disconnect()).await;
    result
}

fn connection_error(error: Error) -> &'static str {
    match error {
        Error::Io(IoError::Tls(_))
        | Error::Driver(mysql_async::DriverError::NoClientSslFlagFromServer) => {
            "MySQL TLS verification failed. Check the hostname and CA certificate."
        }
        Error::Server(error) if error.code == 1045 => AUTHENTICATION_FAILED,
        Error::Server(error) if matches!(error.code, 1044 | 1049) => {
            "MySQL could not open the database. Check its name and permissions."
        }
        _ => "Unable to connect to MySQL. Check the host and port.",
    }
}

pub(super) async fn catalog(
    target: &Target,
    password: Option<&[u8]>,
) -> Result<Catalog, &'static str> {
    connect(target, password, async |client| {
        let rows: Vec<(String, String, String)> = client
            .exec(
                "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES
             WHERE TABLE_SCHEMA = DATABASE() AND BINARY TABLE_SCHEMA = BINARY DATABASE()
               AND TABLE_TYPE IN ('BASE TABLE', 'SYSTEM VERSIONED', 'VIEW')
             ORDER BY BINARY TABLE_NAME LIMIT 501",
                (),
            )
            .await
            .map_err(|_| "Unable to read the MySQL catalog.")?;
        Ok(Catalog {
            search_path: Vec::new(),
            truncated: rows.len() > 500,
            relations: rows
                .into_iter()
                .take(500)
                .map(|(schema, name, kind)| Relation {
                    schema,
                    name,
                    view: kind == "VIEW",
                })
                .collect(),
        })
    })
    .await
}

async fn columns(
    client: &mut Conn,
    relation: &Relation,
) -> Result<Vec<(Column, bool)>, &'static str> {
    let rows: Vec<(
        String,
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
    )> = client
        .exec(
            "SELECT COLUMN_NAME, COLUMN_TYPE, DATA_TYPE, IS_NULLABLE, COLUMN_KEY,
                    LEFT(COLUMN_DEFAULT, 257), LEFT(COLUMN_COMMENT, 257)
             FROM information_schema.COLUMNS
             WHERE TABLE_SCHEMA = DATABASE() AND BINARY TABLE_SCHEMA = BINARY ?
               AND BINARY TABLE_NAME = BINARY ? ORDER BY ORDINAL_POSITION LIMIT 129",
            (&relation.schema, &relation.name),
        )
        .await
        .map_err(|_| READ)?;
    if rows.is_empty() {
        return Err(READ);
    }
    Ok(rows
        .into_iter()
        .map(
            |(name, data_type, kind, nullable, key, default_value, comment)| {
                let binary = matches!(
                    kind.as_str(),
                    "binary"
                        | "varbinary"
                        | "blob"
                        | "tinyblob"
                        | "mediumblob"
                        | "longblob"
                        | "bit"
                        | "geometry"
                        | "point"
                        | "linestring"
                        | "polygon"
                        | "multipoint"
                        | "multilinestring"
                        | "multipolygon"
                        | "geometrycollection"
                        | "vector"
                );
                (
                    Column {
                        name,
                        data_type,
                        primary_key: key == "PRI",
                        not_null: nullable == "NO",
                        default_value,
                        comment: comment.filter(|comment| !comment.is_empty()),
                    },
                    binary,
                )
            },
        )
        .collect())
}

pub(super) async fn structure(
    target: &Target,
    password: &[u8],
    relation: &Relation,
) -> Result<Structure, &'static str> {
    connect(target, Some(password), async |client| {
        properties::read(client, relation).await
    })
    .await
}

pub(in crate::database) fn identifier(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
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
    connect(target, Some(password), async |client| {
        let start = Instant::now();
        let mut info = columns(client, relation).await?;
        let mut truncated = info.len() > 128;
        info.truncate(128);
        let column = |name: &str| {
            info.iter()
                .find(|(column, _)| column.name == name)
                .map(|_| identifier(name))
                .ok_or(READ)
        };
        let mut params = Vec::new();
        let mut conditions = Vec::new();
        if filters.len() > MAX_FILTERS {
            return Err(READ);
        }
        for filter in filters {
            let name = column(&filter.column)?;
            if filter.operator.needs_value() {
                if filter.value.len() > 2048 || filter.value.contains('\0') {
                    return Err(
                        "A filter value must be at most 2 KiB and contain no NUL characters.",
                    );
                }
                params.push(Value::from(filter.value.as_str()));
            }
            conditions.push(match filter.operator {
                Operator::Contains => format!("LOCATE(LOWER(?), LOWER(CAST({name} AS CHAR))) > 0"),
                Operator::Equals => format!("CAST({name} AS BINARY) = CAST(? AS BINARY)"),
                Operator::IsNull => format!("{name} IS NULL"),
                Operator::IsNotNull => format!("{name} IS NOT NULL"),
            });
        }
        let mut order = Vec::new();
        if let Some(sort) = sort {
            let name = column(&sort.column)?;
            let direction = if sort.descending { "DESC" } else { "ASC" };
            order.push(format!("{name} {direction}"));
        }
        order.extend(
            info.iter()
                .filter(|(column, _)| {
                    column.primary_key && sort.is_none_or(|sort| sort.column != column.name)
                })
                .map(|(column, _)| identifier(&column.name)),
        );
        let project = info
            .iter()
            .map(|(column, binary)| {
                let name = identifier(&column.name);
                if *binary {
                    format!("CONCAT('0x', LOWER(LEFT(HEX({name}), 256)))")
                } else {
                    format!("LEFT(CAST({name} AS CHAR CHARACTER SET utf8mb4), 257)")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let mut sql = format!(
            "SELECT {project} FROM {}.{}",
            identifier(&relation.schema),
            identifier(&relation.name)
        );
        if !conditions.is_empty() {
            sql.push_str(&format!(" WHERE {}", conditions.join(" AND ")));
        }
        if !order.is_empty() {
            sql.push_str(&format!(" ORDER BY {}", order.join(", ")));
        }
        let size = size.clamp(1, 200) as usize;
        sql.push_str(&format!(" LIMIT {} OFFSET {offset}", size + 1));
        let result: Vec<mysql_async::Row> = client
            .exec(sql, Params::Positional(params))
            .await
            .map_err(|_| READ)?;
        let more = result.len() > size;
        let rows = result
            .iter()
            .take(size)
            .map(|row| {
                (0..info.len())
                    .map(|index| {
                        let value: Option<String> =
                            row.get_opt(index).ok_or(READ)?.map_err(|_| READ)?;
                        Ok(value.map(|text| match text.char_indices().nth(256) {
                            Some((end, _)) => {
                                truncated = true;
                                format!("{}…", &text[..end])
                            }
                            None => text,
                        }))
                    })
                    .collect::<Result<Vec<_>, &'static str>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        let info: Vec<_> = info.into_iter().map(|(column, _)| column).collect();
        Ok(Page {
            total: (!more && (offset == 0 || !rows.is_empty()))
                .then_some(u64::from(offset) + rows.len() as u64),
            more,
            rows: Rows {
                more_columns: false,
                columns: info.iter().map(|column| column.name.clone()).collect(),
                info: Vec::new(),
                rows,
                truncated,
                elapsed_ms: start.elapsed().as_millis() as u64,
            },
            info,
            fields: Vec::new(),
            postgres_writes: None,
            search_documents: None,
            mongo_fingerprints: Vec::new(),
            mongo_collection: None,
            snapshots: Vec::new(),
        })
    })
    .await
}
