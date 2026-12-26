//! Elasticsearch and OpenSearch HTTP reads adapted from RaKit's database/search.rs.

use super::{Catalog, Engine, Relation, Target};
use crate::database::sqlite::{Column, Filter, Operator, Page, Rows, Sort, Structure};
use reqwest::{Client, Method, RequestBuilder, StatusCode, Url};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const STALE: &str = "This search document changed. Reload it before trying again.";
const UNKNOWN: &str =
    "The search server did not confirm the change. Reload the index before retrying.";
const MAX_SOURCE: usize = 256 * 1024;
const ERROR: &str = "Unable to read the search server response.";
pub(super) const AUTHENTICATION_FAILED: &str = "The search server rejected the credentials.";

fn valid_index(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with(['.', '-', '_', '+'])
        && !name.chars().any(|ch| {
            ch.is_uppercase()
                || ch.is_control()
                || ch.is_whitespace()
                || matches!(
                    ch,
                    '*' | '\\' | '/' | '?' | '"' | '<' | '>' | '|' | ',' | '#' | ':' | '%'
                )
        })
}

pub(super) fn valid_pattern(pattern: &str) -> bool {
    matches!(pattern, "" | "*") || valid_index(pattern.strip_suffix('*').unwrap_or(pattern))
}

pub(super) fn from_url(
    raw: &str,
    engine: Engine,
) -> Result<(Target, Zeroizing<String>), &'static str> {
    const INVALID: &str = "Enter an HTTPS URL with one host and no path or credentials.";
    let raw = raw.trim();
    if raw.len() > 8192 || raw.contains('\\') {
        return Err(INVALID);
    }
    let url = Url::parse(raw).map_err(|_| INVALID)?;
    let authority = raw
        .split_once("://")
        .ok_or(INVALID)?
        .1
        .split('/')
        .next()
        .ok_or(INVALID)?;
    if url.scheme() != "https"
        || url.query().is_some()
        || url.fragment().is_some()
        || authority.contains('@')
        || !matches!(url.path(), "" | "/")
    {
        return Err(INVALID);
    }
    let port = if authority.ends_with(']') {
        None
    } else {
        authority
            .rsplit_once(':')
            .map(|(_, port)| port.parse::<u16>().map_err(|_| INVALID))
            .transpose()?
    };
    let target = Target {
        mongo: None,
        engine,
        host: url
            .host_str()
            .ok_or(INVALID)?
            .trim_matches(['[', ']'])
            .to_owned(),
        port: port.unwrap_or(9200),
        database: String::new(),
        username: String::new(),
        tls: true,
        ca_pem: None,
    };
    if target.port == 0 {
        return Err(INVALID);
    }
    Ok((target, Zeroizing::new(String::new())))
}

struct Session<'a> {
    client: Client,
    url: Url,
    target: &'a Target,
    secret: &'a str,
}

