//! Docker through the `docker` CLI: argv only, structured output, bounded and cancellable.
//! Every call blocks, so callers run it on a background thread.

use crate::process_wait::{CollectError, collect_child};
use std::{
    collections::HashMap,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub mod logs;
mod model;
mod parse;
mod redact;

pub use model::*;
pub use redact::redact_inspect;

const OUTPUT_LIMIT: usize = 8 * 1024 * 1024;
const DIAGNOSTIC_LIMIT: usize = 64 * 1024;
const QUERY_TIMEOUT: Duration = Duration::from_secs(10);
/// Stop waits for the container's own grace period, per container.
const ACTION_TIMEOUT: Duration = Duration::from_secs(120);
const PULL_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Ids per `docker inspect`, so argv stays far below the system limit.
const BATCH: usize = 100;
pub const CONTAINER_LIMIT: usize = 1000;
pub const ITEM_LIMIT: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    NotInstalled,
    DaemonDown(String),
    PermissionDenied(String),
    Context(String),
    Cancelled,
    Timeout,
    TooLarge,
    Malformed,
    Failed(String),
}

impl Error {
    /// What the CLI reported, when there is more to say than the kind.
    pub fn detail(&self) -> &str {
        match self {
            Self::DaemonDown(text)
            | Self::PermissionDenied(text)
            | Self::Context(text)
            | Self::Failed(text) => text,
            _ => "",
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// The first meaningful line of a CLI diagnostic, without URL credentials.
fn message(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or("");
    let line: String = line.chars().filter(|c| !c.is_control()).take(300).collect();
    redact::url_credentials(&line)
}

pub(crate) fn classify(stderr: &[u8]) -> Error {
    let text = String::from_utf8_lossy(stderr).to_lowercase();
    let detail = message(stderr);
    if text.contains("permission denied while trying to connect")
        || (text.contains("permission denied") && text.contains("docker.sock"))
        || (text.contains("permission denied") && text.contains("docker api"))
    {
        Error::PermissionDenied(detail)
    } else if text.contains("context not found")
        || text.contains("unable to resolve docker endpoint")
        || (text.contains("context \"") && text.contains("does not exist"))
    {
        Error::Context(detail)
    } else if text.contains("cannot connect to the docker daemon")
        || text.contains("failed to connect to the docker api")
        || text.contains("is the docker daemon running")
        || text.contains("error during connect")
    {
        Error::DaemonDown(detail)
    } else {
        Error::Failed(detail)
    }
}

fn executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// `docker` from `PATH`, then the places an app started from the desktop misses.
pub fn find_executable() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let fixed = [
        "/usr/local/bin",
        "/opt/homebrew/bin",
        "/usr/bin",
        "/snap/bin",
        "/Applications/Docker.app/Contents/Resources/bin",
    ]
    .map(PathBuf::from);
    std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .chain(fixed)
        .chain(
            home.into_iter().flat_map(|home| {
                [home.join(".docker/bin"), home.join(".orbstack/bin")].into_iter()
            }),
        )
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join("docker"))
        .find(|path| executable(path))
        .ok_or(Error::NotInstalled)
}

#[derive(Debug)]
struct Output {
    success: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Kills the CLI and the plugins it started, such as Compose or an SSH transport.
struct Group(i32);

impl Drop for Group {
    fn drop(&mut self) {
        if self.0 > 1 {
            // SAFETY: the group was created for this child alone.
            unsafe { libc::kill(-self.0, libc::SIGKILL) };
        }
    }
}

/// One CLI installation and the context every command is pinned to.
#[derive(Clone, Debug)]
pub struct Docker {
    program: PathBuf,
    context: Option<String>,
}

impl Docker {
    pub fn new(program: PathBuf) -> Self {
        Self {
            program,
            context: None,
        }
    }

