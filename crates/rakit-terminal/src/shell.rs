use portable_pty::CommandBuilder;
use std::{ffi::OsStr, fs, io, path::Path};
use tempfile::TempDir;

const OSC: &str = "\x1b]777;rakit;";
const MAX_PATH: usize = 4096;
const MAX_FRAME: usize = 3 * MAX_PATH + 64;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellContext {
    pub cwd: Option<String>,
    pub busy: bool,
    pub prompt_revision: u64,
    pub exit_status: Option<u8>,
}

/// Terminal output, split at the shell's command boundaries.
pub(crate) enum Chunk<'a> {
    Output(&'a [u8]),
    Busy,
    Ready,
}

pub(crate) struct Integration {
    _directory: TempDir,
    pub(crate) decoder: Decoder,
}

impl Integration {
    pub(crate) fn install(
        command: &mut CommandBuilder,
        user_dotdir: Option<&OsStr>,
    ) -> io::Result<Self> {
        let directory = tempfile::Builder::new().prefix("rakit-shell-").tempdir()?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        for name in [".zshenv", ".zprofile", ".zshrc", ".zlogin"] {
            let mut script = String::new();
            if name == ".zshenv" {
                script.push_str(
                    "typeset -g _rakit_integration_dir=$ZDOTDIR\n\
                     typeset -g _rakit_user_dotdir=${RAKIT_USER_ZDOTDIR-}\n\
                     typeset -g _rakit_user_dotdir_set=${RAKIT_USER_ZDOTDIR_SET:-0}\n\
                     unset RAKIT_USER_ZDOTDIR RAKIT_USER_ZDOTDIR_SET\n",
                );
            }
            let restore = "if [[ $_rakit_user_dotdir_set == 1 ]]; then ZDOTDIR=$_rakit_user_dotdir; else unset ZDOTDIR; fi\n";
            script.push_str(restore);
            script.push_str(&format!("if [[ -r \"${{ZDOTDIR-$HOME}}/{name}\" ]]; then builtin source \"${{ZDOTDIR-$HOME}}/{name}\"; fi\n"));
            script.push_str("_rakit_user_dotdir_set=${+ZDOTDIR}\n_rakit_user_dotdir=${ZDOTDIR-}\n");
            if name == ".zlogin" {
                script.push_str("builtin source \"$_rakit_integration_dir/integration.zsh\"\n");
                script.push_str(restore);
            } else {
                script.push_str("if [[ ! -o rcs ]]; then\n builtin source \"$_rakit_integration_dir/integration.zsh\"\n");
                script.push_str(restore);
                script.push_str("else ZDOTDIR=$_rakit_integration_dir; fi\n");
            }
            fs::write(directory.path().join(name), script)?;
        }
        fs::write(
            directory.path().join("integration.zsh"),
            include_str!("native-shell.zsh").replace("RAKIT_NATIVE_TOKEN", &token),
        )?;
        command.env("RAKIT_USER_ZDOTDIR", user_dotdir.unwrap_or(OsStr::new("")));
        command.env(
            "RAKIT_USER_ZDOTDIR_SET",
            if user_dotdir.is_some() { "1" } else { "0" },
        );
        command.env("ZDOTDIR", directory.path());
        Ok(Self {
            _directory: directory,
            decoder: Decoder::new(&token),
        })
    }
}

pub(crate) struct Decoder {
    prefix: Vec<u8>,
    pending: Vec<u8>,
}

impl Decoder {
    fn new(token: &str) -> Self {
        Self {
            prefix: format!("{OSC}{token};").into_bytes(),
            pending: Vec::new(),
        }
    }

    pub(crate) fn feed(
        &mut self,
        bytes: &[u8],
        mut emit: impl FnMut(Chunk<'_>),
        context: &mut ShellContext,
    ) {
        self.pending.extend_from_slice(bytes);
        let mut pending = self.pending.as_slice();
        while let Some(start) = pending
            .windows(self.prefix.len())
            .position(|part| part == self.prefix)
        {
            emit(Chunk::Output(&pending[..start]));
            pending = &pending[start..];
            let payload = &pending[self.prefix.len()..];
            if let Some(end) = payload.iter().position(|&byte| byte == 7) {
                let frame = &payload[..end];
                if end > MAX_FRAME || !decode(frame, context) {
                    emit(Chunk::Output(&pending[..self.prefix.len() + end + 1]));
                } else if frame == b"busy" {
                    emit(Chunk::Busy);
                } else {
                    emit(Chunk::Ready);
                }
                pending = &payload[end + 1..];
            } else if payload.len() > MAX_FRAME {
                emit(Chunk::Output(&pending[..self.prefix.len()]));
                pending = payload;
            } else {
                let retain = pending.len();
                self.pending.drain(..self.pending.len() - retain);
                return;
            }
        }
        let tail = (1..self.prefix.len().min(pending.len() + 1))
            .rev()
            .find(|&len| pending.ends_with(&self.prefix[..len]))
            .unwrap_or(0);
        emit(Chunk::Output(&pending[..pending.len() - tail]));
        self.pending.drain(..self.pending.len() - tail);
    }

    pub(crate) fn finish(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pending)
    }
}

fn decode(frame: &[u8], context: &mut ShellContext) -> bool {
    if frame == b"busy" {
        context.busy = true;
        return true;
    }
    let Some((cwd, rest)) = std::str::from_utf8(frame)
        .ok()
        .and_then(|frame| frame.strip_prefix("ready;"))
        .and_then(|frame| frame.split_once('\x1e'))
    else {
        return false;
    };
    let (home, rest) = rest.split_once('\x1e').unwrap_or((rest, ""));
    let (cdpath, exit_status) = match rest.split_once('\x1e') {
        Some((cdpath, status)) => {
            let Ok(status) = status.parse::<u8>() else {
                return false;
            };
            (cdpath, Some(status))
        }
        None => (rest, None),
    };
    let valid_text = |path: &str| path.len() <= MAX_PATH && !path.chars().any(char::is_control);
    let valid_path =
        |path: &str| valid_text(path) && (path.is_empty() || Path::new(path).is_absolute());
    if !valid_path(cwd) || !valid_path(home) || !valid_text(cdpath) {
        return false;
    }
    context.cwd = (!cwd.is_empty()).then(|| cwd.to_owned());
    context.busy = false;
    context.exit_status = exit_status;
    context.prompt_revision = context.prompt_revision.saturating_add(1);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoder_preserves_unrelated_bytes_across_every_split() {
        let ready = b"\x1b]777;rakit;test;ready;/tmp\x1e/home\x1e\x07";
        let bad = b"\x1b]777;rakit;test;ready;relative\x1e/home\x1e\x07";
        let partial = b"\x1b]777;rakit;test;bus";
        let input = [
            b"before",
            ready.as_slice(),
            bad.as_slice(),
            b"after",
            partial.as_slice(),
        ]
        .concat();
        for split in 0..=input.len() {
            let mut decoder = Decoder::new("test");
            let mut context = ShellContext::default();
            let mut output = Vec::new();
            for part in [&input[..split], &input[split..]] {
                decoder.feed(
                    part,
                    |chunk| {
                        if let Chunk::Output(bytes) = chunk {
                            output.extend_from_slice(bytes)
                        }
                    },
                    &mut context,
                );
            }
            output.extend(decoder.finish());
            assert_eq!(context.cwd.as_deref(), Some("/tmp"));
            assert!(!context.busy);
            assert_eq!(
                output,
                [b"before", bad.as_slice(), b"after", partial.as_slice()].concat()
            );
        }
    }
}
