//! Redis and Valkey connection and read operations, adapted from RaKit's database/redis.rs.

use super::{Engine, Target, valid_password};
use redis::{
    AsyncConnectionConfig, Client, IntoConnectionInfo, TlsCertificates, aio::MultiplexedConnection,
};
use std::{fmt::Write, time::Duration};
use zeroize::Zeroizing;

const ERROR: &str = "Redis rejected the request. Check the connection and permissions.";
pub(super) const AUTHENTICATION_FAILED: &str = "Redis rejected the credentials.";

pub(super) fn from_url(
    raw: &str,
    engine: Engine,
) -> Result<(Target, Zeroizing<String>), &'static str> {
    const INVALID: &str = "Enter a Redis or Valkey URL with one host and a database number.";
    if raw.len() > 8192 {
        return Err(INVALID);
    }
    let url = url::Url::parse(raw.trim()).map_err(|_| INVALID)?;
    let tls = match url.scheme() {
        "redis" => false,
        "rediss" => true,
        "valkey" if engine == Engine::Valkey => false,
        "valkeys" if engine == Engine::Valkey => true,
        _ => return Err(INVALID),
    };
    if url.fragment().is_some() || url.query().is_some() {
        return Err(INVALID);
    }
    let decode = |value: &str| {
        percent_encoding::percent_decode_str(value)
            .decode_utf8()
            .map(|value| value.into_owned())
            .map_err(|_| INVALID)
    };
    let database = url.path().strip_prefix('/').unwrap_or(url.path());
    let target = Target {
        mongo: None,
        engine,
        host: url
            .host_str()
            .ok_or(INVALID)?
            .trim_matches(['[', ']'])
            .into(),
        port: url.port().unwrap_or(6379),
        database: if database.is_empty() {
            "0".into()
        } else {
            decode(database)?
        },
        username: decode(url.username())?,
        tls,
        ca_pem: None,
    };
    let password = Zeroizing::new(decode(url.password().unwrap_or_default())?);
    if !target.valid_address() || !valid_password(&password) {
        return Err(INVALID);
    }
    Ok((target, password))
}

async fn connect(
    target: &Target,
    password: Option<&[u8]>,
) -> Result<MultiplexedConnection, &'static str> {
    if !target.valid_address() || !target.engine.key_value() {
        return Err("Enter a valid Redis host, port, and database number.");
    }
    target.certificate()?;
    let host = if target.host.contains(':') {
        format!("[{}]", target.host)
    } else {
        target.host.clone()
    };
    let scheme = if target.tls { "rediss" } else { "redis" };
    let url = format!("{scheme}://{host}:{}/{}", target.port, target.database);
    let info = url.into_connection_info().map_err(|_| ERROR)?;
    let mut settings = info.redis_settings().clone().set_skip_set_lib_name();
    if let Some(password) = password.filter(|password| !password.is_empty()) {
        settings = settings
            .set_password(std::str::from_utf8(password).map_err(|_| AUTHENTICATION_FAILED)?);
        if !target.username.is_empty() {
            settings = settings.set_username(&target.username);
        }
    } else if !matches!(target.username.as_str(), "" | "default") {
        return Err("Enter the Redis password.");
    }
    let info = info.set_redis_settings(settings);
    if target.tls {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    }
    let client = if let Some(pem) = &target.ca_pem {
        Client::build_with_tls(
            info,
            TlsCertificates {
                client_tls: None,
                root_cert: Some(pem.as_bytes().to_vec()),
            },
        )
    } else {
        Client::open(info)
    }
    .map_err(|_| ERROR)?;
    let config = AsyncConnectionConfig::new()
        .set_connection_timeout(Some(Duration::from_secs(4)))
        .set_response_timeout(Some(Duration::from_secs(4)));
    client
        .get_multiplexed_async_connection_with_config(&config)
        .await
        .map_err(|error| {
            if error.kind() == redis::ErrorKind::AuthenticationFailed {
                AUTHENTICATION_FAILED
            } else {
                ERROR
            }
        })
}

pub struct Scan {
    pub next: u64,
    pub keys: Vec<Vec<u8>>,
    pub truncated: bool,
}

pub async fn scan(
    target: &Target,
    password: Option<&[u8]>,
    cursor: u64,
    pattern: &str,
) -> Result<Scan, &'static str> {
    if pattern.len() > 4096 || pattern.contains('\0') {
        return Err("Enter a key pattern of at most 4096 bytes without NUL characters.");
    }
    let mut connection = connect(target, password).await?;
    let mut cmd = redis::cmd("SCAN");
    cmd.arg(cursor).arg("COUNT").arg(100);
    if !pattern.is_empty() {
        cmd.arg("MATCH").arg(pattern);
    }
    let (next, mut keys): (u64, Vec<Vec<u8>>) =
        cmd.query_async(&mut connection).await.map_err(|_| ERROR)?;
    let truncated = keys.len() > 512 || keys.iter().any(|key| key.len() > 4096);
    keys.retain(|key| key.len() <= 4096);
    keys.truncate(512);
    Ok(Scan {
        next,
        keys,
        truncated,
    })
}

