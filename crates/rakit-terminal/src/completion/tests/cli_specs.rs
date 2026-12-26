// Ported from RaKit `completion/cli_specs/tests.rs`.
use super::*;
fn context(words: &[&str], prefix: &str) -> Plan {
    query(
        &words
            .iter()
            .map(|word| word.to_string())
            .collect::<Vec<_>>(),
        prefix,
        false,
    )
    .unwrap()
    .unwrap()
}
#[test]
fn every_bundled_record_is_readable_metadata() {
    for name in catalog().unwrap().keys() {
        assert!(load(name).unwrap().is_some(), "Missing metadata: {name}");
    }
}
#[test]
fn catalog_routes_git_ping_nested_commands_and_option_values_without_running_tools() {
    assert!(catalog().unwrap().len() >= 680);
    let git = context(&["git"], "");
    assert!(
        git.candidates
            .iter()
            .any(|item| item.value == "add" && item.label.contains("index"))
    );
    assert!(git.candidates.iter().any(|item| item.value == "push"));
    assert!(
        context(&["git"], "ush")
            .candidates
            .iter()
            .any(|item| item.value == "push")
    );
    assert!(
        context(&["git"], "sh").candidates[0]
            .value
            .starts_with("sh")
    );
    assert!(
        context(&["git", "log"], "oneline")
            .candidates
            .iter()
            .any(|item| item.value == "--oneline")
    );
    assert!(
        context(&["git"], "ckot")
            .candidates
            .iter()
            .any(|item| item.value == "checkout")
    );
    assert!(
        context(&["git"], "CHK")
            .candidates
            .iter()
            .any(|item| item.value == "checkout")
    );
    assert!(
        context(&["git", "log"], "--oln")
            .candidates
            .iter()
            .any(|item| item.value == "--oneline")
    );
    assert!(context(&["git"], "[").candidates.is_empty());
    assert!(!git.files && !git.directories);
    let ping = context(&["ping"], "");
    assert!(
        ping.candidates
            .iter()
            .any(|item| item.value == "-c" && item.label.contains("count"))
    );
    assert!(ping.candidates.iter().all(|item| item.kind == "option"));
    let count = context(&["ping", "-c"], "");
    assert!(count.candidates.is_empty() && !count.files);
    assert!(
        context(&["git", "remote"], "a")
            .candidates
            .iter()
            .any(|item| item.value == "add")
    );
    assert!(context(&["git", "add"], "").files);
    assert!(
        context(&["git", "log"], "--on")
            .candidates
            .iter()
            .any(|item| item.value == "--oneline")
    );
    assert!(
        context(&["npm"], "in")
            .candidates
            .iter()
            .any(|item| item.value == "install")
    );
    assert!(
        context(&["docker"], "im")
            .candidates
            .iter()
            .any(|item| item.value == "image")
    );
    assert!(
        context(&["cargo"], "bu")
            .candidates
            .iter()
            .any(|item| item.value == "build")
    );
    assert!(
        context(&["kubectl"], "ge")
            .candidates
            .iter()
            .any(|item| item.value == "get")
    );
    assert!(
        query(&["unknown-tool".into()], "", false)
            .unwrap()
            .is_none()
    );
    assert!(query(&["git\0".into()], "", false).is_err());
}

