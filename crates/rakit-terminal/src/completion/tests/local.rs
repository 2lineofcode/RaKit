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
