use super::RemoteTarget;
use crate::process_wait::collect_child;
use crate::shell::quote;
use std::{
    fs,
    io::{Seek, Write},
    os::unix::fs::FileTypeExt,
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

impl RemoteTarget {
    fn has_socket(&self) -> bool {
        fs::symlink_metadata(&self.socket).is_ok_and(|meta| meta.file_type().is_socket())
    }

    /// Open the subsystem only on this pane's existing connection. Cleanup may
    /// still use it after a prompt change, while that connection is alive.
    pub fn sftp_command(&self) -> Result<Command, String> {
        if self.terminal.input.is_closed()
            || self.terminal.shell_context().remote_session != self.session
            || !self.has_socket()
        {
            return Err("The SSH tools channel is unavailable.".into());
        }
        let mut command = mux_command(&self.socket, true);
        command.arg("sftp");
        Ok(command)
    }

    pub(super) fn invoke(
        &self,
        interpreter: &str,
        script: &str,
        args: &[&str],
        input: &[u8],
        write: bool,
        stop: &AtomicBool,
    ) -> Result<Vec<u8>, String> {
        let timeout = if write || input.len() > 140000 { 60 } else { 6 };
        self.invoke_within(
            interpreter,
            script,
            args,
            input,
            write,
            stop,
            (256 * 1024, Duration::from_secs(timeout)),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn invoke_within(
        &self,
        interpreter: &str,
        script: &str,
        args: &[&str],
        input: &[u8],
        write: bool,
        stop: &AtomicBool,
        (limit, timeout): (usize, Duration),
    ) -> Result<Vec<u8>, String> {
        let invalid = || "The SSH session or prompt changed.".to_owned();
        if stop.load(Ordering::Acquire) || !self.is_current() {
            return Err(invalid());
        }
        if write && self.terminal.shell_context().busy {
            return Err("Wait for the SSH shell to return to its prompt.".into());
        }
        if !self.has_socket() {
            return Err("The SSH tools channel is unavailable.".into());
        }
        let stdin = if input.is_empty() {
            Stdio::null()
        } else {
            // An anonymous file keeps the bounded request out of process arguments.
            let mut file =
                tempfile::tempfile().map_err(|_| "Unable to prepare the SSH request.")?;
            file.write_all(input)
                .and_then(|_| file.rewind())
                .map_err(|_| "Unable to prepare the SSH request.")?;
            Stdio::from(file)
        };
        let remote = std::iter::once(format!("{interpreter} -c"))
            .chain([quote(script), "rakit".to_owned()])
            .chain(args.iter().map(|arg| quote(arg)))
            .collect::<Vec<_>>()
            .join(" ");
        if stop.load(Ordering::Acquire)
            || !self.is_current()
            || write && self.terminal.shell_context().busy
        {
            return Err(invalid());
        }
        let child = self
            .server_command(remote)
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| "Unable to open the SSH tools channel.")?;
        let output = collect_child(child, stop, timeout, [limit, 16 * 1024]).map_err(|err| {
            if write {
                "SSH action was interrupted. Check its result before trying again.".to_owned()
            } else {
                String::from(err)
            }
        })?;
        if !output.status.success() {
            return Err(if write {
                "SSH action failed. Refresh before trying again."
            } else {
                "The SSH server could not complete this read."
            }
            .into());
        }
        if !write && !self.is_current() {
            return Err(invalid());
        }
        Ok(output.stdout)
    }

    #[cfg(not(test))]
    fn server_command(&self, remote: String) -> Command {
        let mut command = mux_command(&self.socket, false);
        command.arg(remote);
        command
    }

    /// Tests may stand a local shell in for the server, with its own home folder.
    #[cfg(test)]
    fn server_command(&self, remote: String) -> Command {
        match super::tests::SERVER_HOME.with_borrow(Clone::clone) {
            Some(home) => {
                let mut command = Command::new("/bin/sh");
                command
                    .args(["-c", &remote])
                    .env_clear()
                    .env("HOME", home)
                    .env("PATH", "/usr/bin:/bin")
                    .env("GIT_CONFIG_NOSYSTEM", "1");
                command
            }
            None => {
                let mut command = mux_command(&self.socket, false);
                command.arg(remote);
                command
            }
        }
    }

    pub(super) fn read(
        &self,
        operation: &str,
        args: &[&str],
        stop: &AtomicBool,
    ) -> Result<Vec<u8>, String> {
        let mut params = vec![operation, &self.cwd];
        params.extend_from_slice(args);
        self.invoke(
            "sh",
            include_str!("../ssh-read-only.sh"),
            &params,
            &[],
            false,
            stop,
        )
    }

    pub(super) fn text(
        &self,
        operation: &str,
        args: &[&str],
        stop: &AtomicBool,
    ) -> Result<String, String> {
        String::from_utf8(self.read(operation, args, stop)?)
            .map_err(|_| "The SSH response is not UTF-8.".into())
    }
}
pub(super) fn mux_command(socket: &Path, subsystem: bool) -> Command {
    // A disappearing socket must fail instead of dialing another connection.
    let mut command = Command::new("/usr/bin/ssh");
    if subsystem {
        command.arg("-s");
    }
    command
        .args(["-F", "/dev/null", "-T", "-S"])
        .arg(socket)
        .args([
            "-oControlMaster=no",
            "-oBatchMode=yes",
            "-oProxyCommand=/usr/bin/false",
            "--",
            "rakit-mux.invalid",
        ]);
    command
}