#[test]
fn nested_commands_keep_the_wrapper_and_use_only_owned_shell_context() {
    assert!(context(&["env"], "gi").commands);
    assert!(context(&["env", "FIRST=one", "SECOND=two"], "gi").commands);
    assert!(context(&["env", "FIRST.ONE=one"], "gi").commands);
    assert!(!context(&["env"], "FIRST=one").commands);
    assert!(!context(&["env", "PATH=/other"], "gi").commands);
    assert!(context(&["command", "-v", "git"], "ping").commands);
    for (words, git_start) in [
        (&["env", "FIRST=one", "SECOND=two", "git", "switch"][..], 3),
        (&["sudo", "-u", "alice", "git", "switch"][..], 3),
        (
            &[
                "command",
                "--",
                "env",
                "FIRST=one",
                "/usr/bin/git",
                "switch",
            ][..],
            4,
        ),
    ] {
        let plan = context(words, "feature");
        assert_eq!(plan.git_start, Some(git_start), "{words:?}");
        assert_eq!(plan.refs, Some(RefScope::LocalBranches), "{words:?}");
    }
    assert!(
        context(&["env", "FIRST=one", "make"], "in")
            .makefile
            .is_some()
    );
    assert!(
        query(&["sudo".into(), "unlisted-utility".into()], "file", false)
            .unwrap()
            .is_none()
    );
    for words in [
        &["env", "GIT_DIR=/other", "git", "switch"][..],
        &["env", "-C", "/other", "git", "switch"][..],
        &["env", "-i", "git", "switch"][..],
        &["sudo", "-D", "/other", "git", "switch"][..],
    ] {
        let plan = context(words, "feature");
        assert!(plan.refs.is_none() && plan.git_start.is_none(), "{words:?}");
    }
    assert!(
        context(&["env", "MAKEFILES=/other", "make"], "in")
            .makefile
            .is_none()
    );
    assert!(
        context(&["env", "GIT_DIR=/other", "git"], "sw")
            .candidates
            .iter()
            .any(|candidate| candidate.value == "switch")
    );
}

#[test]
fn attached_short_options_route_values_using_the_active_catalog() {
    for (words, fragment, value) in [
        (&["make"][..], "-I./src", "./src"),
        (&["make"][..], "-kI./src", "./src"),
        (&["make", "-l"][..], "-I./src", "./src"),
        (&["env", "A=1", "make"][..], "-I./src", "./src"),
        (&["make"][..], "-I~/literal", "~/literal"),
    ] {
        let plan = context(words, fragment);
        assert_eq!(&fragment[plan.short_prefix..], value);
        assert!(
            plan.directories && plan.makefile.is_none(),
            "{words:?} {fragment}"
        );
    }
    for (words, fragment) in [
        (&["make"][..], "-I"),
        (&["make"][..], "-qI"),
        (&["make"][..], "-zI./src"),
        (&["make", "--"][..], "-I./src"),
    ] {
        assert_eq!(
            context(words, fragment).short_prefix,
            0,
            "{words:?} {fragment}"
        );
    }
    let jobs = context(&["make"], "-j4");
    assert_eq!(jobs.short_prefix, 2);
    assert!(!jobs.files && !jobs.directories && jobs.candidates.is_empty());
    let separated = context(&["make", "-I"], "-I");
    assert_eq!(separated.short_prefix, 0);
    assert!(separated.directories);
    assert!(context(&["make", "-I./src"], "in").makefile.is_some());
}

#[test]
fn cd_keeps_directory_enumeration_alongside_static_arguments() {
    for (words, prefix) in [
        (&["cd"][..], ""),
        (&["cd"][..], "Example"),
        (&["cd", "--"][..], ""),
    ] {
        let plan = context(words, prefix);
        assert!(plan.directories && !plan.files && !plan.commands);
        assert!(plan.cdpath);
    }
    assert!(
        context(&["cd"], "")
            .candidates
            .iter()
            .any(|item| item.value == "~")
    );
    assert!(!context(&["cd"], "-").cdpath);
    assert!(!context(&["cd", "first"], "second").cdpath);
    assert!(context(&["command", "cd"], "Example").cdpath);
    assert!(!context(&["env", "CDPATH=elsewhere", "cd"], "Example").cdpath);
}

#[test]
fn git_branch_sources_follow_positional_and_option_argument_context() {
    for (words, prefix, expected) in [
        (&["git", "checkout"][..], "feature/", true),
        (&["git", "switch"][..], "", true),
        (&["git", "merge"][..], "", true),
        (&["git", "rebase", "--onto"][..], "", true),
        (&["git", "log"][..], "", true),
        (&["git", "diff"][..], "", true),
        (&["git", "--no-pager", "checkout"][..], "", true),
        (&["git", "checkout"][..], "--", false),
        (&["git", "switch", "-c"][..], "", false),
        (&["git", "log", "--author"][..], "", false),
        (&["git", "checkout", "--"][..], "", false),
        (&["git", "status"][..], "", false),
        (&["git", "-C", "/different", "checkout"][..], "", false),
    ] {
        assert_eq!(
            context(words, prefix).refs.is_some(),
            expected,
            "{words:?}: {prefix}"
        );
    }
    assert!(context(&["git", "checkout", "--"], "").files);
}

