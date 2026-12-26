// Cases from RaKit `src-tauri/src/terminal/explorer/{tests,content}.rs`.
use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};

fn fixture() -> (tempfile::TempDir, String) {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().to_str().unwrap().to_owned();
    (fixture, root)
}

#[test]
fn size_counts_nested_regular_files_without_following_symlinks() {
    let (fixture, root) = fixture();
    let folder = fixture.path().join("folder");
    fs::create_dir_all(folder.join("nested")).unwrap();
    fs::write(folder.join(".hidden"), b"abc").unwrap();
    fs::write(folder.join("nested/file"), b"de").unwrap();
    symlink(&root, folder.join("link")).unwrap();
    let stopped = AtomicBool::new(false);
    let folder = format!("{root}/folder");
    assert_eq!(size(&root, &folder, &stopped), Ok((5, false)));
    assert_eq!(
        size(&root, &format!("{folder}/.hidden"), &stopped),
        Ok((3, false))
    );
    assert!(size(&root, &format!("{folder}/link"), &stopped).is_err());
    stopped.store(true, Ordering::Release);
    assert_eq!(size(&root, &folder, &stopped), Ok((0, true)));
}

#[test]
fn tree_and_preview_are_bounded_literal_and_read_only() {
    let (fixture, root) = fixture();
    fs::create_dir(fixture.path().join("Folder")).unwrap();
    let name = "日本 $(touch MARKER).txt";
    fs::write(fixture.path().join(name), "<script>literal</script>\n").unwrap();
    fs::write(fixture.path().join(".hidden"), "hidden").unwrap();
    symlink("/etc/passwd", fixture.path().join("link")).unwrap();
    let listing = list(&root, &root).unwrap();
    assert!(
        listing
            .entries
            .iter()
            .any(|e| e.name == "Folder" && e.is_dir)
    );
    assert!(listing.entries.iter().any(|e| e.name == ".hidden"));
    assert!(
        listing
            .entries
            .iter()
            .any(|e| e.name == "link" && e.symlink)
    );
    assert!(preview(&root, &format!("{root}/link")).is_err());
    assert!(preview(&root, "/etc/passwd").is_err());
    assert!(list(&root, &format!("{root}/../")).is_err());
    let value = preview(&root, &format!("{root}/{name}")).unwrap();
    assert_eq!(value.text, "<script>literal</script>\n");
    assert!(!fixture.path().join("MARKER").exists());
    assert!(preview(&root, &root).is_err());
    assert!(decode_preview(vec![0, 1, 2]).is_err());
    assert!(decode_preview(vec![0xff]).is_err());
    let mut bytes = vec![b'x'; TEXT_LIMIT - 1];
    bytes.extend_from_slice("日".as_bytes());
    let value = decode_preview(bytes).unwrap();
    assert!(value.truncated);
    assert_eq!(value.text.len(), TEXT_LIMIT - 1);
    for index in 0..510 {
        fs::write(fixture.path().join(format!("file-{index}")), "").unwrap();
    }
    let listing = list(&root, &root).unwrap();
    assert!(listing.limited);
    assert_eq!(listing.entries.len(), LIMIT);
}

