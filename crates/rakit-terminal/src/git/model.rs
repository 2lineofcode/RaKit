use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscardFile {
    pub path: String,
    pub group: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub path: String,
    pub group: String,
    pub status: String,
    #[serde(skip)]
    pub original: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Snapshot {
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Summary {
    pub branch: String,
    pub files: usize,
    pub lines: Option<LineCounts>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct LineCounts {
    pub added: u64,
    pub removed: u64,
}