const SNAPSHOT_BYTES: usize = 256 * 1024;
const SNAPSHOT_ROWS: usize = 256;
pub const MAX_STRING_EDIT_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Collection {
    List,
    Hash,
    Set,
    SortedSet,
    Stream,
}

impl Collection {
    fn kind(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Hash => "hash",
            Self::Set => "set",
            Self::SortedSet => "zset",
            Self::Stream => "stream",
        }
    }

    fn from_kind(kind: &str) -> Option<Self> {
        match kind {
            "list" => Some(Self::List),
            "hash" => Some(Self::Hash),
            "set" => Some(Self::Set),
            "zset" => Some(Self::SortedSet),
            _ => None,
        }
    }

    fn pairs(self) -> bool {
        matches!(self, Self::Hash | Self::SortedSet | Self::Stream)
    }
}

pub struct Detail {
    pub kind: String,
    pub ttl_ms: i64,
    pub lines: Vec<String>,
    pub revision: Option<String>,
    pub string_value: Option<String>,
    pub stream_ids: Vec<String>,
    pub collection_text: Option<(Collection, String)>,
}

pub async fn inspect(
    target: &Target,
    password: Option<&[u8]>,
    key: &[u8],
) -> Result<Detail, &'static str> {
    if key.len() > 4096 {
        return Err(ERROR);
    }
    let mut connection = connect(target, password).await?;
    type Snapshot = (String, i64, String, Vec<Vec<Vec<u8>>>);
    let snapshot: Result<Snapshot, _> = redis::cmd("EVAL")
        .arg(include_str!("redis_inspect.lua"))
        .arg((1, key, SNAPSHOT_BYTES, SNAPSHOT_ROWS))
        .query_async(&mut connection)
        .await;
    if let Ok((kind, expires, revision, rows)) = snapshot
        && !revision.is_empty()
    {
        let ttl_ms = if expires < 0 {
            expires
        } else {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            expires
                .saturating_sub(i64::try_from(now).unwrap_or(i64::MAX))
                .max(0)
        };
        let string_value = if kind == "string" {
            rows.first()
                .and_then(|row| row.first())
                .filter(|value| value.len() <= MAX_STRING_EDIT_BYTES)
                .and_then(|value| std::str::from_utf8(value).ok())
                .map(str::to_owned)
        } else {
            None
        };
        let stream_ids = if kind == "stream" {
            rows.iter()
                .take(100)
                .map(|row| {
                    row.first()
                        .and_then(|id| std::str::from_utf8(id).ok())
                        .unwrap_or_default()
                        .to_owned()
                })
                .collect()
        } else {
            Vec::new()
        };
        let collection_text = Collection::from_kind(&kind).and_then(|collection| {
            let text: Vec<Vec<&str>> = rows
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|value| std::str::from_utf8(value).ok())
                        .collect()
                })
                .collect::<Option<_>>()?;
            let json = if collection.pairs() {
                serde_json::to_string_pretty(&text)
            } else {
                serde_json::to_string_pretty(
                    &text
                        .iter()
                        .filter_map(|row| row.first())
                        .collect::<Vec<_>>(),
                )
            }
            .ok()?;
            Some((collection, json))
        });
        let lines = rows
            .iter()
            .take(100)
            .map(|row| {
                row.iter()
                    .take(65)
                    .map(|value| display(value, 1024))
                    .collect::<Vec<_>>()
                    .join("    ")
            })
            .collect();
        return Ok(Detail {
            kind,
            ttl_ms,
            lines,
            revision: Some(revision),
            string_value,
            stream_ids,
            collection_text,
        });
    }
    let kind: String = redis::cmd("TYPE")
        .arg(key)
        .query_async(&mut connection)
        .await
        .map_err(|_| ERROR)?;
    let ttl_ms: i64 = redis::cmd("PTTL")
        .arg(key)
        .query_async(&mut connection)
        .await
        .map_err(|_| ERROR)?;
    let lines = match kind.as_str() {
        "string" => {
            let value: Vec<u8> = redis::cmd("GETRANGE")
                .arg((key, 0, 4095))
                .query_async(&mut connection)
                .await
                .map_err(|_| ERROR)?;
            vec![display(&value, 4096)]
        }
        "list" => {
            let values: Vec<Vec<u8>> = redis::cmd("LRANGE")
                .arg((key, 0, 99))
                .query_async(&mut connection)
                .await
                .map_err(|_| ERROR)?;
            values
                .into_iter()
                .map(|value| display(&value, 1024))
                .collect()
        }
        "hash" | "set" | "zset" => {
            let command = match kind.as_str() {
                "hash" => "HSCAN",
                "set" => "SSCAN",
                _ => "ZSCAN",
            };
            let (_, values): (u64, Vec<Vec<u8>>) = redis::cmd(command)
                .arg((key, 0, "COUNT", 100))
                .query_async(&mut connection)
                .await
                .map_err(|_| ERROR)?;
            if kind == "set" {
                values
                    .into_iter()
                    .take(100)
                    .map(|value| display(&value, 1024))
                    .collect()
            } else {
                values
                    .chunks_exact(2)
                    .take(100)
                    .map(|pair| {
                        format!("{}    {}", display(&pair[0], 1024), display(&pair[1], 1024))
                    })
                    .collect()
            }
        }
        "stream" => {
            let entries: Vec<(String, Vec<Vec<u8>>)> = redis::cmd("XRANGE")
                .arg((key, "-", "+", "COUNT", 100))
                .query_async(&mut connection)
                .await
                .map_err(|_| ERROR)?;
            entries
                .into_iter()
                .map(|(id, fields)| {
                    let fields = fields
                        .chunks_exact(2)
                        .take(32)
                        .map(|field| {
                            format!("{}: {}", display(&field[0], 128), display(&field[1], 256))
                        })
                        .collect::<Vec<_>>()
                        .join("  ");
                    format!("{id}    {fields}")
                })
                .collect()
        }
        _ => Vec::new(),
    };
    Ok(Detail {
        kind,
        ttl_ms,
        lines,
        revision: None,
        string_value: None,
        stream_ids: Vec::new(),
        collection_text: None,
    })
}

