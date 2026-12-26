//! MongoDB document writes adapted from RaKit's guarded BSON mutations.

use super::{MongoQuery, find, fingerprint, use_database, valid_collection};
use crate::database::postgres::{Relation, Target};
const DETAIL_BSON_BYTES: usize = 256 * 1024;
const DETAIL_JSON_BYTES: usize = 1024 * 1024;
const DOCUMENT_CHANGED: &str =
    "This document changed or moved. Reload the document list and try again.";
const UNKNOWN_OUTCOME: &str =
    "MongoDB did not confirm the change. Reload the collection before retrying.";
const SERVER_DEADLINE: std::time::Duration = std::time::Duration::from_secs(4);
use mongodb::{
    Database,
    bson::{self, Binary, Bson, Document, doc, oid::ObjectId, spec::BinarySubtype},
    error::{Error, ErrorKind},
    results::CollectionType,
};
use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Number, Value};
use std::fmt;
use uuid::Uuid;

const INVALID_JSON: &str = "Enter a valid Extended JSON document with unique field names.";
const UNSUPPORTED_DOCUMENT: &str =
    "This MongoDB document contains fields or BSON types that RaKit cannot write safely.";
const DOCUMENT_LIMIT: &str =
    "MongoDB documents must fit within 256 KiB BSON and the editing limits.";
const COLLECTION_CHANGED: &str =
    "This MongoDB collection changed or is read-only. Reload the document list.";
const WRITE_FAILED: &str =
    "MongoDB could not save the change. Check collection permissions and validation.";
const IMMUTABLE_ID: &str = "The MongoDB document _id cannot be changed.";
// The guarded predicate nests multiple BSON containers per level of user data.
const MAX_DEPTH: usize = 16;
const MAX_VALUES: usize = 2048;
const MAX_FIELD_BYTES: usize = 1024;

#[derive(Clone)]
pub struct MongoReference {
    pub offset: u32,
    pub fingerprint: String,
    pub query: MongoQuery,
}

pub enum MongoChange {
    Insert {
        document: String,
        generated_id: String,
    },
    Replace {
        reference: MongoReference,
        document: String,
    },
    Delete {
        reference: MongoReference,
    },
}

pub fn new_mongo_document_id() -> String {
    ObjectId::new().to_hex()
}

pub(in crate::database) async fn collection_id(
    db: &Database,
    name: &str,
) -> Result<Option<Uuid>, Error> {
    let mut collections = db
        .list_collections()
        .filter(doc! {"name": name})
        .batch_size(1)
        .await?;
    if !collections.advance().await? {
        return Ok(None);
    }
    let spec = collections.deserialize_current()?;
    if spec.name != name
        || spec.collection_type != CollectionType::Collection
        || spec.info.read_only
        || spec.options.capped == Some(true)
    {
        return Ok(None);
    }
    Ok(spec
        .info
        .uuid
        .filter(|id| id.subtype == BinarySubtype::Uuid)
        .and_then(|id| Uuid::from_slice(&id.bytes).ok()))
}

enum Mutation {
    Insert(Document),
    Replace(MongoReference, Document),
    Delete(MongoReference),
}

impl MongoChange {
    fn parse(self) -> Result<Mutation, &'static str> {
        match self {
            Self::Insert {
                document,
                generated_id,
            } => {
                let id = ObjectId::parse_str(generated_id).map_err(|_| INVALID_JSON)?;
                let mut document = parse_document(&document)?;
                if !document.contains_key("_id") {
                    document.insert("_id", id);
                    validate_document(&document)?;
                }
                Ok(Mutation::Insert(document))
            }
            Self::Replace {
                reference,
                document,
            } => Ok(Mutation::Replace(reference, parse_document(&document)?)),
            Self::Delete { reference } => Ok(Mutation::Delete(reference)),
        }
    }
}

