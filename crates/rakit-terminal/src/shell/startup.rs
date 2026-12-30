use super::{SshAuth, decoder::Decoder, quote};
use portable_pty::CommandBuilder;
use std::{ffi::OsStr, fs, io};
use tempfile::TempDir;

pub(crate) struct Integration {
    directory: Option<TempDir>,
    pub(crate) sockets: Option<TempDir>,
    pub(crate) decoder: Decoder,
    pub(crate) askpass: Option<crate::ssh::askpass::Broker>,
}

impl Integration {
    pub(crate) fn finish_history_read(&self) {
        use std::time::{Duration, Instant};

        let Some(dir) = &self.directory else { return };
        // Publish cancellation before checking the marker so a late reader skips history.
        let _ = fs::File::create_new(dir.path().join("closing"));
        let reading = dir.path().join("reading-history");
        let deadline = Instant::now() + Duration::from_millis(250);
        while fs::symlink_metadata(&reading).is_ok_and(|file| file.len() == 0)
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub(crate) fn request_kube(&self) -> io::Result<()> {
        use std::{
            io::Write,
            os::unix::fs::{FileTypeExt, OpenOptionsExt},
        };
        let dir = self.directory.as_ref().ok_or(io::ErrorKind::NotConnected)?;
        let mut fifo = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(dir.path().join("kube"))?;
        if !fifo.metadata()?.file_type().is_fifo() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        fifo.write_all(b"?")
    }

    /// Give a typed `ssh` that waits the channel it asks through, with the
    /// saved password if there is one. `shell` is the pane's process, whose
    /// child it must be.
    pub(crate) fn answer_ssh(
        &mut self,
        auth: SshAuth,
        target: Option<&rakit_core::ssh::Target>,
        shell: u32,
        prompts: std::sync::Arc<crate::ssh::askpass::Prompts>,
    ) {
        prompts.forget_password();
        let Some(sockets) = &self.sockets else { return };
        self.askpass = None;
        let reply = crate::ssh::askpass::child_of(auth.pid, shell)
            .then(|| {
                let password =
                    target.and_then(|target| crate::ssh::saved_password(target, auth.port));
                // Never hand a saved password to a key nobody has confirmed.
                let strict = if password.is_some() { "strict\n" } else { "" };
                let broker = crate::ssh::askpass::Broker::listen(password, Some(prompts)).ok()?;
                broker.set_client(auth.pid).ok()?;
                let [helper, socket] = broker.helper().ok()?;
                let text = format!("{}\n{}\n{strict}", helper.to_str()?, socket.to_str()?);
                self.askpass = Some(broker);
                Some(text)
            })
            .flatten()
            .unwrap_or_default();
        // Renamed into place, so the shell never reads half of it.
        let name = sockets.path().join(format!("a-{}", auth.request));
        let partial = name.with_extension("part");
        if fs::write(&partial, reply).is_ok() {
            let _ = fs::rename(partial, name);
        }
    }

    pub(crate) fn for_ssh(
        mut target: crate::ssh::Target,
        prompts: std::sync::Arc<crate::ssh::askpass::Prompts>,
    ) -> io::Result<(CommandBuilder, Self)> {
        let sockets = tempfile::Builder::new()
            .prefix("rakit-mux-")
            .tempdir_in("/tmp")?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let remote = uuid::Uuid::new_v4().simple().to_string();
        let agent = uuid::Uuid::new_v4().simple().to_string();
        let bootstrap = remote_bootstrap(&remote, &agent, target.cwd.as_deref());
        let password = target.password.take().and_then(|read| read());
        let mut command = target.command(
            Some((&sockets.path().join("m-1"), &bootstrap)),
            password.is_some(),
        );
        let askpass = crate::ssh::askpass::Broker::listen(password, Some(prompts))
            .ok()
            .filter(|broker| broker.arm(&mut command).is_ok());
        Ok((
            command,
            Self {
                directory: None,
                sockets: Some(sockets),
                askpass,
                decoder: Decoder::new(&token)
                    .with_remote(&remote)
                    .with_agents(&agent),
            },
        ))
    }

    pub(crate) fn install(
        command: &mut CommandBuilder,
        user_dotdir: Option<&OsStr>,
        lazy_nvm: bool,
    ) -> io::Result<Self> {
        let directory = tempfile::Builder::new().prefix("rakit-shell-").tempdir()?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let remote = uuid::Uuid::new_v4().simple().to_string();
        let sockets = tempfile::Builder::new()
            .prefix("rakit-mux-")
            .tempdir_in("/tmp")
            .ok();
        // A remote host gets its own token, never this pane's.
        let remote_agent = uuid::Uuid::new_v4().simple().to_string();
        for (name, script) in zsh_startup(lazy_nvm) {
            // Ubuntu runs compinit in /etc/zsh/zshrc while ZDOTDIR points at our fresh wrapper.
            #[cfg(target_os = "linux")]
            let script = if name == ".zprofile" {
                script
                    + r#"
if [[ ${_rakit_user_dotdir:-$HOME} == /* && -f ${_rakit_user_dotdir:-$HOME}/.zcompdump ]]; then
  /bin/ln -s "${_rakit_user_dotdir:-$HOME}/.zcompdump" "$_rakit_integration_dir/.zcompdump" 2>/dev/null || :
fi
"#
            } else {
                script
            };
            let script = if name == ".zshrc" {
                include_str!("p10k-cache.zsh").replace("# RAKIT_LOCAL_RC", &script)
            } else {
                script
            };
            fs::write(directory.path().join(name), script)?;
        }
        let mut script = concat!(
            include_str!("../native-shell.zsh"),
            "\n",
            include_str!("lazy-kube.zsh")
        )
        .replace("RAKIT_NATIVE_TOKEN", &token);
        script.push('\n');
        script.push_str(
            &include_str!("../manual-ssh.zsh")
                .replace("RAKIT_CONTROL", &token)
                .replace(
                    "RAKIT_SOCKET_DIR",
                    &quote(
                        sockets
                            .as_ref()
                            .and_then(|dir| dir.path().to_str())
                            .unwrap_or_default(),
                    ),
                )
                .replace(
                    "RAKIT_BOOTSTRAP",
                    &quote(&remote_bootstrap(&remote, &remote_agent, None)),
                ),
        );
        let notify_token = uuid::Uuid::new_v4().simple().to_string();
        script.push('\n');
        script.push_str(
            &include_str!("../codex/notify-env.sh").replace("RAKIT_NOTIFY_MARKER", &notify_token),
        );
        if let Some(launch) = crate::codex::pane_launch() {
            let relay = directory.path().join("codex-notify.sh");
            fs::write(&relay, launch.relay.as_bytes())?;
            if let Some(relay) = relay.to_str() {
                script.push_str(&launch.wrapper(relay));
            }
        }
        fs::write(directory.path().join("integration.zsh"), script)?;
        command.env("RAKIT_USER_ZDOTDIR", user_dotdir.unwrap_or(OsStr::new("")));
        command.env(
            "RAKIT_USER_ZDOTDIR_SET",
            if user_dotdir.is_some() { "1" } else { "0" },
        );
        command.env("ZDOTDIR", directory.path());
        Ok(Self {
            directory: Some(directory),
            sockets,
            askpass: None,
            decoder: Decoder::new(&token)
                .with_remote(&remote)
                .with_agents(&notify_token)
                .with_agents(&remote_agent),
        })
    }
}

pub(super) fn zsh_startup(lazy_nvm: bool) -> impl Iterator<Item = (&'static str, String)> {
    [".zshenv", ".zprofile", ".zshrc", ".zlogin"].into_iter().map(move |name| {
            let mut script = String::new();
            if name == ".zshenv" {
                // The composer is the prompt here. Powerlevel10k's instant prompt
                // captures what the shell prints while starting, which made the
                // first prompt take most of a minute, and left a dead prompt over SSH.
                script.push_str("typeset -gi __p9k_instant_prompt_disabled=1\n");
                script.push_str(
                    "typeset -g _rakit_integration_dir=$ZDOTDIR\n\
                     typeset -g _rakit_user_dotdir=${RAKIT_USER_ZDOTDIR-}\n\
                     typeset -g _rakit_user_dotdir_set=${RAKIT_USER_ZDOTDIR_SET:-0}\n\
                     unset RAKIT_USER_ZDOTDIR RAKIT_USER_ZDOTDIR_SET\n",
                );
            }
            let restore = "if [[ $_rakit_user_dotdir_set == 1 ]]; then ZDOTDIR=$_rakit_user_dotdir; else unset ZDOTDIR; fi\n";
            script.push_str(restore);
            if lazy_nvm && name == ".zshrc" {
                script.push_str(include_str!("lazy-nvm.zsh"));
            } else {
                script.push_str(&format!("if [[ -r \"${{ZDOTDIR-$HOME}}/{name}\" ]]; then builtin source \"${{ZDOTDIR-$HOME}}/{name}\"; fi\n"));
            }
            script.push_str("_rakit_user_dotdir_set=${+ZDOTDIR}\n_rakit_user_dotdir=${ZDOTDIR-}\n");
            if name == ".zlogin" {
                script.push_str("builtin source \"$_rakit_integration_dir/integration.zsh\"\n");
                script.push_str(restore);
            } else {
                script.push_str("if [[ ! -o rcs ]]; then\n builtin source \"$_rakit_integration_dir/integration.zsh\"\n");
                script.push_str(restore);
                script.push_str("else ZDOTDIR=$_rakit_integration_dir; fi\n");
            }
        (name, script)
    })
}

/// `agent` is the token the remote shell's agent hooks report with. It is not `token`, so
/// programs on the server cannot forge the shell's own markers.
fn remote_bootstrap(token: &str, agent: &str, cwd: Option<&str>) -> String {
    let mut script = cwd.map_or_else(String::new, |path| {
        format!("cd -- {} || exit 1\n", quote(path))
    });
    script.push_str(&include_str!("../ssh-bootstrap.sh").replace("RAKIT_REMOTE_TOKEN", token));
    let prompt = format!(
        "{}\n{}",
        include_str!("../ssh-remote-prompt.sh").replace("RAKIT_REMOTE_TOKEN", token),
        include_str!("../codex/notify-env.sh").replace("RAKIT_NOTIFY_MARKER", agent),
    );
    let bash = format!("{}\n{prompt}", include_str!("../ssh-bash-startup.sh"));
    for (name, body) in zsh_startup(false).chain([("integration.zsh", prompt), ("bashrc", bash)]) {
        script.push_str(&format!(
            "cat >\"$dir/{name}\" <<'RAKIT_SCRIPT' || exit 1\n{body}\nRAKIT_SCRIPT\n"
        ));
    }
    script.push_str(
        "umask \"$saved_umask\"\n\
         case ${SHELL##*/} in\n\
         bash) \"$SHELL\" --rcfile \"$dir/bashrc\" -i;;\n\
         zsh) RAKIT_USER_ZDOTDIR_SET=${ZDOTDIR+1} RAKIT_USER_ZDOTDIR=${ZDOTDIR-} ZDOTDIR=$dir \"$SHELL\" -il;;\n\
         esac\n",
    );
    format!("sh -c {}", quote(&script))
}