pub enum Change {
    Create {
        value: String,
        ttl_seconds: Option<u32>,
    },
    Replace {
        revision: String,
        value: String,
    },
    Collection {
        kind: Collection,
        revision: Option<String>,
        json: String,
        ttl_seconds: Option<u32>,
    },
    Expiry {
        revision: String,
        ttl_seconds: Option<u32>,
    },
    Append {
        revision: String,
        fields: Vec<(String, String)>,
    },
    DeleteEntry {
        revision: String,
        id: String,
    },
    Delete {
        revision: String,
    },
}

pub async fn change(
    target: &Target,
    password: Option<&[u8]>,
    key: &[u8],
    change: Change,
) -> Result<(), &'static str> {
    if key.len() > 4096 {
        return Err("The key must be at most 4096 bytes.");
    }
    if let Change::Collection {
        kind,
        revision,
        json,
        ttl_seconds,
    } = change
    {
        return change_collection(
            target,
            password,
            key,
            kind,
            revision.as_deref(),
            &json,
            ttl_seconds,
        )
        .await;
    }
    let (mode, revision, value, ttl) = match &change {
        Change::Create { value, ttl_seconds } => (
            "create",
            "",
            value.as_str(),
            ttl_seconds.unwrap_or_default(),
        ),
        Change::Replace { revision, value } => ("replace", revision.as_str(), value.as_str(), 0),
        Change::Collection { .. } => return Err(ERROR),
        Change::Delete { revision } => ("delete", revision.as_str(), "", 0),
        Change::Expiry {
            revision,
            ttl_seconds,
        } => (
            "expiry",
            revision.as_str(),
            "",
            ttl_seconds.unwrap_or_default(),
        ),
        Change::Append { revision, fields } => {
            if fields.is_empty()
                || fields.len() > 32
                || fields.iter().any(|(name, value)| {
                    name.is_empty() || name.len() > 4096 || value.len() > MAX_STRING_EDIT_BYTES
                })
            {
                return Err("Enter up to 32 valid stream fields and values.");
            }
            ("append", revision.as_str(), "", 0)
        }
        Change::DeleteEntry { revision, id } => {
            let valid = id.split_once('-').is_some_and(|(ms, sequence)| {
                ms.parse::<u64>().is_ok() && sequence.parse::<u64>().is_ok()
            });
            if !valid {
                return Err("Enter a valid Redis stream entry ID.");
            }
            ("entry", revision.as_str(), id.as_str(), 0)
        }
    };
    if value.len() > MAX_STRING_EDIT_BYTES || ttl > i32::MAX as u32 {
        return Err("The value or expiration exceeds the Redis editor limit.");
    }
    if mode != "create" && revision.is_empty() {
        return Err("This key changed. Reload it before trying again.");
    }
    let mut connection = connect(target, password).await?;
    let mut command = redis::cmd("EVAL");
    command.arg(include_str!("redis_string_change.lua")).arg((
        1,
        key,
        mode,
        revision,
        value,
        ttl,
        SNAPSHOT_BYTES,
        SNAPSHOT_ROWS,
    ));
    if let Change::Append { fields, .. } = &change {
        for (name, value) in fields {
            command.arg((name, value));
        }
    }
    let outcome = mutation_result(&mut command, &mut connection).await?;
    match outcome.as_str() {
        "ok" => Ok(()),
        "exists" => Err("A key with this name already exists."),
        "stale" => Err("This key changed. Reload it before trying again."),
        "limit" => Err("The value exceeds the Redis editor limit."),
        _ => Err(ERROR),
    }
}