pub async fn change_mongo_document(
    target: &Target,
    password: &[u8],
    relation: &Relation,
    expected_collection: Uuid,
    change: MongoChange,
) -> Result<(), &'static str> {
    let collection = &relation.name;
    if relation.view || relation.schema != target.database || !valid_collection(collection) {
        return Err(COLLECTION_CHANGED);
    }
    let change = change.parse()?;
    let mut sent = false;
    let result = use_database(target, Some(password), async |db| {
        if collection_id(&db, collection).await? != Some(expected_collection) {
            return Ok(Err(COLLECTION_CHANGED));
        }
        let edit = match change {
            Mutation::Insert(document) => Ok(doc! {
                "insert": collection, "documents": [document], "bypassEmptyTsReplacement": true,
            }),
            Mutation::Replace(reference, replacement) => {
                let original = load_original(&db, collection, reference).await?;
                original.and_then(|document| replace_command(collection, document, replacement))
            }
            Mutation::Delete(reference) => {
                let original = load_original(&db, collection, reference).await?;
                original.and_then(|document| {
                    Ok(doc! {
                        "delete": collection, "deletes": [{
                            "q": compare_document(document)?,
                            "limit": 1,
                            "collation": {"locale": "simple"},
                        }],
                    })
                })
            }
        };
        let command = match edit {
            Ok(command) => command,
            Err(error) => return Ok(Err(error)),
        };
        sent = true;
        Ok(send_change(&db, expected_collection, command).await)
    })
    .await;
    match result {
        Err(_) if sent => Err(UNKNOWN_OUTCOME),
        other => other?,
    }
}

async fn load_original(
    db: &Database,
    collection: &str,
    reference: MongoReference,
) -> Result<Result<Document, &'static str>, Error> {
    if reference.offset >= 10_000 || reference.fingerprint.len() != 64 {
        return Ok(Err(DOCUMENT_CHANGED));
    }
    let mut cursor = find(db, collection, reference.offset, 1, reference.query).await?;
    let original = if cursor.advance().await? {
        Some(cursor.deserialize_current()?)
    } else {
        None
    };
    Ok(original
        .filter(|raw| {
            raw.as_bytes().len() <= DETAIL_BSON_BYTES && fingerprint(raw) == reference.fingerprint
        })
        .ok_or(DOCUMENT_CHANGED)
        .and_then(|raw| {
            let document = Document::try_from(raw.clone()).map_err(|_| UNSUPPORTED_DOCUMENT)?;
            // The BSON document type cannot represent duplicate keys.
            if bson::to_vec(&document).map_err(|_| UNSUPPORTED_DOCUMENT)? != raw.as_bytes() {
                return Err(UNSUPPORTED_DOCUMENT);
            }
            validate_document(&document)?;
            Ok(document)
        }))
}

fn replace_command(
    collection: &str,
    original: Document,
    mut replacement: Document,
) -> Result<Document, &'static str> {
    let json = Bson::Document(original.clone())
        .into_canonical_extjson()
        .to_string();
    let roundtrip = parse_document(&json).map_err(|_| UNSUPPORTED_DOCUMENT)?;
    // An editor round-trip must not normalize untouched BSON types or bit patterns.
    if bson::to_vec(&roundtrip).map_err(|_| UNSUPPORTED_DOCUMENT)?
        != bson::to_vec(&original).map_err(|_| UNSUPPORTED_DOCUMENT)?
    {
        return Err(UNSUPPORTED_DOCUMENT);
    }
    let id = original.get("_id").ok_or(UNSUPPORTED_DOCUMENT)?;
    if let Some(candidate) = replacement.get("_id") {
        if bson::to_vec(&doc! {"_id": candidate.clone()}).map_err(|_| UNSUPPORTED_DOCUMENT)?
            != bson::to_vec(&doc! {"_id": id.clone()}).map_err(|_| UNSUPPORTED_DOCUMENT)?
        {
            return Err(IMMUTABLE_ID);
        }
    } else {
        replacement.insert("_id", id.clone());
    }
    validate_document(&replacement)?;
    Ok(doc! {
        "update": collection, "updates": [{
            "q": compare_document(original)?,
            "u": replacement, "multi": false, "upsert": false,
            "collation": {"locale": "simple"},
        }],
        "bypassEmptyTsReplacement": true,
    })
}

fn compare_document(expected: Document) -> Result<Document, &'static str> {
    let id = expected.get("_id").ok_or(UNSUPPORTED_DOCUMENT)?.clone();
    let expected = Bson::Document(expected);
    let types = compare_types(&expected, Bson::String("$$ROOT".into()))?;
    // MongoDB uses one query predicate for the atomic check and write. The indexed
    // _id narrows the candidates, and a type check closes cross-numeric BSON equality.
    Ok(doc! {
        "_id": {"$eq": id},
        "$expr": {"$and": [
            {"$eq": ["$$ROOT", {"$literal": expected}]},
            types,
        ]},
    })
}

