//! Folders the user has worked in, kept in `recent-projects.json` at the profile
//! root. Only paths, branch names, times and the name of a saved workspace are
//! stored, never commands or output.

use crate::DataDir;
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

const FILE: &str = "recent-projects.json";
const FILE_LIMIT: u64 = 256 * 1024;
/// Projects kept, pinned ones included.
pub const LIMIT: usize = 50;
const INVALID: &str = "The recent projects file is invalid.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Milliseconds since the Unix epoch.
    pub opened_at: i64,
    #[serde(default)]
    pub pinned: bool,
    /// The saved workspace that last opened this folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
}

impl Project {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map_or_else(
                || self.path.to_string_lossy(),
                |name| name.to_string_lossy(),
            )
            .into_owned()
    }
}

#[derive(Serialize, Deserialize)]
struct Document {
    version: u32,
    projects: Vec<Project>,
}

fn valid_path(path: &Path) -> bool {
    path.is_absolute()
        && path
            .to_str()
            .is_some_and(|text| text.len() <= 4096 && !text.chars().any(char::is_control))
}

/// The stored list, pinned first and then newest first. A missing file is an
/// empty list; a damaged one is an error, so it is never written over.
pub fn load(data: &DataDir) -> Result<Vec<Project>, &'static str> {
    if !data.root().join(FILE).exists() {
        return Ok(Vec::new());
    }
    let text = data.read_small(FILE, FILE_LIMIT).ok_or(INVALID)?;
    let document: Document = serde_json::from_str(&text).map_err(|_| INVALID)?;
    if document.version != 1 {
        return Err(INVALID);
    }
    let mut projects = document.projects;
    projects.retain(|project| valid_path(&project.path));
    order(&mut projects);
    Ok(projects)
}

pub fn save(data: &DataDir, projects: &[Project]) -> Result<(), &'static str> {
    const FAILED: &str = "Unable to save recent projects.";
    if !data.is_writable() {
        return Err(FAILED);
    }
    let text = serde_json::to_vec(&Document {
        version: 1,
        projects: projects.to_vec(),
    })
    .map_err(|_| FAILED)?;
    if text.len() as u64 > FILE_LIMIT {
        return Err(FAILED);
    }
    std::fs::create_dir_all(data.root()).map_err(|_| FAILED)?;
    let mut file = tempfile::NamedTempFile::new_in(data.root()).map_err(|_| FAILED)?;
    file.write_all(&text).map_err(|_| FAILED)?;
    file.persist(data.root().join(FILE)).map_err(|_| FAILED)?;
    Ok(())
}

fn order(projects: &mut Vec<Project>) {
    projects.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then(b.opened_at.cmp(&a.opened_at))
            .then_with(|| a.path.cmp(&b.path))
    });
    projects.truncate(LIMIT);
}

/// Record that `path` was worked in. Its pin stays, and so does its workspace
/// unless a new one is given.
pub fn visit(
    projects: &mut Vec<Project>,
    path: PathBuf,
    branch: Option<String>,
    workspace: Option<String>,
    now: i64,
) {
    if !valid_path(&path) {
        return;
    }
    let previous = projects
        .iter()
        .position(|project| project.path == path)
        .map(|index| projects.remove(index));
    let visited = Project {
        pinned: previous.as_ref().is_some_and(|project| project.pinned),
        workspace: workspace.or_else(|| previous.and_then(|project| project.workspace)),
        path,
        branch,
        opened_at: now,
    };
    // Room is made among the unpinned, so a new folder is never the one dropped.
    while projects.len() >= LIMIT {
        let Some(oldest) = projects.iter().rposition(|project| !project.pinned) else {
            return;
        };
        projects.remove(oldest);
    }
    projects.push(visited);
    order(projects);
}