impl<'a> Session<'a> {
    async fn open(target: &'a Target, password: Option<&'a [u8]>) -> Result<Self, &'static str> {
        if !target.engine.search() || !target.valid_address() {
            return Err("Enter a valid HTTPS search endpoint.");
        }
        target.certificate()?;
        let secret = password
            .and_then(|secret| std::str::from_utf8(secret).ok())
            .filter(|secret| !secret.is_empty())
            .ok_or("Enter the search credential.")?;
        if target.engine == Engine::Elasticsearch
            && !secret.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=' | b'-' | b'_')
            })
        {
            return Err("Enter an encoded Elasticsearch API key.");
        }
        let host = if target.host.contains(':') {
            format!("[{}]", target.host)
        } else {
            target.host.clone()
        };
        let url = Url::parse(&format!("https://{host}:{}/", target.port)).map_err(|_| ERROR)?;
        let mut client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(8));
        if let Some(pem) = &target.ca_pem {
            client = client.add_root_certificate(
                reqwest::Certificate::from_pem(pem.as_bytes()).map_err(|_| ERROR)?,
            );
        }
        let session = Self {
            client: client.build().map_err(|_| ERROR)?,
            url,
            target,
            secret,
        };
        if target.engine == Engine::OpenSearch {
            let root: Value = session.get(session.request(Method::GET, &[])?).await?;
            if root
                .pointer("/version/distribution")
                .and_then(Value::as_str)
                != Some("opensearch")
            {
                return Err("This endpoint is not OpenSearch.");
            }
        }
        Ok(session)
    }

    fn request(&self, method: Method, parts: &[&str]) -> Result<RequestBuilder, &'static str> {
        let mut url = self.url.clone();
        {
            let mut segments = url.path_segments_mut().map_err(|_| ERROR)?;
            if !parts.is_empty() {
                segments.pop_if_empty().extend(parts);
            }
        }
        let request = self.client.request(method, url);
        if self.target.engine == Engine::OpenSearch {
            Ok(request.basic_auth(&self.target.username, Some(self.secret)))
        } else {
            let mut header =
                reqwest::header::HeaderValue::from_str(&format!("ApiKey {}", self.secret))
                    .map_err(|_| ERROR)?;
            header.set_sensitive(true);
            Ok(request.header(reqwest::header::AUTHORIZATION, header))
        }
    }

    async fn get<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T, &'static str> {
        let response = request.send().await.map_err(|_| ERROR)?;
        status(&response)?;
        if self.target.engine == Engine::Elasticsearch
            && response
                .headers()
                .get("x-elastic-product")
                .and_then(|value| value.to_str().ok())
                != Some("Elasticsearch")
        {
            return Err("This endpoint is not Elasticsearch.");
        }
        body(response).await
    }

    fn pattern(&self) -> &str {
        if self.target.engine == Engine::OpenSearch && !self.target.database.is_empty() {
            &self.target.database
        } else {
            "*"
        }
    }

    fn includes(&self, index: &str) -> bool {
        valid_index(index)
            && self.pattern().strip_suffix('*').map_or_else(
                || index == self.pattern(),
                |prefix| index.starts_with(prefix),
            )
    }
}

fn status(response: &reqwest::Response) -> Result<(), &'static str> {
    match response.status() {
        StatusCode::UNAUTHORIZED => Err(AUTHENTICATION_FAILED),
        StatusCode::FORBIDDEN => {
            Err("The search server denied the request. Check permissions and index pattern.")
        }
        status if status.is_success() => Ok(()),
        _ => Err(ERROR),
    }
}

async fn body<T: DeserializeOwned>(mut response: reqwest::Response) -> Result<T, &'static str> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| ERROR)? {
        if chunk.len() > 8 * 1024 * 1024 - bytes.len() {
            return Err("The search response exceeds the 8 MiB limit.");
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| ERROR)
}

#[derive(Deserialize)]
struct Resolved {
    indices: Vec<Index>,
}

#[derive(Deserialize)]
struct Index {
    name: String,
    attributes: Vec<String>,
    data_stream: Option<String>,
}

pub(super) async fn catalog(
    target: &Target,
    password: Option<&[u8]>,
) -> Result<Catalog, &'static str> {
    let session = Session::open(target, password).await?;
    let result: Resolved = session
        .get(
            session
                .request(Method::GET, &["_resolve", "index", session.pattern()])?
                .query(&[("expand_wildcards", "open")]),
        )
        .await?;
    let mut relations: Vec<_> = result
        .indices
        .into_iter()
        .filter(|index| {
            session.includes(&index.name)
                && index.attributes.iter().any(|attribute| attribute == "open")
                && !index
                    .attributes
                    .iter()
                    .any(|attribute| matches!(attribute.as_str(), "hidden" | "system"))
                && index.data_stream.is_none()
        })
        .map(|index| Relation {
            schema: String::new(),
            name: index.name,
            view: true,
        })
        .collect();
    relations.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    let truncated = relations.len() > 500;
    relations.truncate(500);
    Ok(Catalog {
        search_path: Vec::new(),
        relations,
        truncated,
    })
}

