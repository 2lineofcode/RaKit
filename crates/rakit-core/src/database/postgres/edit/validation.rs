//! Check inputs and row identity against the table locked for this edit.

use super::{CONFLICT, ERROR, Stamp, access::ColumnAccess};
use crate::database::sqlite::edit::{Input, Row, Value};

const TOO_LONG: &str = "This value is too long to edit here.";

pub(super) fn editable(row: &Row, inputs: &[(String, Input)]) -> Result<(), &'static str> {
    if inputs
        .iter()
        .any(|(name, _)| matches!(row.value(name), Some(Value::Blob(_))))
    {
        return Err(TOO_LONG);
    }
    Ok(())
}

pub(super) struct Assignment<'a> {
    pub column: &'a ColumnAccess,
    pub value: Option<&'a str>,
}

pub(super) fn assignments<'a>(
    columns: &'a [ColumnAccess],
    inputs: &'a [(String, Input)],
    allowed: impl Fn(&ColumnAccess) -> bool,
) -> Result<Vec<Assignment<'a>>, &'static str> {
    if inputs.len() > 128 {
        return Err(ERROR);
    }
    inputs
        .iter()
        .map(|(name, input)| {
            let value = match input {
                Input::Null => None,
                Input::Text(text) if text.len() <= 64 * 1024 && !text.contains('\0') => {
                    Some(text.as_str())
                }
                Input::Text(_) => {
                    return Err("Enter a value of at most 64 KiB without NUL characters.");
                }
            };
            let column = columns
                .iter()
                .find(|column| column.field.name == *name && allowed(column))
                .ok_or("This column can no longer be edited.")?;
            Ok(Assignment { column, value })
        })
        .collect()
}

pub(super) fn stamp<'a>(
    row: &'a Row,
    oid: u32,
    columns: &[ColumnAccess],
) -> Result<&'a Stamp, &'static str> {
    let stamp = row
        .postgres
        .as_ref()
        .filter(|stamp| stamp.oid == oid)
        .ok_or(CONFLICT)?;
    // SELECT order can differ from the table's column order.
    let mut keys = columns.iter().filter(|column| column.field.primary_key);
    if keys.clone().count() != row.key.len()
        || !keys.all(|column| row.key.iter().any(|(name, _)| *name == column.field.name))
    {
        return Err(CONFLICT);
    }
    Ok(stamp)
}