/// The repository holding `directory`, looking no higher than below `home`, so a
/// repository of dotfiles does not turn every folder into one project.
pub fn root_of(directory: &Path, home: Option<&Path>) -> Option<PathBuf> {
    directory
        .ancestors()
        .take_while(|folder| Some(*folder) != home || *folder == directory)
        .find(|folder| folder.join(".git").exists())
        .map(Path::to_owned)
}

fn read_line(path: &Path) -> Option<String> {
    let mut text = String::new();
    let file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    file.take(4096).read_to_string(&mut text).ok()?;
    text.lines().next().map(|line| line.trim().to_owned())
}

/// The checked out branch, or the short commit of a detached HEAD. Reads the
/// repository files; no `git` process is started.
pub fn branch(root: &Path) -> Option<String> {
    let mut git = root.join(".git");
    if git.is_file() {
        let target = PathBuf::from(read_line(&git)?.strip_prefix("gitdir: ")?);
        git = root.join(target);
    }
    let head = read_line(&git.join("HEAD"))?;
    let name = match head.strip_prefix("ref: refs/heads/") {
        Some(name) => name.to_owned(),
        None if head.len() >= 40 && head.bytes().all(|byte| byte.is_ascii_hexdigit()) => {
            head[..7].to_owned()
        }
        None => return None,
    };
    (!name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(projects: &[Project]) -> Vec<&str> {
        projects.iter().filter_map(|p| p.path.to_str()).collect()
    }

    #[test]
    fn keeps_pins_and_workspaces_and_round_trips_an_isolated_profile() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        assert!(load(&data).unwrap().is_empty());
        let mut projects = Vec::new();
        visit(&mut projects, "/a".into(), Some("main".into()), None, 1);
        visit(&mut projects, "/b".into(), None, Some("api".into()), 2);
        projects
            .iter_mut()
            .find(|p| p.path == Path::new("/a"))
            .unwrap()
            .pinned = true;
        visit(&mut projects, "/c".into(), None, None, 3);
        visit(&mut projects, "/b".into(), None, None, 4);
        visit(&mut projects, "relative".into(), None, None, 5);
        assert_eq!(paths(&projects), ["/a", "/b", "/c"]);
        assert_eq!(projects[1].workspace.as_deref(), Some("api"));
        save(&data, &projects).unwrap();
        assert_eq!(load(&data).unwrap(), projects);
        std::fs::write(data.root().join(FILE), "not json").unwrap();
        assert!(load(&data).is_err());
    }

    #[test]
    fn a_full_list_drops_the_oldest_unpinned_project() {
        let mut projects = Vec::new();
        for at in 0..LIMIT {
            visit(
                &mut projects,
                format!("/p{at}").into(),
                None,
                None,
                at as i64,
            );
        }
        projects.last_mut().unwrap().pinned = true;
        visit(&mut projects, "/new".into(), None, None, 1000);
        assert_eq!(projects.len(), LIMIT);
        assert!(paths(&projects).contains(&"/p0"));
        assert!(!paths(&projects).contains(&"/p1"));
        assert!(paths(&projects).contains(&"/new"));
    }

    #[test]
    fn finds_the_repository_and_its_branch_but_not_a_home_repository() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        std::fs::create_dir(home.join(".git")).unwrap();
        let repo = home.join("work/api");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        assert_eq!(root_of(&repo.join("src"), Some(home)), Some(repo.clone()));
        assert_eq!(root_of(&home.join("work"), Some(home)), None);
        assert_eq!(root_of(home, Some(home)), Some(home.to_owned()));
        assert_eq!(branch(&repo).as_deref(), Some("feature/x"));

        let worktree = home.join("work/api-fix");
        std::fs::create_dir_all(&worktree).unwrap();
        let git = repo.join(".git/worktrees/fix");
        std::fs::create_dir_all(&git).unwrap();
        std::fs::write(git.join("HEAD"), "0123456789abcdef0123456789abcdef01234567").unwrap();
        std::fs::write(worktree.join(".git"), format!("gitdir: {}", git.display())).unwrap();
        assert_eq!(branch(&worktree).as_deref(), Some("0123456"));
    }
}
