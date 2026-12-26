//! Result text formats, ported from RaKit's `gridExport.ts` (3cab6227).

use std::{io::Write, path::Path};

const LIMIT: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Csv,
    Tsv,
    Json,
    Markdown,
}

impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Json => "JSON",
            Self::Markdown => "Markdown",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Csv => Self::Tsv,
            Self::Tsv => Self::Json,
            Self::Json => Self::Markdown,
            Self::Markdown => Self::Csv,
        }
    }

    pub fn file_name(self) -> &'static str {
        match self {
            Self::Csv => "results.csv",
            Self::Tsv => "results.tsv",
            Self::Json => "results.json",
            Self::Markdown => "results.md",
        }
    }
}

/// One row for spreadsheets. NULL is an empty field.
pub fn tsv_row(row: &[Option<String>]) -> String {
    row.iter()
        .map(|value| match value {
            Some(value) if value.contains(['\t', '\r', '\n', '"']) => {
                format!("\"{}\"", value.replace('"', "\"\""))
            }
            Some(value) => value.clone(),
            None => String::new(),
        })
        .collect::<Vec<_>>()
        .join("\t")
}

fn csv_row(row: &[Option<String>]) -> String {
    row.iter()
        .map(|value| match value {
            Some(value) => format!("\"{}\"", value.replace('"', "\"\"")),
            None => String::new(),
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn markdown_row(row: &[Option<String>]) -> String {
    let cells: Vec<_> = row
        .iter()
        .map(|value| {
            let mut escaped = String::new();
            for character in value.as_deref().unwrap_or_default().chars() {
                if "\\`*_{}[]()#+.!~<>|&-".contains(character) {
                    escaped.push('\\');
                }
                escaped.push(character);
            }
            escaped
                .replace("\r\n", "<br>")
                .replace(['\r', '\n'], "<br>")
        })
        .collect();
    format!("| {} |", cells.join(" | "))
}

/// JSON keeps every value as a string so large integers stay exact.
pub fn text(format: Format, columns: &[String], rows: &[&[Option<String>]]) -> String {
    let header: Vec<_> = columns.iter().cloned().map(Some).collect();
    let lines = |row: fn(&[Option<String>]) -> String| {
        std::iter::once(row(&header)).chain(rows.iter().map(move |values| row(values)))
    };
    match format {
        Format::Csv => lines(csv_row).collect::<Vec<_>>().join("\r\n"),
        Format::Tsv => lines(tsv_row).collect::<Vec<_>>().join("\r\n"),
        Format::Markdown => {
            let mut all: Vec<_> = lines(markdown_row).collect();
            all.insert(1, format!("| {} |", vec!["---"; columns.len()].join(" | ")));
            all.join("\n")
        }
        Format::Json => {
            let unique: std::collections::HashSet<_> = columns.iter().collect();
            if unique.len() != columns.len() {
                #[derive(serde::Serialize)]
                struct OrderedRows<'a> {
                    columns: &'a [String],
                    rows: &'a [&'a [Option<String>]],
                }
                return serde_json::to_string_pretty(&OrderedRows { columns, rows })
                    .expect("string and null rows are serializable");
            }
            if rows.is_empty() {
                return "[]".to_owned();
            }
            // Written by hand to keep the column order.
            let quoted = |value: &str| serde_json::Value::from(value).to_string();
            let objects: Vec<_> = rows
                .iter()
                .map(|row| {
                    let fields: Vec<_> = columns
                        .iter()
                        .enumerate()
                        .map(|(index, column)| {
                            let value = row
                                .get(index)
                                .and_then(Option::as_deref)
                                .map_or("null".into(), quoted);
                            format!("    {}: {value}", quoted(column))
                        })
                        .collect();
                    format!("  {{\n{}\n  }}", fields.join(",\n"))
                })
                .collect();
            format!("[\n{}\n]", objects.join(",\n"))
        }
    }
}

pub fn check_size(text: &str) -> Result<(), &'static str> {
    if text.len() > LIMIT {
        return Err("The export exceeds 8 MiB.");
    }
    Ok(())
}

/// Save to a new file; an existing one is never replaced.
pub fn save(path: &Path, text: &str) -> Result<(), &'static str> {
    const FAILED: &str = "Unable to save database results.";
    check_size(text)?;
    let parent = path.parent().filter(|_| path.is_absolute()).ok_or(FAILED)?;
    let mut draft = tempfile::NamedTempFile::new_in(parent).map_err(|_| FAILED)?;
    draft.write_all(text.as_bytes()).map_err(|_| FAILED)?;
    draft.as_file().sync_all().map_err(|_| FAILED)?;
    draft
        .persist_noclobber(path)
        .map_err(|error| match error.error.kind() {
            std::io::ErrorKind::AlreadyExists => {
                "An export file already exists. Choose a new filename."
            }
            _ => FAILED,
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn does_not_replace_an_existing_export() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("results.csv");
        save(&path, "first").unwrap();
        assert!(save(&path, "second").is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "first");
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn keeps_nulls_quotes_and_column_order() {
        let columns = vec!["z".to_owned(), "a".to_owned()];
        let row = [Some("x\"\ty".to_owned()), None];
        let rows: [&[Option<String>]; 1] = [&row];
        assert_eq!(
            text(Format::Csv, &columns, &rows),
            "\"z\",\"a\"\r\n\"x\"\"\ty\","
        );
        assert_eq!(tsv_row(&row), "\"x\"\"\ty\"\t");
        let json = text(Format::Json, &columns, &rows);
        assert!(json.find("\"z\"").unwrap() < json.find("\"a\": null").unwrap());
        assert!(text(Format::Markdown, &columns, &rows).contains("| --- | --- |"));
    }
}
