use super::{MAX_PATH, ShellCatalog, ShellContext, SshAuth, SshStage, next_ssh_session};
use std::{path::Path, sync::Arc};

fn update_location(catalog: &mut Arc<ShellCatalog>, cwd: &str, home: &str, cdpath: &str) {
    if catalog.cwd != cwd || catalog.home != home || catalog.cdpath != cdpath {
        let catalog = Arc::make_mut(catalog);
        catalog.cwd = cwd.to_owned();
        catalog.home = home.to_owned();
        catalog.cdpath = cdpath.to_owned();
    }
}

fn prompt_ready(context: &mut ShellContext) {
    context.ssh_startup = None;
    context.busy = false;
    context.kube_requested = None;
    context.kube_label = None;
    context.executing = false;
    context.agent.clear();
    context.prompt_revision = context.prompt_revision.saturating_add(1);
}

pub(super) fn decode(frame: &[u8], context: &mut ShellContext) -> bool {
    if let Some(names) = frame.strip_prefix(b"kube-commands;") {
        if names.len() <= 1024
            && names
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-|".contains(c))
        {
            context.kube_commands = String::from_utf8_lossy(names).into();
        }
        return true;
    }
    if let Some(label) = frame.strip_prefix(b"kube;") {
        if context.kube_requested.is_some() && !context.remote && !context.busy {
            context.kube_label = Some(
                std::str::from_utf8(label)
                    .ok()
                    .filter(|s| s.len() <= 512 && !s.chars().any(char::is_control))
                    .unwrap_or_default()
                    .to_owned(),
            );
        }
        return true;
    }
    if frame == b"ssh-check" {
        context.ssh_stage(SshStage::CheckingConfig);
        return true;
    }
    if frame == b"ssh-opening" {
        context.ssh_stage(SshStage::OpeningConnection);
        return true;
    }
    if matches!(frame, b"ssh-enter" | b"ssh-leave") {
        context.remote = frame == b"ssh-enter";
        if context.remote {
            context.ssh_stage(SshStage::OpeningConnection);
            context.ssh_generation = context.ssh_generation.saturating_add(1);
            context.remote_session = next_ssh_session();
        } else {
            context.remote_session = 0;
            context.ssh_startup = None;
        }
        context.remote_cwd = None;
        context.remote_catalog = Arc::default();
        context.remote_history = None;
        context.remote_history_host = None;
        context.ssh_target = None;
        context.ssh_auth = None;
        context.cwd = None;
        context.agent.clear();
        context.busy = true;
        context.executing = true;
        return true;
    }
    if let Some(target) = frame.strip_prefix(b"ssh-target;") {
        let Ok(target) = std::str::from_utf8(target) else {
            return false;
        };
        let mut fields = target.split('\x1e');
        let (Some(destination), Some(login), Some(port), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return false;
        };
        context.ssh_target = context
            .remote
            .then(|| rakit_core::ssh::Target::parse(destination, login, port))
            .flatten();
        return true;
    }
    if let Some(request) = frame.strip_prefix(b"ssh-auth;") {
        let Ok(request) = std::str::from_utf8(request) else {
            return false;
        };
        let mut fields = request.split('\x1e');
        let (Some(pid), Some(port), Some(request), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return false;
        };
        let (Ok(pid), Ok(port), Ok(request)) = (pid.parse(), port.parse(), request.parse()) else {
            return false;
        };
        context.ssh_auth = context.remote.then_some(SshAuth { pid, port, request });
        return true;
    }
    if frame == b"busy" {
        context.busy = true;
        context.executing = true;
        return true;
    }
    if frame == b"history-default" {
        context.local_history_default = true;
        return true;
    }
    if let Some(path) = frame.strip_prefix(b"history;") {
        let Ok(path) = std::str::from_utf8(path) else {
            return false;
        };
        if path.len() > MAX_PATH || path.chars().any(char::is_control) {
            return false;
        }
        context.local_history_file = Some(path.to_owned());
        return true;
    }
    if let Some(catalog) = frame.strip_prefix(b"catalog;") {
        return decode_catalog(catalog, &mut context.catalog);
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
    update_location(&mut context.catalog, cwd, home, cdpath);
    context.cwd = (!cwd.is_empty()).then(|| cwd.to_owned());
    context.local_cwd.clone_from(&context.cwd);
    context.exit_status = exit_status;
    prompt_ready(context);
    true
}

pub(super) fn decode_remote(frame: &[u8], context: &mut ShellContext) -> bool {
    if !context.remote {
        return false;
    }
    for (prefix, receipt) in [
        (b"input-ready;".as_slice(), &mut context.input_ready),
        (b"input-received;".as_slice(), &mut context.input_received),
        (b"input-done;".as_slice(), &mut context.input_done),
    ] {
        if let Some(id) = frame.strip_prefix(prefix) {
            *receipt = std::str::from_utf8(id).ok().and_then(|id| id.parse().ok());
            return receipt.is_some();
        }
    }
    if frame == b"ssh-shell" {
        context.ssh_stage(SshStage::StartingRemoteShell);
        return true;
    }
    if frame == b"ssh-raw" {
        context.ssh_startup = None;
        return true;
    }
    if frame == b"busy" {
        context.busy = true;
        context.executing = true;
        return true;
    }
    if let Some(catalog) = frame.strip_prefix(b"catalog;") {
        return decode_catalog(catalog, &mut context.remote_catalog);
    }
    if let Some(host) = frame.strip_prefix(b"history-host;") {
        let Some((shell, (user, hostname))) = std::str::from_utf8(host)
            .ok()
            .and_then(|text| text.split_once('\x1e'))
            .and_then(|(shell, text)| Some((shell, text.split_once('\x1e')?)))
        else {
            return false;
        };
        let valid = |field: &str| {
            !field.is_empty() && field.len() <= 256 && !field.chars().any(char::is_control)
        };
        if !matches!(shell, "bash" | "zsh") || !valid(user) || !valid(hostname) {
            return false;
        }
        context.remote_history_host = Some((shell.into(), user.into(), hostname.into()));
        return true;
    }
    if let Some(history) = frame.strip_prefix(b"history;") {
        let Some((kind, file)) = std::str::from_utf8(history)
            .ok()
            .and_then(|text| text.split_once('\x1e'))
        else {
            return false;
        };
        if !matches!(kind, "bash" | "zsh")
            || file.len() > MAX_PATH
            || file.chars().any(char::is_control)
        {
            return false;
        }
        context.remote_history = (!file.is_empty()).then(|| (kind == "zsh", file.to_owned()));
        return true;
    }
    let Some((cwd, rest)) = std::str::from_utf8(frame)
        .ok()
        .and_then(|text| text.strip_prefix("ready;"))
        .and_then(|text| text.split_once('\x1e'))
    else {
        return false;
    };
    let (home, rest) = rest.split_once('\x1e').unwrap_or(("", rest));
    let (cdpath, status) = rest.split_once('\x1e').unwrap_or(("", rest));
    let Ok(status) = status.parse::<u8>() else {
        return false;
    };
    let valid_path = |value: &str| {
        value.len() <= MAX_PATH
            && Path::new(value).is_absolute()
            && !value.chars().any(char::is_control)
    };
    if !valid_path(cwd) || !home.is_empty() && !valid_path(home) {
        return false;
    }
    // An unusable CDPATH must not cost the prompt.
    let cdpath = if cdpath.len() > MAX_PATH || cdpath.chars().any(char::is_control) {
        ""
    } else {
        cdpath
    };
    update_location(&mut context.remote_catalog, cwd, home, cdpath);
    context.exit_status = context.remote_cwd.as_ref().map(|_| status);
    context.remote_cwd = Some(cwd.to_owned());
    prompt_ready(context);
    true
}

fn decode_catalog(frame: &[u8], catalog: &mut Arc<ShellCatalog>) -> bool {
    let Ok(text) = std::str::from_utf8(frame) else {
        return false;
    };
    let mut parts = text.split('\x1e');
    let mut list = || -> Vec<String> {
        parts
            .next()
            .unwrap_or_default()
            .split_terminator('\x1f')
            .filter(|item| !item.chars().any(char::is_control))
            .map(str::to_owned)
            .collect()
    };
    let (paths, commands, environment_names, aliases) = (list(), list(), list(), list());
    let catalog = Arc::make_mut(catalog);
    catalog.private_functions = commands
        .iter()
        .filter(|name| name.starts_with('_'))
        .cloned()
        .collect();
    // The remote script ends a list it had to cut short with `!`.
    catalog.truncated = commands.iter().any(|name| name == "!");
    catalog.commands = commands
        .into_iter()
        .filter(|name| !name.starts_with('_') && name != "!")
        .collect();
    catalog.paths = paths;
    catalog.environment_names = environment_names;
    catalog.aliases = aliases
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| (pair[0].clone(), pair[1].clone()))
        .collect();
    true
}