pub(super) async fn structure(
    target: &Target,
    password: &[u8],
    relation: &Relation,
) -> Result<Structure, &'static str> {
    let session = Session::open(target, Some(password)).await?;
    if !session.includes(&relation.name) {
        return Err(ERROR);
    }
    let mut result: serde_json::Map<String, Value> = session
        .get(session.request(Method::GET, &[&relation.name, "_mapping"])?)
        .await?;
    let mapping = result
        .remove(&relation.name)
        .and_then(|mut value| value.get_mut("mappings").map(Value::take))
        .ok_or(ERROR)?;
    let columns = mapping
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|value| value.iter())
        .take(128)
        .map(|(name, field)| Column {
            name: name.clone(),
            data_type: field
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("object")
                .to_owned(),
            primary_key: false,
            not_null: false,
            default_value: None,
            comment: None,
        })
        .collect();
    let definition = serde_json::to_string_pretty(&mapping).map_err(|_| ERROR)?;
    Ok(Structure {
        truncated: Default::default(),
        definition_truncated: false,
        comment: None,
        definition: definition.chars().take(32768).collect(),
        columns,
        foreign_keys: Vec::new(),
        indexes: Vec::new(),
        triggers: Vec::new(),
    })
}

#[derive(Deserialize)]
struct Search {
    hits: Hits,
    #[serde(default)]
    timed_out: bool,
}

#[derive(Deserialize)]
struct Hits {
    hits: Vec<Hit>,
}

#[derive(Clone, Deserialize)]
struct Hit {
    #[serde(rename = "_index")]
    index: String,
    #[serde(rename = "_id")]
    id: String,
    #[serde(rename = "_source")]
    source: Option<Box<serde_json::value::RawValue>>,
    #[serde(rename = "_seq_no")]
    sequence: Option<u64>,
    #[serde(rename = "_primary_term")]
    term: Option<u64>,
    #[serde(rename = "_routing")]
    routing: Option<String>,
    fields: Option<StoredFields>,
}

#[derive(Clone, Deserialize)]
struct StoredFields {
    #[serde(default, rename = "_routing")]
    routing: Vec<String>,
}

pub struct SearchDocuments {
    pub uuid: String,
    pub rows: Vec<Option<SearchDocument>>,
}

#[derive(Clone)]
pub struct SearchDocument {
    pub id: String,
    pub source: Option<String>,
    index: String,
    sequence: u64,
    term: u64,
    routing: Option<String>,
}

fn valid_id(id: &str) -> bool {
    !id.trim().is_empty()
        && id.len() <= 512
        && !matches!(id, "." | "..")
        && !id
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '/' | '\\' | '%'))
}

fn valid_routing(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
}

