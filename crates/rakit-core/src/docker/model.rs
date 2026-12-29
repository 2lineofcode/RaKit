use super::{Error, Result, valid_name};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Context {
    pub name: String,
    pub endpoint: String,
    pub current: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    pub client: String,
    pub server: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Paused,
    Restarting,
    /// Created, exited, dead or being removed.
    Stopped,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub container: u16,
    pub protocol: String,
    /// `None` for a port that is exposed but not published.
    pub host: Option<(String, u16)>,
}

impl Port {
    /// The address a browser on this computer can open, for likely web ports.
    pub fn url(&self) -> Option<String> {
        const NOT_WEB: [u16; 16] = [
            22, 25, 53, 1433, 1521, 2181, 2375, 2376, 3306, 5432, 5672, 6379, 9042, 9092, 11211,
            27017,
        ];
        let (address, port) = self.host.as_ref()?;
        if self.protocol != "tcp" || NOT_WEB.contains(&self.container) || *port == 0 {
            return None;
        }
        let host = match address.as_str() {
            "" | "0.0.0.0" | "::" => "localhost",
            "::1" => "[::1]",
            address if address.starts_with("127.") => address,
            // Another interface; opening it is the user's choice, not one click.
            _ => return None,
        };
        let scheme = if matches!(self.container, 443 | 8443) {
            "https"
        } else {
            "http"
        };
        Some(format!("{scheme}://{host}:{port}"))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mount {
    /// The volume name for a volume, else the host path.
    pub source: String,
    pub volume: bool,
}

/// Where Compose says a container came from. Labels are data, not trusted paths.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Project {
    pub name: String,
    pub directory: String,
    pub files: Vec<String>,
    pub env_files: Vec<String>,
}

pub struct ProjectPaths {
    pub directory: String,
    pub files: Vec<String>,
    pub env_files: Vec<String>,
}

impl Project {
    /// The directory and files must still exist before Compose may read them.
    pub fn validate(&self) -> Result<ProjectPaths> {
        let fail = |reason: &str| Err(Error::Failed(reason.into()));
        if !valid_name(&self.name) {
            return fail("Invalid Compose project name.");
        }
        let plain = |path: &str| {
            path.len() <= 4096
                && !path.chars().any(char::is_control)
                && Path::new(path).is_absolute()
        };
        let directory = PathBuf::from(&self.directory);
        if !plain(&self.directory) || !directory.is_dir() {
            return fail("The Compose project directory is missing.");
        }
        if self.files.is_empty() || self.files.len() > 16 || self.env_files.len() > 16 {
            return fail("The Compose files are unknown.");
        }
        // `--env-file /dev/null` is how a project says it wants no env file.
        let missing = |file: &String| !plain(file) || !Path::new(file).is_file();
        if self.files.iter().any(missing)
            || self
                .env_files
                .iter()
                .any(|file| file != "/dev/null" && missing(file))
        {
            return fail("A Compose file is missing.");
        }
        Ok(ProjectPaths {
            directory: self.directory.clone(),
            files: self.files.clone(),
            env_files: self.env_files.clone(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub image_id: String,
    pub state: State,
    /// The daemon's own word, such as `exited` or `created`.
    pub status: String,
    pub health: String,
    pub exit_code: i64,
    /// Seconds since the epoch.
    pub created: i64,
    pub started: Option<i64>,
    pub finished: Option<i64>,
    pub ports: Vec<Port>,
    pub networks: Vec<String>,
    pub mounts: Vec<Mount>,
    pub project: Option<Project>,
    pub service: String,
    /// Kiri's own image builder, which Kiri keeps out of its lists.
    pub internal: bool,
    /// Services Compose starts before this one.
    pub depends_on: Vec<String>,
}

#[derive(Clone, PartialEq)]
pub struct MountPoint {
    pub source: String,
    pub target: String,
    pub writable: bool,
}

/// Read only for an open container page. It holds secrets, so it has no `Debug`
/// and is never written anywhere.
#[derive(Clone, PartialEq)]
pub struct Detail {
    pub command: String,
    pub working_dir: String,
    pub user: String,
    pub env: Vec<(String, String)>,
    pub mounts: Vec<MountPoint>,
}

impl Container {
    pub fn short_id(&self) -> &str {
        &self.id[..self.id.len().min(12)]
    }

    /// Seconds in the current state: uptime when running.
    pub fn age(&self, now: i64) -> Option<i64> {
        let since = match self.state {
            State::Stopped => self.finished,
            _ => self.started,
        }?;
        Some((now - since).max(0))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stats {
    pub id: String,
    /// Percent of one CPU, so it can exceed 100.
    pub cpu: f64,
    /// Bytes.
    pub memory: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub id: String,
    pub repository: String,
    pub tag: String,
    /// As the daemon formats it, such as `146MB`.
    pub size: String,
    pub created: String,
}

impl Image {
    /// What `docker image rm` should take: the tag alone when there is one.
    pub fn reference(&self) -> String {
        if self.repository == "<none>" || self.tag == "<none>" {
            self.id.clone()
        } else {
            format!("{}:{}", self.repository, self.tag)
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub name: String,
    pub driver: String,
    pub project: String,
    /// Seconds since the epoch, once inspected.
    pub created: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub scope: String,
    pub project: String,
    /// Empty until inspected, and for networks without one.
    pub subnet: String,
    pub created: Option<i64>,
}

impl Network {
    pub fn builtin(&self) -> bool {
        matches!(self.name.as_str(), "bridge" | "host" | "none")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Start,
    Stop,
    Restart,
    Pause,
    Unpause,
    Remove,
}

impl Verb {
    pub(super) fn command(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
            Self::Pause => "pause",
            Self::Unpause => "unpause",
            Self::Remove => "rm",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposeVerb {
    Start,
    Stop,
    Restart,
}

impl ComposeVerb {
    pub(super) fn command(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Container(Verb, String),
    /// Tags or IDs, removed together.
    RemoveImages(Vec<String>),
    /// A detached container from a local image, with its defaults.
    RunImage(String),
    RemoveVolumes(Vec<String>),
    /// By ID.
    RemoveNetworks(Vec<String>),
    Compose(ComposeVerb, Project, String),
}