#[test]
fn file_search_matches_literal_paths_and_skips_symlinks() {
    let (fixture, root) = fixture();
    let dir = fixture.path();
    fs::create_dir_all(dir.join("sub/deep")).unwrap();
    fs::create_dir_all(dir.join(".hidden")).unwrap();
    fs::write(dir.join("sub/deep/LOCAL.md"), "").unwrap();
    fs::write(dir.join(".hidden/LOCAL.md"), "").unwrap();
    fs::write(dir.join("sub/deep/日本 $(touch MARKER)[x].txt"), "").unwrap();
    symlink("sub", dir.join("linked")).unwrap();
    let stopped = AtomicBool::new(false);
    let found = |query: &str, hidden| search(&root, query, hidden, &stopped);
    assert_eq!(found("local.md", true).unwrap().entries.len(), 2);
    assert_eq!(found("local.md", false).unwrap().entries.len(), 1);
    assert_eq!(found("sub/deep/local", true).unwrap().entries.len(), 1);
    assert_eq!(found("$(touch MARKER)[x]", true).unwrap().entries.len(), 1);
    assert!(!dir.join("MARKER").exists());
    assert!(found("not found", true).unwrap().entries.is_empty());
    for query in ["", " ", "x\ny", &"日".repeat(86)] {
        assert!(found(query, true).is_err());
    }
    for index in 0..510 {
        fs::write(dir.join(format!("match-{index}")), "").unwrap();
    }
    let result = found("match-", false).unwrap();
    assert_eq!(result.entries.len(), LIMIT);
    assert!(result.limited);
    stopped.store(true, Ordering::Release);
    assert!(found("local", true).is_err());
}

#[test]
fn edits_preserve_content_permissions_and_line_endings_and_reject_unsafe_targets() {
    let (fixture, root) = fixture();
    let path = fixture.path().join("edit.txt");
    let file = path.to_str().unwrap();
    fs::write(&path, "old\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    save(&root, file, "old\n", "日本 $(touch MARKER)\n\n").unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "日本 $(touch MARKER)\n\n"
    );
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert!(
        save(&root, file, "old\n", "overwrite")
            .unwrap_err()
            .contains("changed on disk")
    );
    assert!(save(&root, file, "", &"x".repeat(TEXT_LIMIT + 1)).is_err());
    assert!(save(&root, file, "", "\0").is_err());

    fs::write(&path, "one\r\ntwo\r\n").unwrap();
    let shown = preview(&root, file).unwrap().text;
    assert_eq!(shown, "one\ntwo\n");
    save(&root, file, &shown, "one\nthree\n").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"one\r\nthree\r\n");

    symlink(&path, fixture.path().join("link")).unwrap();
    assert!(save(&root, &format!("{root}/link"), "", "bad").is_err());
    assert!(save(&root, &root, "", "bad").is_err());
    fs::hard_link(&path, fixture.path().join("hardlink")).unwrap();
    assert!(
        save(&root, file, "one\nthree\n", "overwrite")
            .unwrap_err()
            .contains("hard links")
    );
    assert!(!fixture.path().join("MARKER").exists());
    assert!(
        !fs::read_dir(&root)
            .unwrap()
            .flatten()
            .any(|e| { e.file_name().to_string_lossy().starts_with(".rakit-") })
    );
}

#[test]
fn file_actions_are_literal_exclusive_and_scoped() {
    let (fixture, root) = fixture();
    let name = "日本 $(literal).txt";
    create(&root, &root, name).unwrap();
    assert!(create(&root, &root, name).is_err());
    let file = format!("{root}/{name}");
    fs::write(fixture.path().join("existing"), "other").unwrap();
    let stamp = identity(&root, &file).unwrap().0;
    assert!(rename(&root, &file, "existing", &stamp).is_err());
    assert_eq!(
        fs::read_to_string(fixture.path().join("existing")).unwrap(),
        "other"
    );
    assert!(rename(&root, &file, "renamed", "stale").is_err());
    rename(&root, &file, "renamed", &stamp).unwrap();
    assert!(!Path::new(&file).exists());
    for name in ["", "..", "a/b", "bad\nname"] {
        assert!(create(&root, &root, name).is_err(), "{name:?}");
    }
    assert!(rename(&root, "/etc/passwd", "x", &stamp).is_err());
    let stopped = AtomicBool::new(false);
    assert!(trash(&root, &root, &stamp, &stopped).is_err());
    symlink("/tmp", fixture.path().join("link")).unwrap();
    assert!(trash(&root, &format!("{root}/link"), &stamp, &stopped).is_err());
}

