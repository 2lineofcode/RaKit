//! MongoDB connection parsing and BSON previews adapted from RaKit's database/mongo.rs.

mod filter;
mod write;
pub use write::{MongoChange, MongoReference, change_mongo_document, new_mongo_document_id};

use super::{Catalog, Engine, Relation, Target, valid_password};
use crate::database::sqlite::{Page, Rows};
use mongodb::{
    Client, Database,
    bson::{Bson, Document, doc, raw::RawDocumentBuf},
    error::{Error, ErrorKind},
    options::{
        ClientOptions, ConnectionString, Credential, HostInfo, ServerAddress, Tls, TlsOptions,
    },
    results::CollectionType,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const INVALID: &str = "Enter a valid MongoDB connection string.";
const READ: &str = "Unable to read MongoDB documents. Check the connection and permissions.";
pub(super) const AUTHENTICATION_FAILED: &str = "MongoDB authentication failed.";
const PORT: u16 = 27017;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MongoSettings {
    pub auth_source: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub srv: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replica_set: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub direct_connection: bool,
}

impl Default for MongoSettings {
    fn default() -> Self {
        Self {
            auth_source: "admin".into(),
            srv: false,
            app_name: None,
            replica_set: None,
            direct_connection: false,
        }
    }
}

fn is_false(value: &bool) -> bool {
    !value
}

pub(super) fn database_name(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() < 64
        && !value
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || "/\\.\"$*<>:|?".contains(ch))
}

fn valid_srv_host(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    host.parse::<std::net::IpAddr>().is_err()
        && host.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

pub(super) fn valid_address(target: &Target) -> bool {
    let Some(options) = &target.mongo else {
        return false;
    };
    let valid_text = |text: &str| {
        !text.trim().is_empty() && text.len() <= 128 && !text.chars().any(char::is_control)
    };
    target.ca_pem.is_none()
        && (!options.srv
            || target.tls
                && !options.direct_connection
                && target.port == PORT
                && valid_srv_host(&target.host))
        && (options.srv && options.auth_source.is_empty() || database_name(&options.auth_source))
        && options.app_name.as_deref().is_none_or(valid_text)
        && options.replica_set.as_deref().is_none_or(valid_text)
}

pub(super) fn from_url(raw: &str) -> Result<(Target, Zeroizing<String>), &'static str> {
    let raw = raw.trim();
    if raw.len() > 4096 || raw.chars().any(char::is_control) {
        return Err(INVALID);
    }
    let (scheme, rest) = raw.split_once("://").ok_or(INVALID)?;
    let (address, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut seen = HashSet::new();
    for option in query.split('&').filter(|_| !query.is_empty()) {
        let (key, _) = option.split_once('=').ok_or(INVALID)?;
        let key = key.to_ascii_lowercase();
        if !matches!(
            key.as_str(),
            "authsource"
                | "appname"
                | "tls"
                | "replicaset"
                | "retrywrites"
                | "w"
                | "directconnection"
                | "ssl"
        ) || !seen.insert(if key == "ssl" { "tls".to_owned() } else { key })
        {
            return Err(
                "This MongoDB connection string contains an unsupported or duplicate option.",
            );
        }
    }
    let has_credentials = address.contains('@');
    let placeholder =
        (!has_credentials).then(|| Zeroizing::new(format!("{scheme}://rakit@{rest}")));
    let config = ConnectionString::parse(placeholder.as_deref().map_or(raw, String::as_str))
        .map_err(|_| INVALID)?;
    let (host, port, srv) = match config.host_info {
        HostInfo::DnsRecord(host) if valid_srv_host(&host) => {
            (host.to_ascii_lowercase(), PORT, true)
        }
        HostInfo::HostIdentifiers(hosts) => match hosts.as_slice() {
            [ServerAddress::Tcp { host, port }] => {
                (host.to_ascii_lowercase(), port.unwrap_or(PORT), false)
            }
            _ => return Err("Use a single MongoDB host or an SRV connection string."),
        },
        _ => return Err(INVALID),
    };
    let database = config.default_database.unwrap_or_default();
    let credential = config.credential.ok_or(INVALID)?;
    let auth_source = credential.source.unwrap_or_else(|| {
        if srv {
            String::new()
        } else if database.is_empty() {
            "admin".into()
        } else {
            database.clone()
        }
    });
    let username = credential
        .username
        .filter(|user| has_credentials && !matches!(user.as_str(), "<db_username>" | "<username>"))
        .unwrap_or_default();
    let password = Zeroizing::new(
        credential
            .password
            .filter(|password| {
                !username.is_empty() && !matches!(password.as_str(), "<db_password>" | "<password>")
            })
            .unwrap_or_default(),
    );
    let target = Target {
        engine: Engine::MongoDB,
        mongo: Some(MongoSettings {
            auth_source,
            srv,
            app_name: config.app_name,
            replica_set: config.replica_set,
            direct_connection: config.direct_connection.unwrap_or_default(),
        }),
        host,
        port,
        database,
        username,
        ca_pem: None,
        tls: matches!(config.tls, Some(Tls::Enabled(_))) || srv && config.tls.is_none(),
    };
    if !valid_address(&target)
        || !valid_password(&password)
        || !target.database.is_empty() && !database_name(&target.database)
    {
        return Err(INVALID);
    }
    Ok((target, password))
}

fn connection_error(error: Error) -> &'static str {
    match error.kind.as_ref() {
        ErrorKind::Authentication { .. } => AUTHENTICATION_FAILED,
        ErrorKind::Command(command) if command.code == 18 => AUTHENTICATION_FAILED,
        _ => READ,
    }
}