fn compare_types(value: &Bson, input: Bson) -> Result<Bson, &'static str> {
    let kind = bson_type(value)?;
    if matches!(value, Bson::Decimal128(_) | Bson::Double(_)) {
        // Value comparison alone ignores representational changes such as the Decimal128 scale.
        return Ok(doc! {"$let": {"vars": {"item": input}, "in": {
            "$cond": [
                {"$eq": [{"$type": "$$item"}, kind]},
                {"$eq": [{"$toString": "$$item"}, {"$toString": {"$literal": value.clone()}}]},
                false,
            ]
        }}}
        .into());
    }
    let children = match value {
        Bson::Document(fields) => fields
            .iter()
            .map(|(name, value)| {
                compare_types(
                    value,
                    doc! {"$getField": {"field": {"$literal": name}, "input": "$$item"}}.into(),
                )
            })
            .collect::<Result<Vec<_>, _>>()?,
        Bson::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, value)| {
                compare_types(
                    value,
                    doc! {"$arrayElemAt": ["$$item", index as i32]}.into(),
                )
            })
            .collect::<Result<Vec<_>, _>>()?,
        _ => Vec::new(),
    };
    if children.is_empty() {
        Ok(doc! {"$eq": [{"$type": input}, kind]}.into())
    } else {
        // A concurrent writer may change an object or array into a scalar. Only dereference
        // fields after testing its type, and bind the path once per container.
        Ok(doc! {"$let": {"vars": {"item": input}, "in": {
            "$cond": [{"$eq": [{"$type": "$$item"}, kind]}, {"$and": children}, false]
        }}}
        .into())
    }
}

async fn send_change(db: &Database, uuid: Uuid, mut command: Document) -> Result<(), &'static str> {
    // The UUID closes the race between looking up the namespace and mutating it.
    command.insert(
        "collectionUUID",
        Binary {
            subtype: BinarySubtype::Uuid,
            bytes: uuid.as_bytes().to_vec(),
        },
    );
    let deadline = SERVER_DEADLINE.as_millis() as i32;
    command.insert("maxTimeMS", deadline);
    command.insert("writeConcern", doc! {"w": "majority", "wtimeout": deadline});
    let result = db
        .run_command(command)
        .await
        .map_err(|error| match error.kind.as_ref() {
            ErrorKind::Command(command) => write_error(command.code),
            _ => UNKNOWN_OUTCOME,
        })?;
    if result.contains_key("writeConcernError") {
        return Err(UNKNOWN_OUTCOME);
    }
    if let Ok(errors) = result.get_array("writeErrors") {
        if let Some(error) = errors.first() {
            let code = error
                .as_document()
                .and_then(|error| error.get_i32("code").ok())
                .unwrap_or_default();
            return Err(write_error(code));
        }
    }
    let count = result
        .get_i64("n")
        .or_else(|_| result.get_i32("n").map(i64::from));
    match count {
        Ok(1) => Ok(()),
        Ok(0) => Err(DOCUMENT_CHANGED),
        _ => Err(UNKNOWN_OUTCOME),
    }
}

fn write_error(code: i32) -> &'static str {
    match code {
        13 => "MongoDB denied write access to this collection.",
        26 | 166 | 361 => COLLECTION_CHANGED,
        50 | 91 | 189 | 10107 | 11600 | 11602 => UNKNOWN_OUTCOME,
        66 => IMMUTABLE_ID,
        11000 => "A MongoDB unique index rejected the change. Check _id and other unique fields.",
        121 => "MongoDB rejected the document under the collection validator.",
        _ => WRITE_FAILED,
    }
}

fn parse_document(text: &str) -> Result<Document, &'static str> {
    if text.len() > DETAIL_JSON_BYTES {
        return Err(DOCUMENT_LIMIT);
    }
    let value = serde_json::from_str::<UniqueJson>(text)
        .map_err(|_| INVALID_JSON)?
        .0;
    let Bson::Document(document) = Bson::try_from(value).map_err(|_| INVALID_JSON)? else {
        return Err(INVALID_JSON);
    };
    validate_document(&document)?;
    Ok(document)
}