async fn index_uuid(session: &Session<'_>, index: &str) -> Result<String, &'static str> {
    let mut settings: serde_json::Map<String, Value> = session
        .get(
            session
                .request(Method::GET, &[index, "_settings", "index.uuid"])?
                .query(&[("flat_settings", "true"), ("expand_wildcards", "none")]),
        )
        .await?;
    if settings.len() != 1 {
        return Err(STALE);
    }
    settings
        .remove(index)
        .and_then(|entry| {
            entry
                .pointer("/settings/index.uuid")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .filter(|uuid| !uuid.is_empty() && uuid.len() <= 64)
        .ok_or(STALE)
}

pub fn parse_search_clause(sql: &str) -> Result<&serde_json::value::RawValue, &'static str> {
    const INVALID: &str = "Enter a JSON object containing a Query DSL clause.";
    let text = sql.trim();
    let text = if text.is_empty() {
        r#"{"match_all":{}}"#
    } else {
        text
    };
    if text.len() > 64 * 1024 || !text.starts_with('{') {
        return Err(INVALID);
    }
    serde_json::from_str(text).map_err(|_| INVALID)
}

pub async fn search_preview(
    target: &Target,
    password: &[u8],
    relation: &Relation,
    offset: u32,
    size: u32,
    sort: Option<&Sort>,
    filters: &[Filter],
    clause: Option<&str>,
) -> Result<Page, &'static str> {
    let start = Instant::now();
    let size = size.clamp(1, 200);
    if offset >= 10_000 {
        return Err("Search pagination is limited to the first 10,000 documents.");
    }
    if sort.is_some() {
        return Err("Sorting by document ID or source is unavailable.");
    }
    let mut ids = Vec::new();
    for filter in filters {
        if filter.column != "_id" || filter.operator != Operator::Equals || filter.value.len() > 512
        {
            return Err("Filter by exact document ID.");
        }
        ids.push(json!({"ids":{"values":[filter.value]}}));
    }
    let limit = (size + 1).min(10_000 - offset);
    let clause = parse_search_clause(clause.unwrap_or_default())?;
    #[derive(Serialize)]
    struct SearchRequest<'a> {
        from: u32,
        size: u32,
        sort: [&'static str; 1],
        track_total_hits: bool,
        seq_no_primary_term: bool,
        stored_fields: [&'static str; 1],
        #[serde(rename = "_source")]
        source: bool,
        timeout: &'static str,
        query: Query<'a>,
    }
    #[derive(Serialize)]
    struct Query<'a> {
        #[serde(rename = "bool")]
        boolean: Boolean<'a>,
    }
    #[derive(Serialize)]
    struct Boolean<'a> {
        must: [&'a serde_json::value::RawValue; 1],
        filter: Vec<Value>,
    }
    let query = serde_json::to_string(&SearchRequest {
        from: offset,
        size: limit,
        sort: ["_doc"],
        track_total_hits: false,
        seq_no_primary_term: true,
        stored_fields: ["_routing"],
        source: true,
        timeout: "5s",
        query: Query {
            boolean: Boolean {
                must: [clause],
                filter: ids,
            },
        },
    })
    .map_err(|_| ERROR)?;
    let session = Session::open(target, Some(password)).await?;
    if !session.includes(&relation.name) {
        return Err(ERROR);
    }
    let uuid = index_uuid(&session, &relation.name).await.ok();
    let response: Search = session
        .get(
            session
                .request(Method::POST, &[&relation.name, "_search"])?
                .query(&[
                    ("allow_partial_search_results", "false"),
                    ("preference", "rakit"),
                ])
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(query),
        )
        .await?;
    if response.timed_out {
        return Err("Query timed out.");
    }
    if response
        .hits
        .hits
        .iter()
        .any(|hit| hit.index != relation.name || hit.id.len() > 512)
    {
        return Err(ERROR);
    }
    let has_extra = response.hits.hits.len() > size as usize;
    let more = has_extra && offset + size < 10_000;
    let search_documents = uuid.map(|uuid| SearchDocuments {
        uuid,
        rows: response
            .hits
            .hits
            .iter()
            .take(size as usize)
            .map(|hit| {
                if !valid_id(&hit.id) {
                    return None;
                }
                let routing = match &hit.fields {
                    Some(fields) if fields.routing.len() > 1 => return None,
                    Some(fields) => fields.routing.first().or(hit.routing.as_ref()).cloned(),
                    None => hit.routing.clone(),
                };
                if routing
                    .as_deref()
                    .is_some_and(|value| !valid_routing(value))
                {
                    return None;
                }
                Some(SearchDocument {
                    id: hit.id.clone(),
                    index: hit.index.clone(),
                    routing,
                    sequence: hit.sequence?,
                    term: hit.term?,
                    source: hit
                        .source
                        .as_ref()
                        .map(|source| source.get())
                        .filter(|source| source.len() <= MAX_SOURCE)
                        .map(str::to_owned),
                })
            })
            .collect(),
    });
    let mut truncated = !more && offset + size >= 10_000;
    let rows: Vec<_> = response
        .hits
        .hits
        .into_iter()
        .take(size as usize)
        .map(|hit| {
            let source = hit.source.map(|source| {
                let text = source.get();
                if let Some((end, _)) = text.char_indices().nth(4096) {
                    truncated = true;
                    format!("{}…", &text[..end])
                } else {
                    text.to_owned()
                }
            });
            vec![Some(hit.id), source]
        })
        .collect();
    Ok(Page {
        total: (!has_extra && rows.len() < limit as usize && (offset == 0 || !rows.is_empty()))
            .then_some(u64::from(offset) + rows.len() as u64),
        more,
        rows: Rows {
            more_columns: false,
            columns: vec!["_id".into(), "_source".into()],
            info: Vec::new(),
            rows,
            truncated,
            elapsed_ms: start.elapsed().as_millis() as u64,
        },
        info: Vec::new(),
        fields: Vec::new(),
        postgres_writes: None,
        search_documents,
        mongo_fingerprints: Vec::new(),
        mongo_collection: None,
        snapshots: Vec::new(),
    })
}

pub enum SearchChange {
    Create {
        id: Option<String>,
        routing: Option<String>,
        source: String,
    },
    Replace {
        document: SearchDocument,
        source: String,
    },
    Delete(SearchDocument),
}

fn source_json(source: &str) -> Result<&serde_json::value::RawValue, &'static str> {
    const INVALID: &str = "Enter a JSON object for the document.";
    if source.len() > MAX_SOURCE || !source.trim_start().starts_with('{') {
        return Err(INVALID);
    }
    serde_json::from_str(source).map_err(|_| INVALID)
}

