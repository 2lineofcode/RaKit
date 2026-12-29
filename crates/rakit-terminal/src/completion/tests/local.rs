// Ported from RaKit `completion/local.rs`.

use super::*;
use std::fs;

#[test]
fn directory_completion_follows_links_but_keeps_the_link_name() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    fs::create_dir(root.join("target")).unwrap();
    fs::write(root.join("file"), "").unwrap();
    for (target, link) in [
        ("target", "link-dir"),
        ("file", "link-file"),
        ("missing", "link-broken"),
    ] {
        std::os::unix::fs::symlink(target, root.join(link)).unwrap();
    }
    let context = ShellContext {
        cwd: root.to_string_lossy().into(),
        ..Default::default()
    };
    let dirs = complete(&context, "link-", false, true).unwrap();
    assert_eq!(dirs.len(), 1);
    assert_eq!(dirs[0].value, "link-dir/");
    assert!(dirs[0].is_dir);
    let paths = complete(&context, "link-", false, false).unwrap();
    assert!(
        paths
            .iter()
            .any(|candidate| candidate.value == "link-file" && !candidate.is_dir)
    );
    assert!(
        paths
            .iter()
            .any(|candidate| candidate.value == "link-broken" && !candidate.is_dir)
    );
}

#[test]
fn cdpath_lists_relative_candidates_in_shell_order() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    for directory in [
        "cwd/pro-local",
        "cwd/pro-shared",
        "cwd/relative/pro-relative",
        "home/projects/pro-home",
        "absolute/pro-first/subdir",
        "absolute/pro-shared",
    ] {
        fs::create_dir_all(root.join(directory)).unwrap();
    }
    let mut context = ShellContext {
        cwd: root.join("cwd").to_string_lossy().into(),
        home: root.join("home").to_string_lossy().into(),
        cdpath: format!("{}::relative:~/projects:.", root.join("absolute").display()),
        ..Default::default()
    };
    let values = |context: &ShellContext, query| {
        complete_cdpath(context, query)
            .unwrap()
            .into_iter()
            .map(|candidate| candidate.value)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        values(&context, "pro-"),
        [
            "pro-first/",
            "pro-shared/",
            "pro-local/",
            "pro-relative/",
            "pro-home/"
        ]
    );
    assert_eq!(values(&context, "pro-first/su"), ["pro-first/subdir/"]);
    context.cdpath = "missing:relative".into();
    assert_eq!(
        values(&context, "pro-"),
        ["pro-relative/", "pro-local/", "pro-shared/"]
    );
    for explicit in [".", "..", "./pro", "../pro", "/pro", "~/pro"] {
        assert!(!cdpath_eligible(explicit));
    }
}

fn correct_command(
    context: &ShellContext,
    remote: bool,
    command: &str,
    exit: u8,
) -> Option<String> {
    crate::completion::command_hints(context, remote, command, exit, &[], None)
        .into_iter()
        .next()
}

#[test]
fn corrections_use_the_active_shell_and_preserve_simple_arguments() {
    let context = ShellContext {
        commands: [
            "ping", "ping6", "git", "docker", "cargo", "cat", "cut", "bad;cmd",
        ]
        .map(String::from)
        .into(),
        aliases: [("custom-cli".into(), "echo".into())].into(),
        private_functions: vec!["_helper".into()],
        ..Default::default()
    };
    for (input, expected) in [
        ("pingg", "ping"),
        ("pingg -c 3 example.com", "ping -c 3 example.com"),
        ("gti status", "git status"),
        ("dcker ps", "docker ps"),
        ("cargp test", "cargo test"),
        ("custom-clii --version", "custom-cli --version"),
        ("_helpre", "_helper"),
    ] {
        assert_eq!(
            correct_command(&context, true, input, 127).as_deref(),
            Some(expected)
        );
    }
    for input in [
        "ping",
        "pingg; pwd",
        "gti $(pwd)",
        "./gti",
        "badcmd",
        "anything",
    ] {
        assert_eq!(correct_command(&context, true, input, 127), None);
    }
}

#[test]
fn corrections_only_use_local_executables_for_local_sessions() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let context = ShellContext {
        cwd: root.path().to_string_lossy().into(),
        paths: vec![".".into()],
        ..Default::default()
    };
    let tool = root.path().join("my-tool");
    fs::write(&tool, "").unwrap();
    assert_eq!(correct_command(&context, false, "my-tol", 127), None);
    fs::set_permissions(tool, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        correct_command(&context, false, "my-tol", 127).as_deref(),
        Some("my-tool")
    );
    assert_eq!(correct_command(&context, true, "my-tol", 127), None);
}

#[test]
fn subcommand_corrections_follow_cli_specs_and_leave_arguments_alone() {
    let context = ShellContext {
        commands: ["git", "npm", "docker", "cargo"].map(String::from).into(),
        ..Default::default()
    };
    for (input, expected) in [
        ("git statsu", "git status"),
        ("git -C repo  statsu --short", "git -C repo  status --short"),
        ("git remote addd origin url", "git remote add origin url"),
        ("docker biuld .", "docker build ."),
        ("npm isntall lodash", "npm install lodash"),
        ("cargo buidl --release", "cargo build --release"),
    ] {
        assert_eq!(
            correct_command(&context, false, input, 1).as_deref(),
            Some(expected),
            "{input}"
        );
    }
    for input in [
        "git checkout statsu",
        "git status --short",
        "git -- statsu",
        "npm run isntall",
        "git statsu && pwd",
        "git -C statsu status",
    ] {
        assert_eq!(correct_command(&context, true, input, 2), None, "{input}");
    }
    assert_eq!(correct_command(&context, false, "git statsu", 0), None);
}