async fn use_database<T>(
    target: &Target,
    password: Option<&[u8]>,
    work: impl AsyncFnOnce(Database) -> Result<T, Error>,
) -> Result<T, &'static str> {
    if target.engine != Engine::MongoDB || !target.valid_address() {
        return Err(INVALID);
    }
    let options = target.mongo.as_ref().ok_or(INVALID)?;
    let password = password
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .ok_or("Enter the MongoDB password.")?;
    let mut config = ConnectionString::default();
    config.host_info = if options.srv {
        HostInfo::DnsRecord(target.host.clone())
    } else {
        HostInfo::HostIdentifiers(vec![ServerAddress::Tcp {
            host: target.host.clone(),
            port: Some(target.port),
        }])
    };
    config.default_database = Some(target.database.clone());
    config.credential = Some(
        Credential::builder()
            .username(target.username.clone())
            .password(password.to_owned())
            .source((!options.auth_source.is_empty()).then(|| options.auth_source.clone()))
            .build(),
    );
    config.app_name.clone_from(&options.app_name);
    config.replica_set.clone_from(&options.replica_set);
    config.direct_connection = options.direct_connection.then_some(true);
    config.tls = Some(if target.tls {
        Tls::Enabled(TlsOptions::default())
    } else {
        Tls::Disabled
    });
    config.connect_timeout = Some(Duration::from_secs(4));
    config.server_selection_timeout = Some(Duration::from_secs(4));
    config.max_pool_size = Some(1);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let expired = "MongoDB request timed out.";
    let options = tokio::time::timeout_at(deadline, ClientOptions::parse(config))
        .await
        .map_err(|_| expired)?
        .map_err(connection_error)?;
    let client = Client::with_options(options).map_err(connection_error)?;
    let result = tokio::time::timeout_at(deadline, work(client.database(&target.database))).await;
    let _ = tokio::time::timeout(Duration::from_millis(250), async {
        client.shutdown().immediate(true).await;
    })
    .await;
    result.map_err(|_| expired)?.map_err(connection_error)
}

pub(super) async fn catalog(
    target: &Target,
    password: Option<&[u8]>,
) -> Result<Catalog, &'static str> {
    use_database(target, password, async |db| {
        let mut cursor = db
            .list_collections()
            .filter(doc! {"name": {"$not": {"$regex": "^system[.]"}}})
            .batch_size(64)
            .await?;
        let mut relations = Vec::new();
        while cursor.advance().await? {
            let entry = cursor.deserialize_current()?;
            if valid_collection(&entry.name) {
                relations.push(Relation {
                    schema: target.database.clone(),
                    name: entry.name,
                    view: entry.collection_type == CollectionType::View,
                });
                if relations.len() > 500 {
                    break;
                }
            }
        }
        relations.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        let truncated = relations.len() > 500;
        relations.truncate(500);
        Ok(Catalog {
            search_path: Vec::new(),
            relations,
            truncated,
        })
    })
    .await
}

fn valid_collection(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 255
        && !name.starts_with("system.")
        && !name.chars().any(char::is_control)
}

#[derive(Clone)]
pub struct MongoQuery {
    filter: Document,
    sort: Document,
    custom_sort: bool,
}

impl Default for MongoQuery {
    fn default() -> Self {
        Self {
            filter: doc! {},
            sort: doc! {"_id": 1},
            custom_sort: false,
        }
    }
}

impl MongoQuery {
    pub fn parse(filter: &str, field: &str, descending: bool) -> Result<Self, &'static str> {
        let mut query = Self::default();
        if !filter.trim().is_empty() {
            query.filter = filter::DocumentFilter::parse(filter)?.into_document();
        }
        let field = field.trim();
        if !field.is_empty() {
            if field.len() > 255 || !filter::field_path(field) {
                return Err("Enter a valid MongoDB sort field (up to 255 bytes).");
            }
            query.custom_sort = true;
            query.sort = doc! {field: if descending { -1 } else { 1 }};
            if field != "_id" {
                query.sort.insert("_id", 1);
            }
        }
        Ok(query)
    }
}