#[test]
fn git_revision_sources_distinguish_switch_creation_detach_and_path_arguments() {
    use crate::completion::git::RefScope::{LocalBranches, Revisions};
    for (words, expected) in [
        (&["git", "switch"][..], Some(LocalBranches)),
        (&["git", "switch", "--detach"][..], Some(Revisions)),
        (&["git", "switch", "-d"][..], Some(Revisions)),
        (&["git", "switch", "-c"][..], None),
        (&["git", "switch", "-c", "new"][..], Some(Revisions)),
        (&["git", "switch", "-cnew"][..], Some(Revisions)),
        (&["git", "switch", "--create=new"][..], Some(Revisions)),
        (
            &["git", "switch", "-c", "new", "--conflict", "merge"][..],
            Some(Revisions),
        ),
        (&["git", "checkout"][..], Some(Revisions)),
        (&["git", "checkout", "--"][..], None),
        (&["git", "checkout", "branch"][..], None),
        (&["git", "checkout", "-b"][..], None),
        (&["git", "checkout", "-b", "new"][..], Some(Revisions)),
        (&["git", "log", "--author"][..], None),
        (&["git", "log", "--author", "Fixture"][..], Some(Revisions)),
        (&["git", "diff"][..], Some(Revisions)),
        (&["git", "merge"][..], Some(Revisions)),
        (&["git", "rebase", "--onto"][..], Some(Revisions)),
        (&["git", "show"][..], Some(Revisions)),
    ] {
        assert_eq!(context(words, "v1-").refs, expected, "{words:?}");
    }
    assert!(context(&["git", "diff"], "v1-").range_starts);
    assert!(!context(&["git", "diff", "--"], "v1-").range_starts);
    assert!(!context(&["git", "log"], "v1-").range_starts);
}

#[test]
fn make_target_completion_keeps_positional_and_option_candidates_separate() {
    let bare = context(&["make"], "in");
    assert!(bare.makefile.is_some() && bare.candidates.is_empty());
    let flags = context(&["make"], "--in");
    assert!(flags.makefile.is_none());
    assert!(
        flags
            .candidates
            .iter()
            .any(|item| item.value == "--include-dir")
    );
    assert!(context(&["make", "-I"], "in").directories);
    assert!(
        context(&["make", "-f", "custom.mk"], "in")
            .makefile
            .is_some()
    );
    assert!(context(&["make", "clean"], "in").makefile.is_some());
    assert!(context(&["make", "--"], "in").makefile.is_some());

    let file = b"include other:mk\ninstall: build\n\tignored: recipe\ninstall-test lint: # check\ninstall: duplicate\nVAR := literal\n%.o: %.c\n.PHONY: install\ndefine ignored\ninside: not-a-rule\nendef\n";
    let names: Vec<_> = make::targets(file, "in")
        .into_iter()
        .map(|item| item.value)
        .collect();
    assert_eq!(names, ["install", "install-test", "lint"]);
    assert!(make::targets(&vec![b'x'; 65537], "").is_empty());
}

