//! Native view state, separate from the legacy terminal workspace format.

use rakit_core::DataDir;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::PathBuf,
};

const FILE: &str = "native-workspace-state.json";
const LIMIT: u64 = 128 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct State {
    pub page: Page,
    pub explorer: bool,
    pub explorer_width: Option<f32>,
    pub tab_rail_width: Option<f32>,
    pub explorer_tree: Option<Explorer>,
    pub monitor_sort: Option<(usize, bool)>,
    pub directories: BTreeMap<u32, PathBuf>,
    pub remote_directories: BTreeMap<u32, (String, PathBuf)>,
    pub notes: Option<Notes>,
    pub database: Option<Database>,
    pub network_tab: usize,
    pub ssh_tab: usize,
    pub ssh_host: Option<i64>,
    pub sftp: Option<Sftp>,
    pub previews: BTreeMap<u32, Preview>,
    pub git: Option<Git>,
    pub settings: Option<Settings>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Page {
    #[default]
    Terminal,
    Notes,
    Database,
    Network,
    Ssh,
    Monitor,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Explorer {
    pub root: String,
    pub expanded: Vec<String>,
    pub selected: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Sftp {
    pub local: Option<PathBuf>,
    pub left_remote: bool,
    pub ratio: f32,
    pub queue_open: bool,
    pub hidden: [bool; 2],
    pub sort: [u8; 2],
    pub descending: [bool; 2],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) enum Anchor {
    #[default]
    Root,
    Terminal(u32),
    File(u32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) enum Side {
    Left,
    #[default]
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Dock {
    pub id: u32,
    pub at: Anchor,
    pub side: Side,
    pub focused: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Preview {
    #[serde(default)]
    pub dock: Dock,
    #[serde(default)]
    pub files: Vec<(String, String, bool)>,
    #[serde(default)]
    pub peers: Vec<Preview>,
    pub root: String,
    pub path: String,
    pub hidden: bool,
    pub expanded: bool,
    pub rendered: bool,
    pub actual_size: bool,
    pub share: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Git {
    pub open: bool,
    pub tab: usize,
    pub tree: bool,
    pub widths: [Option<f32>; 5],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Settings {
    pub open: bool,
    pub destination: String,
    pub tab: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Notes {
    pub note: Option<i64>,
    pub cursor: usize,
    pub sidebar: bool,
    pub width: f32,
    pub reading: bool,
    pub live: bool,
    pub expanded: Vec<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Database {
    pub width: Option<f32>,
    pub explorer_hidden: bool,
    pub collapsed: Vec<i64>,
    pub tabs: Vec<DatabaseTab>,
    pub active: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct DatabaseTab {
    pub profile: i64,
    pub content: DatabaseContent,
    #[serde(default)]
    pub table: Option<Table>,
    #[serde(default)]
    pub diagram: Option<Diagram>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Table {
    pub section: usize,
    pub size: u32,
    pub offset: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Diagram {
    pub zoom: f32,
    pub pan: (f32, f32),
    pub selected: Option<String>,
    pub expanded: Option<String>,
    pub positions: BTreeMap<String, (f32, f32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum DatabaseContent {
    Query,
    File {
        owner: i64,
        link: Option<String>,
        id: i64,
    },
    Table {
        name: String,
        properties: bool,
        diagram: bool,
    },
    Diagram,
}

pub(crate) fn load(data: &DataDir) -> State {
    let mut state: State = data
        .read_small(FILE, LIMIT)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    state
        .directories
        .retain(|_, path| path.is_absolute() && path.is_dir());
    state
}

pub(crate) fn save(data: &DataDir, state: &State) -> io::Result<()> {
    let json = serde_json::to_vec(state)?;
    if json.len() as u64 > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut file = tempfile::NamedTempFile::new_in(data.root())?;
    file.write_all(&json)?;
    file.persist(data.root().join(FILE))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::LayoutStore;

    #[test]
    fn legacy_preview_defaults_to_one_right_hand_pane() {
        let old = r#"{"previews":{"4":{"root":"/tmp","path":"/tmp/a","hidden":false,"expanded":false,"rendered":true,"actual_size":false,"share":0.37}}}"#;
        let mut state: State = serde_json::from_str(old).unwrap();
        let preview = state.previews.get_mut(&4).unwrap();
        assert_eq!(preview.dock, Dock::default());
        assert!(state.remote_directories.is_empty());
        assert_eq!(preview.share, 0.37);
        assert!(preview.peers.is_empty() && preview.files.is_empty());
        let mut second = preview.clone();
        second.dock = Dock {
            id: 1,
            at: Anchor::File(0),
            side: Side::Down,
            focused: true,
        };
        second.path = "/tmp/b".into();
        preview.peers.push(second);
        let json = serde_json::to_vec(&state).unwrap();
        assert_eq!(serde_json::from_slice::<State>(&json).unwrap(), state);
    }

    #[test]
    fn writer_flushes_the_latest_native_view_state_without_replacing_legacy_layout() {
        let profile = tempfile::tempdir().unwrap();
        let data = DataDir::new(profile.path(), Some(profile.path())).unwrap();
        let legacy = rakit_core::layout::Workspace::default();
        rakit_core::layout::save(&data, &legacy).unwrap();
        let store = LayoutStore::start(data.clone()).unwrap();
        store.save_ui(State {
            page: Page::Network,
            ..State::default()
        });
        let saved = State {
            page: Page::Notes,
            explorer: true,
            directories: [(2, profile.path().to_owned())].into(),
            remote_directories: [(3, ("user@server".into(), "/srv".into()))].into(),
            notes: Some(Notes {
                note: Some(7),
                cursor: 12,
                sidebar: false,
                width: 250.,
                reading: true,
                live: false,
                expanded: vec![1, 2],
            }),
            database: Some(Database {
                tabs: vec![DatabaseTab {
                    profile: 3,
                    content: DatabaseContent::Query,
                    table: None,
                    diagram: None,
                }],
                active: Some(0),
                ..Database::default()
            }),
            network_tab: 2,
            ssh_tab: 1,
            ..State::default()
        };
        store.save_ui(saved.clone());
        store.finish();

        assert_eq!(load(&data), saved);
        assert!(
            rakit_core::layout::load(&data)
                .unwrap()
                .unwrap()
                .tabs
                .is_empty()
        );
        std::fs::write(profile.path().join(FILE), "{").unwrap();
        assert_eq!(load(&data), State::default());
    }
}
