//! MongoDB filter validation adapted from RaKit.

use mongodb::bson::{Bson, Document};

const MAX_BYTES: usize = 4096;
const MAX_DEPTH: u8 = 12;
const MAX_ARRAY_ITEMS: usize = 64;
const INVALID_JSON: &str = "Enter a valid JSON object for the document filter.";
const INVALID_CONDITION: &str =
    "The document filter contains an invalid field, operator, or value.";
const FILTER_LIMIT: &str = "The document filter exceeds the nesting or array limit.";

#[derive(Default)]
pub(in crate::database) struct DocumentFilter(Document);

impl DocumentFilter {
    pub(in crate::database) fn parse(text: &str) -> Result<Self, &'static str> {
        if text.len() > MAX_BYTES {
            return Err("Document filters must be at most 4096 bytes.");
        }
        let json = serde_json::from_str::<serde_json::Value>(text).map_err(|_| INVALID_JSON)?;
        let Bson::Document(document) = Bson::try_from(json).map_err(|_| INVALID_CONDITION)? else {
            return Err(INVALID_JSON);
        };
        predicate(&document, 0)?;
        Ok(Self(document))
    }

    pub(super) fn into_document(self) -> Document {
        self.0
    }
}

pub(super) fn field_path(key: &str) -> bool {
    !key.chars().any(char::is_control)
        && key
            .split('.')
            .all(|part| !part.is_empty() && !part.starts_with('$'))
}

fn check_array(items: &[Bson]) -> Result<(), &'static str> {
    if items.len() > MAX_ARRAY_ITEMS {
        return Err(FILTER_LIMIT);
    }
    Ok(())
}

fn predicate(document: &Document, depth: u8) -> Result<(), &'static str> {
    if depth >= MAX_DEPTH {
        return Err(FILTER_LIMIT);
    }
    for (key, value) in document {
        match (key.as_str(), value) {
            ("$and" | "$or" | "$nor", Bson::Array(clauses)) if !clauses.is_empty() => {
                check_array(clauses)?;
                for clause in clauses {
                    let Bson::Document(clause) = clause else {
                        return Err(INVALID_CONDITION);
                    };
                    predicate(clause, depth + 1)?;
                }
            }
            (path, value) if field_path(path) => field_condition(value, depth + 1)?,
            _ => return Err(INVALID_CONDITION),
        }
    }
    Ok(())
}

fn field_condition(value: &Bson, depth: u8) -> Result<(), &'static str> {
    if let Bson::Document(operators) = value {
        if operators.keys().any(|key| key.starts_with('$')) {
            for (key, operand) in operators {
                match (key.as_str(), operand) {
                    ("$eq" | "$ne" | "$gt" | "$gte" | "$lt" | "$lte", value) => {
                        literal(value, depth + 1)?;
                    }
                    ("$in" | "$nin", Bson::Array(_)) => literal(operand, depth + 1)?,
                    ("$exists", Bson::Boolean(_)) => {}
                    _ => return Err(INVALID_CONDITION),
                }
            }
            return Ok(());
        }
    }
    literal(value, depth)
}

fn literal(value: &Bson, depth: u8) -> Result<(), &'static str> {
    if depth >= MAX_DEPTH {
        return Err(FILTER_LIMIT);
    }
    match value {
        Bson::Array(items) => {
            check_array(items)?;
            for item in items {
                literal(item, depth + 1)?;
            }
        }
        Bson::Document(document) => {
            for (key, value) in document {
                if !field_path(key) {
                    return Err(INVALID_CONDITION);
                }
                literal(value, depth + 1)?;
            }
        }
        Bson::Null
        | Bson::Boolean(_)
        | Bson::String(_)
        | Bson::Int32(_)
        | Bson::Int64(_)
        | Bson::Double(_)
        | Bson::Decimal128(_)
        | Bson::ObjectId(_)
        | Bson::DateTime(_)
        | Bson::Binary(_)
        | Bson::Timestamp(_) => {}
        _ => return Err(INVALID_CONDITION),
    }
    Ok(())
}