fn validate_document(document: &Document) -> Result<(), &'static str> {
    fn visit(value: &Bson, depth: usize, remaining: &mut usize) -> Result<(), &'static str> {
        *remaining = remaining.checked_sub(1).ok_or(DOCUMENT_LIMIT)?;
        if depth > MAX_DEPTH {
            return Err(DOCUMENT_LIMIT);
        }
        bson_type(value)?;
        match value {
            Bson::Document(fields) => {
                for (name, value) in fields {
                    if name.starts_with('$') || name.contains('\0') || name.len() > MAX_FIELD_BYTES
                    {
                        return Err(UNSUPPORTED_DOCUMENT);
                    }
                    visit(value, depth + 1, remaining)?;
                }
            }
            Bson::Array(items) => {
                for value in items {
                    visit(value, depth + 1, remaining)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    visit(&Bson::Document(document.clone()), 0, &mut (MAX_VALUES + 1))?;
    if bson::to_vec(document)
        .map_err(|_| UNSUPPORTED_DOCUMENT)?
        .len()
        > DETAIL_BSON_BYTES
    {
        return Err(DOCUMENT_LIMIT);
    }
    Ok(())
}

fn bson_type(value: &Bson) -> Result<&'static str, &'static str> {
    Ok(match value {
        Bson::Document(_) => "object",
        Bson::Array(_) => "array",
        Bson::Null => "null",
        Bson::Boolean(_) => "bool",
        Bson::String(_) => "string",
        Bson::Int32(_) => "int",
        Bson::Int64(_) => "long",
        Bson::Double(_) => "double",
        Bson::Decimal128(_) => "decimal",
        Bson::ObjectId(_) => "objectId",
        Bson::DateTime(_) => "date",
        Bson::Binary(_) => "binData",
        Bson::Timestamp(_) => "timestamp",
        Bson::RegularExpression(_) => "regex",
        Bson::MinKey => "minKey",
        Bson::MaxKey => "maxKey",
        _ => return Err(UNSUPPORTED_DOCUMENT),
    })
}

struct UniqueJson(Value);

impl<'de> Deserialize<'de> for UniqueJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct JsonVisitor;
        impl<'de> Visitor<'de> for JsonVisitor {
            type Value = UniqueJson;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("Extended JSON with unique keys")
            }

            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<UniqueJson, M::Error> {
                let mut result = Map::new();
                while let Some((key, UniqueJson(value))) = map.next_entry::<String, UniqueJson>()? {
                    if result.insert(key, value).is_some() {
                        return Err(de::Error::custom("duplicate key"));
                    }
                }
                if result.len() > 1 && result.keys().any(|key| key.starts_with('$')) {
                    return Err(de::Error::custom("ambiguous Extended JSON wrapper"));
                }
                Ok(UniqueJson(Value::Object(result)))
            }

            fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<UniqueJson, S::Error> {
                let mut values = Vec::new();
                while let Some(UniqueJson(value)) = seq.next_element()? {
                    values.push(value);
                }
                Ok(UniqueJson(Value::Array(values)))
            }

            fn visit_bool<E>(self, value: bool) -> Result<UniqueJson, E> {
                Ok(UniqueJson(Value::Bool(value)))
            }

            fn visit_unit<E>(self) -> Result<UniqueJson, E> {
                Ok(UniqueJson(Value::Null))
            }

            fn visit_str<E>(self, value: &str) -> Result<UniqueJson, E> {
                Ok(UniqueJson(Value::String(value.into())))
            }

            fn visit_i64<E>(self, value: i64) -> Result<UniqueJson, E> {
                Ok(UniqueJson(Value::Number(value.into())))
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<UniqueJson, E> {
                i64::try_from(value)
                    .map(|value| UniqueJson(Value::Number(value.into())))
                    .map_err(|_| E::custom("large integers require an Extended JSON wrapper"))
            }

            fn visit_f64<E: de::Error>(self, value: f64) -> Result<UniqueJson, E> {
                if value.abs() >= (1_u64 << 53) as f64 {
                    return Err(E::custom("large numbers require an Extended JSON wrapper"));
                }
                Number::from_f64(value)
                    .map(|value| UniqueJson(Value::Number(value)))
                    .ok_or_else(|| E::custom("non-finite number"))
            }
        }
        deserializer.deserialize_any(JsonVisitor)
    }
}