#[test]
fn make_selected_file_and_directory_reads_stay_inside_the_session_cwd() {
    use std::{fs, os::unix::fs::symlink};
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("build dir/nested")).unwrap();
    fs::write(root.path().join("build dir/Makefile"), "install-default:\n").unwrap();
    fs::write(
        root.path().join("build dir/nested/custom.mk"),
        "install-custom:\n",
    )
    .unwrap();
    fs::write(outside.path().join("Makefile"), "external:\n").unwrap();
    symlink(outside.path(), root.path().join("outside")).unwrap();
    symlink(outside.path().join("Makefile"), root.path().join("link.mk")).unwrap();
    for (words, request, expected) in [
        (
            &["make", "-C", "build dir"][..],
            "dbuild dir",
            "install-default",
        ),
        (
            &["make", "-Cbuild dir", "-Cnested", "-fcustom.mk"][..],
            "fbuild dir/nested/custom.mk",
            "install-custom",
        ),
        (
            &["make", "--file=nested/custom.mk", "--directory=build dir"][..],
            "fbuild dir/nested/custom.mk",
            "install-custom",
        ),
    ] {
        let source = context(words, "install").makefile.unwrap();
        let paths = make::paths(&source);
        match request.split_at(1) {
            ("f", file) => assert_eq!(paths, [file]),
            (_, directory) => assert!(paths.iter().all(|path| path.starts_with(directory))),
        }
        let data = make::local(root.path().to_str().unwrap(), &source);
        assert_eq!(make::targets(&data, "install")[0].value, expected);
    }
    for words in [
        &["make", "-C", "../outside"][..],
        &["make", "-C", "/tmp"][..],
        &["make", "-C", "$SOURCE"][..],
        &["make", "-f", "-"][..],
        &["make", "-f", "one.mk", "-f", "two.mk"][..],
    ] {
        assert!(context(words, "in").makefile.is_none(), "{words:?}");
    }
    for words in [
        &["make", "-C", "outside"][..],
        &["make", "-f", "link.mk"][..],
    ] {
        let source = context(words, "external").makefile.unwrap();
        assert!(
            make::local(root.path().to_str().unwrap(), &source).is_empty(),
            "{words:?}"
        );
    }
}

#[test]
fn make_multiline_rules_keep_literal_targets_and_skip_recipe_continuations() {
    let file = concat!(
        "install \\\n\tinstall-test \\\n  安装: \\\n  prerequisite\n",
        "\t@echo \\\nnot-a-target: recipe text\n",
        "# Comment \\\nalso-not-a-target: comment text\n",
        "# Two trailing backslashes \\\\\n",
        "next: build\n",
        "include \\\nother:mk\n",
        "DYNAMIC = \\\nnot-an-assignment-target: value\n",
    );
    let names: Vec<_> = make::targets(file.as_bytes(), "")
        .into_iter()
        .map(|item| item.value)
        .collect();
    assert_eq!(names, ["install", "install-test", "安装", "next"]);
    assert_eq!(make::targets(file.as_bytes(), "安")[0].value, "安装");
}

#[test]
fn make_parallelism_flags_leave_the_next_target_in_positional_context() {
    for words in [
        &["make", "-k"][..],
        &["make", "-j"][..],
        &["make", "-j4"][..],
        &["make", "-kj4"][..],
        &["make", "-j", "4"][..],
        &["make", "--jobs"][..],
        &["make", "--jobs=4"][..],
        &["make", "-j", "clean"][..],
        &["make", "-l"][..],
        &["make", "-l", ".5"][..],
        &["make", "--load-average=2.5"][..],
    ] {
        let plan = context(words, "in");
        assert!(
            plan.makefile.is_some() && plan.candidates.is_empty(),
            "{words:?}"
        );
    }
    assert!(context(&["make", "-j"], "").makefile.is_some());
    assert!(context(&["make", "-j"], "4stamp").makefile.is_some());
    assert!(context(&["make", "-j"], "4").makefile.is_none());
    assert!(context(&["make", "-l"], "2.5").makefile.is_none());
    assert!(context(&["make", "-j", "-I"], "inc").directories);
    let jobs = query(&["make".into(), "--jobs".into()], "", true)
        .unwrap()
        .unwrap();
    assert!(jobs.makefile.is_none());
}

#[test]
fn attached_option_values_do_not_fall_back_to_positional_candidates() {
    let plan = |option: &str| {
        query(&["make".into(), option.into()], "in", true)
            .unwrap()
            .unwrap()
    };
    assert!(plan("--include-dir").directories);
    let unknown = plan("--unknown");
    assert!(unknown.candidates.is_empty() && unknown.makefile.is_none() && !unknown.directories);
    assert!(plan("--keep-going").makefile.is_none());
}