#[test]
fn content_search_handles_literal_regex_case_and_line_endings() {
    let (fixture, root) = fixture();
    let dir = fixture.path();
    fs::create_dir(dir.join("nested")).unwrap();
    fs::write(
        dir.join("nested/source.txt"),
        "skip\r\n\r\n😀 Te.st test\rlast te.st",
    )
    .unwrap();
    fs::write(dir.join(".hidden"), "te.st").unwrap();
    fs::write(dir.join("binary"), b"te.st\x00").unwrap();
    symlink(dir.join(".hidden"), dir.join("link")).unwrap();
    let stopped = AtomicBool::new(false);
    let scan =
        |query: &str, case, regex| content_search(&root, query, case, regex, false, &stopped);
    let literal = scan("te.st", false, false).unwrap();
    assert_eq!(
        literal
            .matches
            .iter()
            .map(|hit| hit.line)
            .collect::<Vec<_>>(),
        [3, 4]
    );
    assert_eq!(scan("^last te.st$", true, true).unwrap().matches[0].line, 4);
    assert!(scan("[", false, true).is_err());
    fs::write(dir.join("many"), "needle\n".repeat(LIMIT + 1)).unwrap();
    let many = scan("needle", false, false).unwrap();
    assert_eq!(many.matches.len(), LIMIT);
    assert!(many.limited);
    stopped.store(true, Ordering::Release);
    assert!(scan("needle", false, false).is_err());
}

#[test]
fn palette_search_skips_hidden_and_git_ignored_files_from_the_active_subdirectory() {
    let (fixture, _) = fixture();
    let dir = fixture.path();
    for folder in ["src/deps", "src/.cache", "src/docs"] {
        fs::create_dir_all(dir.join(folder)).unwrap();
    }
    for name in [
        "src/deps/README.md",
        "src/.cache/README.md",
        "src/.README.md",
        "src/README.md",
        "src/docs/README.md",
    ] {
        fs::write(dir.join(name), "").unwrap();
    }
    let cwd = dir.join("src");
    let cwd = cwd.to_str().unwrap();
    let stopped = AtomicBool::new(false);
    let names = || {
        let found = palette_search(cwd, "readme", &stopped).unwrap();
        found
            .entries
            .into_iter()
            .map(|e| e.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names().len(), 3);
    assert!(
        std::process::Command::new("/usr/bin/git")
            .args(["init", "-q"])
            .current_dir(dir)
            .status()
            .unwrap()
            .success()
    );
    fs::write(dir.join(".gitignore"), "deps/\n").unwrap();
    assert_eq!(names(), ["README.md", "docs/README.md"]);
}

#[test]
fn rename_and_delete_refuse_an_entry_that_changed_since_it_was_selected() {
    let (fixture, root) = fixture();
    let path = fixture.path().join("kept.txt");
    let file = path.to_str().unwrap();
    fs::write(&path, "selected").unwrap();
    let (selected, is_dir) = identity(&root, file).unwrap();
    assert!(!is_dir);
    // Another process replaces the file under the same name.
    fs::write(fixture.path().join("next"), "replacement").unwrap();
    fs::rename(fixture.path().join("next"), &path).unwrap();
    let stopped = AtomicBool::new(false);
    for error in [
        rename(&root, file, "moved", &selected),
        trash(&root, file, &selected, &stopped),
    ] {
        assert!(error.unwrap_err().contains("changed"));
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), "replacement");
    assert!(!fixture.path().join("moved").exists());
}

#[test]
fn palette_search_leaves_out_ignored_files_and_folders() {
    let mut entries: Vec<Entry> = ["kept.rs", "build/out.rs", "secret.env", "building.rs"]
        .map(|name| Entry {
            name: name.into(),
            path: format!("/srv/{name}"),
            is_dir: false,
            symlink: false,
        })
        .into();
    retain_unignored(&mut entries, "build/\0secret.env\0");
    let names: Vec<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, ["kept.rs", "building.rs"]);
}