pub async fn change_document(
    target: &Target,
    password: &[u8],
    index: &str,
    uuid: &str,
    change: SearchChange,
) -> Result<(), &'static str> {
    let session = Session::open(target, Some(password)).await?;
    if !session.includes(index) || index_uuid(&session, index).await? != uuid {
        return Err(STALE);
    }
    let (request, conflict) = match change {
        SearchChange::Create {
            id,
            routing,
            source,
        } => {
            let source = source_json(&source)?;
            if routing
                .as_deref()
                .is_some_and(|value| !valid_routing(value))
            {
                return Err("Enter a valid routing value.");
            }
            let request = match id.as_deref() {
                Some(id) if valid_id(id) => {
                    session.request(Method::PUT, &[index, "_create", id])?
                }
                Some(_) => return Err("Enter a valid document ID."),
                None => session
                    .request(Method::POST, &[index, "_doc"])?
                    .query(&[("op_type", "create")]),
            };
            let request = with_routing(request, routing.as_deref());
            (
                json_request(request, source.get().to_owned()),
                "A document with this ID already exists.",
            )
        }
        SearchChange::Replace { document, source } => {
            let source = source_json(&source)?;
            let request = guarded(&session, Method::POST, index, "_update", &document)?;
            let body = format!(
                r#"{{"script":{{"source":"ctx._source.clear(); ctx._source.putAll(params.source);","params":{{"source":{}}}}}}}"#,
                source.get()
            );
            (json_request(request, body), STALE)
        }
        SearchChange::Delete(document) => (
            guarded(&session, Method::DELETE, index, "_doc", &document)?,
            STALE,
        ),
    };
    let response = request
        .query(&[("refresh", "wait_for"), ("timeout", "5s")])
        .send()
        .await
        .map_err(|error| if error.is_connect() { ERROR } else { UNKNOWN })?;
    match response.status() {
        StatusCode::CONFLICT => return Err(conflict),
        StatusCode::NOT_FOUND => return Err(STALE),
        status if status.is_server_error() => return Err(UNKNOWN),
        _ => status(&response)?,
    }
    #[derive(Deserialize)]
    struct Acknowledgment {
        #[serde(rename = "_index")]
        index: String,
        #[serde(rename = "_shards")]
        shards: Shards,
    }
    #[derive(Deserialize)]
    struct Shards {
        failed: u32,
    }
    let result: Acknowledgment = body(response).await.map_err(|_| UNKNOWN)?;
    if result.index != index || result.shards.failed != 0 {
        return Err(UNKNOWN);
    }
    Ok(())
}

fn guarded(
    session: &Session<'_>,
    method: Method,
    index: &str,
    action: &str,
    document: &SearchDocument,
) -> Result<RequestBuilder, &'static str> {
    if document.index != index || !valid_id(&document.id) {
        return Err(STALE);
    }
    let request = session
        .request(method, &[index, action, &document.id])?
        .query(&[
            ("if_seq_no", document.sequence),
            ("if_primary_term", document.term),
        ]);
    Ok(with_routing(request, document.routing.as_deref()))
}

fn with_routing(request: RequestBuilder, routing: Option<&str>) -> RequestBuilder {
    match routing {
        Some(routing) => request.query(&[("routing", routing)]),
        None => request,
    }
}

fn json_request(request: RequestBuilder, body: String) -> RequestBuilder {
    request
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
}