    pub fn with_context(&self, context: &str) -> Result<Self> {
        if !valid_context(context) {
            return Err(Error::Context(context.chars().take(100).collect()));
        }
        Ok(Self {
            program: self.program.clone(),
            context: Some(context.into()),
        })
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn context(&self) -> Option<&str> {
        self.context.as_deref()
    }

    /// `--context` and the arguments, for running outside this module (a terminal tab).
    pub fn argv(&self, args: &[&str]) -> Vec<String> {
        let mut argv = Vec::with_capacity(args.len() + 2);
        if let Some(context) = &self.context {
            argv.push("--context".into());
            argv.push(context.clone());
        }
        argv.extend(args.iter().map(|arg| (*arg).to_owned()));
        argv
    }

    pub(crate) fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(self.argv(args))
            .env("LC_ALL", "C")
            .env("DOCKER_CLI_HINTS", "false")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        // Credential helpers live next to the CLI.
        if let Some(directory) = self.program.parent() {
            let mut paths = std::env::var_os("PATH")
                .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
                .unwrap_or_default();
            if !paths.iter().any(|path| path == directory) {
                paths.push(directory.into());
                if let Ok(path) = std::env::join_paths(paths) {
                    command.env("PATH", path);
                }
            }
        }
        command
    }

    fn output(
        &self,
        mut command: Command,
        cancelled: &AtomicBool,
        timeout: Duration,
    ) -> Result<Output> {
        if cancelled.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        let child = spawn(&mut command)?;
        let _group = Group(child.id() as i32);
        let output = collect_child(child, cancelled, timeout, [OUTPUT_LIMIT, DIAGNOSTIC_LIMIT])
            .map_err(|error| match error {
                CollectError::Cancelled => Error::Cancelled,
                CollectError::Timeout => Error::Timeout,
                CollectError::Limit => Error::TooLarge,
                CollectError::Read | CollectError::Wait => Error::Failed(String::new()),
            })?;
        Ok(Output {
            success: output.status.success(),
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }

    fn run(&self, args: &[&str], cancelled: &AtomicBool, timeout: Duration) -> Result<Vec<u8>> {
        let output = self.output(self.command(args), cancelled, timeout)?;
        if output.success {
            Ok(output.stdout)
        } else {
            Err(classify(&output.stderr))
        }
    }

    fn query(&self, args: &[&str], cancelled: &AtomicBool) -> Result<Vec<u8>> {
        self.run(args, cancelled, QUERY_TIMEOUT)
    }

    /// The contexts the CLI knows, and the one it would use on its own.
    pub fn contexts(&self, cancelled: &AtomicBool) -> Result<Vec<Context>> {
        let unpinned = Self::new(self.program.clone());
        let out = unpinned.query(&["context", "ls", "--format", "{{json .}}"], cancelled)?;
        parse::contexts(&out)
    }

    /// Where this context sends commands, read again before every change.
    pub fn endpoint(&self, cancelled: &AtomicBool) -> Result<String> {
        let name = self.context.as_deref().unwrap_or("default");
        self.contexts(cancelled)?
            .into_iter()
            .find(|context| context.name == name)
            .filter(|context| !context.endpoint.is_empty())
            .map(|context| context.endpoint)
            .ok_or_else(|| Error::Context(name.into()))
    }

    pub fn version(&self, cancelled: &AtomicBool) -> Result<Version> {
        let output = self.output(
            self.command(&["version", "--format", "{{json .}}"]),
            cancelled,
            QUERY_TIMEOUT,
        )?;
        if !output.success {
            return Err(classify(&output.stderr));
        }
        parse::version(&output.stdout)
    }

    /// CPUs and memory of the daemon's host.
    pub fn host(&self, cancelled: &AtomicBool) -> Result<(u32, u64)> {
        let out = self.query(&["info", "--format", "{{.NCPU}} {{.MemTotal}}"], cancelled)?;
        let text = std::str::from_utf8(&out).map_err(|_| Error::Malformed)?;
        let mut fields = text.split_whitespace();
        let cpus = fields.next().and_then(|value| value.parse().ok());
        let memory = fields.next().and_then(|value| value.parse().ok());
        cpus.zip(memory).ok_or(Error::Malformed)
    }

    pub fn containers(&self, cancelled: &AtomicBool) -> Result<Vec<Container>> {
        let out = self.query(&["ps", "--all", "--quiet", "--no-trunc"], cancelled)?;
        let text = std::str::from_utf8(&out).map_err(|_| Error::Malformed)?;
        let ids: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take(CONTAINER_LIMIT)
            .collect();
        if ids.iter().any(|id| !valid_id(id)) {
            return Err(Error::Malformed);
        }
        let mut containers = Vec::with_capacity(ids.len());
        for batch in ids.chunks(BATCH) {
            // A template with only these fields keeps the environment out of RaKit.
            let mut args = vec![
                "inspect",
                "--type",
                "container",
                "--format",
                parse::CONTAINER_TEMPLATE,
            ];
            args.extend_from_slice(batch);
            let output = self.output(self.command(&args), cancelled, QUERY_TIMEOUT)?;
            // A container removed since `ps` must not hide the others.
            if !output.success && !only_missing(&output.stderr) {
                return Err(classify(&output.stderr));
            }
            containers.extend(parse::containers(&output.stdout)?);
        }
        containers.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(containers)
    }

    /// One sample of every running container. Takes about two seconds.
    pub fn stats(&self, cancelled: &AtomicBool) -> Result<Vec<Stats>> {
        let out = self.query(
            &[
                "stats",
                "--no-stream",
                "--no-trunc",
                "--format",
                "{{json .}}",
            ],
            cancelled,
        )?;
        parse::stats(&out)
    }

    pub fn images(&self, cancelled: &AtomicBool) -> Result<Vec<Image>> {
        let out = self.query(
            &["images", "--no-trunc", "--format", "{{json .}}"],
            cancelled,
        )?;
        parse::images(&out)
    }

    pub fn volumes(&self, cancelled: &AtomicBool) -> Result<Vec<Volume>> {
        let out = self.query(
            &["volume", "ls", "--format", parse::VOLUME_TEMPLATE],
            cancelled,
        )?;
        parse::volumes(&out)
    }

    pub fn networks(&self, cancelled: &AtomicBool) -> Result<Vec<Network>> {
        let out = self.query(
            &[
                "network",
                "ls",
                "--no-trunc",
                "--format",
                parse::NETWORK_TEMPLATE,
            ],
            cancelled,
        )?;
        parse::networks(&out)
    }

    pub fn date_volumes(&self, volumes: &mut [Volume], cancelled: &AtomicBool) -> Result<()> {
        let names: Vec<&str> = volumes
            .iter()
            .map(|volume| volume.name.as_str())
            .filter(|name| valid_name(name))
            .collect();
        if names.is_empty() {
            return Ok(());
        }
        let template = r#"{"name":{{json .Name}},"created":{{json .CreatedAt}}}"#;
        let mut args = vec!["volume", "inspect", "--format", template];
        args.extend(names);
        let dates = parse::volume_dates(&self.query(&args, cancelled)?)?;
        for volume in volumes {
            volume.created = dates.get(&volume.name).copied();
        }
        Ok(())
    }

    /// Sizes as the daemon words them, by volume name. It reads the whole disk use.
    pub fn volume_sizes(&self, cancelled: &AtomicBool) -> Result<HashMap<String, String>> {
        let args = ["system", "df", "--verbose", "--format", "{{json .Volumes}}"];
        parse::volume_sizes(&self.query(&args, cancelled)?)
    }

    pub fn detail_networks(&self, networks: &mut [Network], cancelled: &AtomicBool) -> Result<()> {
        let ids: Vec<&str> = networks
            .iter()
            .map(|network| network.id.as_str())
            .filter(|id| valid_name(id))
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        let template =
            r#"{"id":{{json .Id}},"created":{{json .Created}},"ipam":{{json .IPAM.Config}}}"#;
        let mut args = vec!["network", "inspect", "--format", template];
        args.extend(ids);
        let details = parse::network_details(&self.query(&args, cancelled)?)?;
        for network in networks {
            if let Some((subnet, created)) = details.get(&network.id) {
                network.subnet = subnet.clone();
                network.created = *created;
            }
        }
        Ok(())
    }

    /// Command, environment and mounts of one container, for its page.
    pub fn detail(&self, id: &str, cancelled: &AtomicBool) -> Result<Detail> {
        if !valid_id(id) {
            return Err(Error::Failed("Invalid container ID.".into()));
        }
        let args = [
            "inspect",
            "--type",
            "container",
            "--format",
            parse::DETAIL_TEMPLATE,
            id,
        ];
        parse::detail(&self.query(&args, cancelled)?)
    }

    /// `docker inspect` with secrets already masked.
    pub fn inspect(&self, id: &str, cancelled: &AtomicBool) -> Result<String> {
        if !valid_id(id) {
            return Err(Error::Failed("Invalid container ID.".into()));
        }
        let out = self.query(&["inspect", "--type", "container", id], cancelled)?;
        redact_inspect(&out)
    }

    /// Runs `change` only while the context still points where the user saw it.
    fn guarded(&self, endpoint: &str, cancelled: &AtomicBool) -> Result<()> {
        if self.endpoint(cancelled)? == endpoint {
            Ok(())
        } else {
            Err(Error::Context(
                "The Docker context now points somewhere else. Refresh before changing anything."
                    .into(),
            ))
        }
    }

    pub fn act(&self, endpoint: &str, action: &Action, cancelled: &AtomicBool) -> Result<()> {
        self.guarded(endpoint, cancelled)?;
        match action {
            Action::Container(verb, id) => {
                if !valid_id(id) {
                    return Err(Error::Failed("Invalid container ID.".into()));
                }
                // Never forced: a running container is refused by the daemon.
                self.run(&[verb.command(), id], cancelled, ACTION_TIMEOUT)?;
            }
            Action::RemoveImages(references) => {
                if references.is_empty() || !references.iter().all(|r| valid_reference(r)) {
                    return Err(Error::Failed("Invalid image reference.".into()));
                }
                let mut args = vec!["image", "rm"];
                args.extend(references.iter().map(String::as_str));
                self.run(&args, cancelled, ACTION_TIMEOUT)?;
            }
            Action::RunImage(reference) => {
                if !valid_reference(reference) {
                    return Err(Error::Failed("Invalid image reference.".into()));
                }
                let args = ["run", "--detach", "--pull", "never", reference];
                self.run(&args, cancelled, ACTION_TIMEOUT)?;
            }
            Action::RemoveVolumes(names) => {
                if names.is_empty() || !names.iter().all(|name| valid_name(name)) {
                    return Err(Error::Failed("Invalid volume name.".into()));
                }
                // All are checked first, so nothing goes if one is in use.
                for name in names {
                    self.unused(&format!("volume={name}"), cancelled)?;
                }
                let mut args = vec!["volume", "rm"];
                args.extend(names.iter().map(String::as_str));
                self.run(&args, cancelled, ACTION_TIMEOUT)?;
            }
            Action::RemoveNetworks(ids) => {
                if ids.is_empty() || !ids.iter().all(|id| valid_name(id)) {
                    return Err(Error::Failed("Invalid network ID.".into()));
                }
                for id in ids {
                    self.unused(&format!("network={id}"), cancelled)?;
                }
                let mut args = vec!["network", "rm"];
                args.extend(ids.iter().map(String::as_str));
                self.run(&args, cancelled, ACTION_TIMEOUT)?;
            }
            Action::Compose(verb, project, service) => {
                self.compose(*verb, project, service, cancelled)?;
            }
        }
        Ok(())
    }

    fn unused(&self, filter: &str, cancelled: &AtomicBool) -> Result<()> {
        let users = self.query(&["ps", "--all", "--quiet", "--filter", filter], cancelled)?;
        if users.iter().all(u8::is_ascii_whitespace) {
            Ok(())
        } else {
            Err(Error::Failed("A container still uses it.".into()))
        }
    }

    fn compose(
        &self,
        verb: ComposeVerb,
        project: &Project,
        service: &str,
        cancelled: &AtomicBool,
    ) -> Result<()> {
        let paths = project.validate()?;
        // Empty means every service of the project.
        if !service.is_empty() && !valid_name(service) {
            return Err(Error::Failed("Invalid service name.".into()));
        }
        let mut args = vec![
            "compose",
            "--project-name",
            &project.name,
            "--project-directory",
            &paths.directory,
        ];
        for file in &paths.files {
            args.extend(["--file", file]);
        }
        for file in &paths.env_files {
            args.extend(["--env-file", file]);
        }
        args.push(verb.command());
        args.extend((!service.is_empty()).then_some(service));
        let mut command = self.command(&args);
        command.current_dir(&paths.directory);
        let output = self.output(command, cancelled, ACTION_TIMEOUT)?;
        if output.success {
            Ok(())
        } else {
            Err(classify(&output.stderr))
        }
    }

    /// Pulls an image, reporting the latest progress line.
    pub fn pull(
        &self,
        endpoint: &str,
        reference: &str,
        cancelled: &AtomicBool,
        progress: &(dyn Fn(String) + Sync),
    ) -> Result<()> {
        if !valid_reference(reference) {
            return Err(Error::Failed("Invalid image reference.".into()));
        }
        self.guarded(endpoint, cancelled)?;
        let mut child = spawn(&mut self.command(&["pull", "--", reference]))?;
        let group = Group(child.id() as i32);
        let status = logs::follow_child(&mut child, cancelled, PULL_TIMEOUT, |_, line| {
            progress(line.to_owned())
        });
        drop(group);
        let (success, last_error) = status?;
        if success {
            Ok(())
        } else {
            Err(classify(last_error.as_bytes()))
        }
    }
}

/// A script written a moment ago, as in tests or an upgrade, can briefly be busy.
fn spawn(command: &mut Command) -> Result<std::process::Child> {
    for _ in 0..20 {
        match command.spawn() {
            Ok(child) => return Ok(child),
            Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::NotInstalled);
            }
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                return Err(Error::PermissionDenied(String::new()));
            }
            Err(_) => break,
        }
    }
    Err(Error::Failed("Unable to start Docker.".into()))
}

fn only_missing(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .all(|line| line.to_lowercase().contains("no such"))
}

/// Full or short hexadecimal object id.
pub fn valid_id(id: &str) -> bool {
    (12..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A container, volume, service or project name; never starts like an option.
/// A Compose file to show, bounded. The path comes from a label, so only a
/// regular file at an absolute path is opened.
pub fn read_compose_file(path: &str) -> Result<String> {
    use std::io::Read;
    const LIMIT: u64 = 512 * 1024;
    let fail = |reason: &str| Error::Failed(reason.into());
    let file = Path::new(path);
    if !file.is_absolute() || !file.is_file() {
        return Err(fail("A Compose file is missing."));
    }
    let mut text = String::new();
    std::fs::File::open(file)
        .and_then(|file| file.take(LIMIT + 1).read_to_string(&mut text))
        .map_err(|_| fail("The file cannot be read."))?;
    if text.len() as u64 > LIMIT {
        return Err(Error::TooLarge);
    }
    Ok(text)
}

pub fn valid_name(name: &str) -> bool {
    name.len() <= 255
        && name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// An image reference or `sha256:` id.
pub fn valid_reference(reference: &str) -> bool {
    reference.len() <= 512
        && reference.starts_with(|c: char| c.is_ascii_alphanumeric())
        && reference
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '/' | ':' | '@'))
}

fn valid_context(name: &str) -> bool {
    valid_name(name)
        || name.len() <= 255 && !name.is_empty() && !name.starts_with('-') && {
            name.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '+'))
        }
}

/// Whether published ports are reachable on this computer.
pub fn local_endpoint(endpoint: &str) -> bool {
    endpoint.starts_with("unix://") || endpoint.starts_with("npipe://")
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
