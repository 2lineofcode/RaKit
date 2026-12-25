use std::io;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::Child;
use std::process::Command;
use std::process::ExitStatus;
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;
use std::time::Instant;

const OUTPUT_LIMIT: usize = 256 * 1024;

#[derive(Debug)]
pub struct CommandOutput {
    pub stdout: String,
    pub stdout_valid_utf8: bool,
    pub stderr: String,
    pub success: bool,
}

#[derive(Debug)]
pub struct CollectedOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub status: ExitStatus,
}

#[derive(Debug)]
pub enum CollectError {
    Read,
    Limit,
    Cancelled,
    Timeout,
    Wait,
}

impl From<CollectError> for String {
    fn from(error: CollectError) -> Self {
        match error {
            CollectError::Read => "Unable to read command output.",
            CollectError::Limit => "Command output exceeded the size limit.",
            CollectError::Cancelled => "Command cancelled.",
            CollectError::Timeout => "Command timed out.",
            CollectError::Wait => "Command process failed.",
        }
        .into()
    }
}

struct OwnedChild(Child);

impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn nonblocking(pipe: &impl AsRawFd) -> Result<(), String> {
    let fd = pipe.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err("Unable to read command output.".into());
    }
    Ok(())
}

fn drain(pipe: &mut impl Read, bytes: &mut Vec<u8>, limit: usize) -> Result<(), CollectError> {
    let mut buffer = [0; 8192];
    loop {
        match pipe.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                if bytes.len() + n > limit {
                    return Err(CollectError::Limit);
                }
                bytes.extend_from_slice(&buffer[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(CollectError::Read),
        }
    }
}

pub fn collect_child(
    child: Child,
    cancelled: &AtomicBool,
    timeout: Duration,
    [stdout_limit, stderr_limit]: [usize; 2],
) -> Result<CollectedOutput, CollectError> {
    let mut child = OwnedChild(child);
    let mut stdout = child.0.stdout.take().ok_or(CollectError::Read)?;
    let mut stderr = child.0.stderr.take().ok_or(CollectError::Read)?;
    nonblocking(&stdout).map_err(|_| CollectError::Read)?;
    nonblocking(&stderr).map_err(|_| CollectError::Read)?;
    let deadline = Instant::now() + timeout;
    let mut out = vec![];
    let mut err = vec![];
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Err(CollectError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(CollectError::Timeout);
        }
        drain(&mut stdout, &mut out, stdout_limit)?;
        drain(&mut stderr, &mut err, stderr_limit)?;
        if let Some(status) = child.0.try_wait().map_err(|_| CollectError::Wait)? {
            drain(&mut stdout, &mut out, stdout_limit)?;
            drain(&mut stderr, &mut err, stderr_limit)?;
            return Ok(CollectedOutput {
                stdout: out,
                stderr: err,
                status,
            });
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn prepare_command(mut command: Command) -> Command {
    command
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

pub fn run_prepared(
    command: Command,
    cancelled: &AtomicBool,
    timeout: Duration,
) -> Result<CommandOutput, String> {
    let grouped = command.get_program() == "/usr/bin/git";
    run_prepared_inner(command, cancelled, timeout, grouped)
}

pub fn run_prepared_grouped(
    command: Command,
    cancelled: &AtomicBool,
    timeout: Duration,
) -> Result<CommandOutput, String> {
    run_prepared_inner(command, cancelled, timeout, true)
}

fn run_prepared_inner(
    mut command: Command,
    cancelled: &AtomicBool,
    timeout: Duration,
    grouped: bool,
) -> Result<CommandOutput, String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("Command cancelled.".into());
    }
    // Git staging may start configured clean filters; keep their lifetime inside this request.
    if grouped {
        command.process_group(0);
    }
    let child = prepare_command(command)
        .spawn()
        .map_err(|_| "Unable to start command.")?;
    struct Group(u32);
    impl Drop for Group {
        fn drop(&mut self) {
            unsafe {
                libc::kill(-(self.0 as i32), libc::SIGKILL);
            }
        }
    }
    let _group = grouped.then(|| Group(child.id()));
    let output = collect_child(child, cancelled, timeout, [OUTPUT_LIMIT; 2])?;
    Ok(CommandOutput {
        stdout_valid_utf8: std::str::from_utf8(&output.stdout).is_ok(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        success: output.status.success(),
    })
}