async fn find(
    db: &Database,
    name: &str,
    offset: u32,
    limit: u32,
    query: MongoQuery,
) -> Result<mongodb::Cursor<RawDocumentBuf>, Error> {
    let collection = db.collection::<RawDocumentBuf>(name);
    let request = collection
        .find(query.filter)
        .sort(query.sort)
        .skip(u64::from(offset))
        .limit(i64::from(limit))
        .batch_size(2)
        .max_time(Duration::from_secs(4));
    if query.custom_sort {
        request.allow_disk_use(false).await
    } else {
        request.await
    }
}

fn fingerprint(raw: &RawDocumentBuf) -> String {
    format!("{:x}", Sha256::digest(raw.as_bytes()))
}

pub async fn mongo_detail(
    target: &Target,
    password: &[u8],
    relation: &Relation,
    offset: u32,
    expected: &str,
    query: MongoQuery,
) -> Result<String, &'static str> {
    if offset >= 10_000
        || relation.schema != target.database
        || !valid_collection(&relation.name)
        || expected.len() != 64
        || !expected.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("Invalid MongoDB document reference.");
    }
    let raw = use_database(target, Some(password), async |db| {
        let mut cursor = find(&db, &relation.name, offset, 1, query).await?;
        if cursor.advance().await? {
            cursor.deserialize_current().map(Some)
        } else {
            Ok(None)
        }
    })
    .await?
    .filter(|raw| raw.as_bytes().len() <= 256 * 1024 && fingerprint(raw) == expected)
    .ok_or("This document changed or moved. Reload it before trying again.")?;
    let json = canonical(raw).map_err(connection_error)?;
    let pretty = format!("{json:#}");
    let text = if pretty.len() <= 1024 * 1024 {
        pretty
    } else {
        json.to_string()
    };
    if text.len() > 1024 * 1024 {
        return Err("Document exceeds the detail size limit.");
    }
    Ok(text)
}

fn canonical(raw: RawDocumentBuf) -> Result<serde_json::Value, Error> {
    Ok(Bson::Document(Document::try_from(raw)?).into_canonical_extjson())
}

pub async fn mongo_preview(
    target: &Target,
    password: &[u8],
    relation: &Relation,
    offset: u32,
    size: u32,
    query: MongoQuery,
) -> Result<Page, &'static str> {
    if offset >= 10_000 || relation.schema != target.database || !valid_collection(&relation.name) {
        return Err("This MongoDB document page is unavailable.");
    }
    let start = Instant::now();
    let size = size.clamp(1, 20);
    let limit = (size + 1).min(10_000 - offset);
    let (rows, fingerprints, more, truncated, collection) =
        use_database(target, Some(password), async |db| {
            let collection = if relation.view {
                None
            } else {
                write::collection_id(&db, &relation.name)
                    .await
                    .ok()
                    .flatten()
            };
            let mut cursor = find(&db, &relation.name, offset, limit, query).await?;
            let mut rows = Vec::new();
            let mut fingerprints = Vec::new();
            let mut more = false;
            let mut truncated = false;
            while cursor.advance().await? {
                if rows.len() == size as usize {
                    more = true;
                    break;
                }
                let raw = cursor.deserialize_current()?;
                fingerprints.push((raw.as_bytes().len() <= 256 * 1024).then(|| fingerprint(&raw)));
                if raw.as_bytes().len() > 64 * 1024 {
                    truncated = true;
                    rows.push(vec![Some("Document exceeds the preview limit".to_owned())]);
                    continue;
                }
                let canonical = canonical(raw)?.to_string();
                let preview = match canonical.char_indices().nth(4096) {
                    Some((end, _)) => {
                        truncated = true;
                        format!("{}…", &canonical[..end])
                    }
                    None => canonical,
                };
                rows.push(vec![Some(preview)]);
            }
            Ok((rows, fingerprints, more, truncated, collection))
        })
        .await?;
    let total = (!more && rows.len() < limit as usize && (offset == 0 || !rows.is_empty()))
        .then_some(u64::from(offset) + rows.len() as u64);
    Ok(Page {
        rows: Rows {
            more_columns: false,
            columns: vec!["Document".into()],
            info: Vec::new(),
            rows,
            truncated,
            elapsed_ms: start.elapsed().as_millis() as u64,
        },
        more,
        total,
        info: Vec::new(),
        fields: Vec::new(),
        postgres_writes: None,
        search_documents: None,
        mongo_fingerprints: fingerprints,
        mongo_collection: collection,
        snapshots: Vec::new(),
    })
}