async fn mutation_result(
    command: &mut redis::Cmd,
    connection: &mut MultiplexedConnection,
) -> Result<String, &'static str> {
    command.query_async(connection).await.map_err(|error| {
        if error.is_timeout() || error.is_io_error() {
            "Redis did not confirm the change. Reload the keys before retrying."
        } else {
            ERROR
        }
    })
}

async fn change_collection(
    target: &Target,
    password: Option<&[u8]>,
    key: &[u8],
    kind: Collection,
    revision: Option<&str>,
    json: &str,
    ttl_seconds: Option<u32>,
) -> Result<(), &'static str> {
    const INVALID: &str =
        "Enter a nonempty JSON array of strings or field and value pairs for this collection.";
    if json.len() > SNAPSHOT_BYTES * 6
        || ttl_seconds.is_some_and(|ttl| ttl == 0 || ttl > i32::MAX as u32)
        || revision.is_some_and(str::is_empty)
        || kind == Collection::Stream && revision.is_some()
    {
        return Err(INVALID);
    }
    let items: Vec<String> = if kind.pairs() {
        let rows: Vec<(String, String)> = serde_json::from_str(json).map_err(|_| INVALID)?;
        if rows.len() > SNAPSHOT_ROWS {
            return Err(INVALID);
        }
        let mut seen = std::collections::HashSet::new();
        let mut items = Vec::new();
        if kind == Collection::Stream {
            items.push("*".into());
        }
        for (first, second) in rows {
            if kind != Collection::Stream && !seen.insert(first.clone()) {
                return Err("Each field or member must appear only once.");
            }
            if kind == Collection::SortedSet {
                if !second.parse::<f64>().is_ok_and(f64::is_finite) {
                    return Err("Enter a finite score for each sorted set member.");
                }
                items.extend([second, first]);
            } else {
                items.extend([first, second]);
            }
        }
        items
    } else {
        let items: Vec<String> = serde_json::from_str(json).map_err(|_| INVALID)?;
        if items.len() > SNAPSHOT_ROWS {
            return Err(INVALID);
        }
        if kind == Collection::Set
            && items.iter().collect::<std::collections::HashSet<_>>().len() != items.len()
        {
            return Err("Each field or member must appear only once.");
        }
        items
    };
    if items.is_empty()
        || kind == Collection::Stream && items.len() == 1
        || items.iter().map(String::len).sum::<usize>() > SNAPSHOT_BYTES
    {
        return Err(INVALID);
    }
    let mut connection = connect(target, password).await?;
    let mut scratch = key.to_vec();
    scratch.extend_from_slice(format!(":__rakit_tmp:{}", uuid::Uuid::new_v4()).as_bytes());
    let (mode, expected, ttl) = if let Some(revision) = revision {
        ("replace", revision, -2)
    } else {
        ("create", "", ttl_seconds.map_or(-1, i64::from))
    };
    let mut command = redis::cmd("EVAL");
    command
        .arg(include_str!("redis_collection_change.lua"))
        .arg((
            2,
            key,
            scratch,
            mode,
            expected,
            kind.kind(),
            ttl,
            SNAPSHOT_BYTES,
            SNAPSHOT_ROWS,
        ))
        .arg(items);
    match mutation_result(&mut command, &mut connection)
        .await?
        .as_str()
    {
        "ok" => Ok(()),
        "exists" => Err("A key with this name already exists."),
        "stale" => Err("This key changed. Reload it before trying again."),
        "limit" => Err("The value exceeds the Redis editor limit."),
        _ => Err(ERROR),
    }
}

pub fn display(value: &[u8], limit: usize) -> String {
    if let Ok(text) = std::str::from_utf8(value) {
        return match text.char_indices().nth(limit) {
            Some((end, _)) => format!("{}…", &text[..end]),
            None => text.to_owned(),
        };
    }
    let mut text = String::from("0x");
    for byte in value.iter().take(limit / 2) {
        let _ = write!(text, "{byte:02x}");
    }
    if value.len() > limit / 2 {
        text.push('…');
    }
    text
}
