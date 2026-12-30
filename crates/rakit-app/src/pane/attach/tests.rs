use super::{agent::*, clipboard::clipboard_format, upload::*, *};

#[test]
fn worktree_agent_only_accepts_bare_known_names() {
    assert!(is_agent_executable("codex"));
    assert!(is_agent_executable("claude"));
    for name in ["./codex", "claude auth", "codex; exit", "foo", "x\ncodex"] {
        assert!(!is_agent_executable(name));
    }
}

#[test]
fn names_agents_from_process_arguments() {
    assert_eq!(agent_from_process("codex --yolo"), Some("Codex"));
    assert_eq!(agent_from_process("/opt/bin/codex"), Some("Codex"));
    assert_eq!(agent_from_process("codex login"), None);
    assert_eq!(agent_from_process("/bin/zsh -l"), None);
    assert_eq!(
        agent_from_process("node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js"),
        Some("Claude Code")
    );
    assert_eq!(
        agent_from_process("node --no-warnings /x/gemini.js chat"),
        Some("Gemini CLI")
    );
    assert_eq!(agent_from_process("node server.js"), None);
    // A prompt can hold shell operators; the process name still decides.
    assert_eq!(
        agent_from_process("/Users/me/.local/bin/codex fix a & b; c > out"),
        Some("Codex")
    );
}

#[test]
fn server_aliases_and_listed_commands_name_agents() {
    let aliases = HashMap::from([("cc".to_owned(), "claude --resume".to_owned())]);
    let agent = |command| remote_agent(command, &aliases, "aider");
    assert_eq!(agent("cc"), Some("Claude Code"));
    assert_eq!(agent("A=1 aider --model x"), Some("CLI Agent"));
    assert_eq!(agent("bash bin/aider"), Some("CLI Agent"));
    assert_eq!(agent("man aider"), None);
    assert_eq!(agent("ls"), None);
}

#[test]
fn listed_commands_count_as_agents() {
    let list = "aider, my-agent";
    assert_eq!(
        custom_agent("/opt/bin/aider --model x", list),
        Some("CLI Agent")
    );
    assert_eq!(
        custom_agent("bash /Users/me/bin/my-agent", list),
        Some("CLI Agent")
    );
    assert_eq!(custom_agent("vim aider.rs", list), None);
    assert_eq!(custom_agent("aider", ""), None);
}

#[test]
fn remote_agents_get_the_path_they_can_read() {
    assert!(matches!(remote_format("Codex"), PathFormat::FileUrl));
    assert!(matches!(remote_format("OpenCode"), PathFormat::FileUrl));
    assert!(matches!(remote_format("Claude Code"), PathFormat::Path));
    assert!(matches!(remote_format("Aider"), PathFormat::Path));
}

#[test]
fn clipboard_formats_follow_image_kinds() {
    assert!(matches!(clipboard_format(0), Some(ImageFormat::Png)));
    assert!(matches!(clipboard_format(1), Some(ImageFormat::Jpeg)));
    assert!(clipboard_format(6).is_none());
}

#[test]
fn only_direct_agent_launches_are_recognized() {
    for (command, name) in [
        ("codex", "Codex"),
        ("FOO=1 /usr/local/bin/claude --resume", "Claude Code"),
        ("agy", "Antigravity"),
        ("cursor-agent", "Cursor"),
        ("muse", "Muse Code"),
    ] {
        assert_eq!(agent_name(command), Some(name), "{command}");
    }
    for command in [
        "codex login",
        "claude auth",
        "echo codex",
        "codex | cat",
        "codex && ls",
        "vim",
    ] {
        assert_eq!(agent_name(command), None, "{command}");
    }
}

#[test]
fn image_paths_become_bracketed_pastes_without_submitting() {
    let paths: Vec<PathBuf> = ["/a b/é.png", "/a/notes.txt", "relative.png", "/a/\n.png"]
        .map(PathBuf::from)
        .into();
    assert_eq!(
        frames(&paths, PathFormat::FileUrl).unwrap(),
        "\x1b[200~file:///a%20b/%C3%A9.png\x1b[201~"
    );
    assert_eq!(
        frames(&paths, PathFormat::Path).unwrap(),
        "\x1b[200~/a b/é.png\x1b[201~"
    );
    let many: Vec<PathBuf> = (0..17)
        .map(|index| PathBuf::from(format!("/a/{index}.png")))
        .collect();
    assert!(frames(&many, PathFormat::Path).is_none());
    assert!(frames(&paths[1..], PathFormat::Path).is_none());
}

#[test]
fn attachments_must_be_small_regular_image_files() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("a.png");
    std::fs::write(&image, b"png").unwrap();
    assert_eq!(
        path_images(vec![image.clone()]).unwrap(),
        vec![(0, b"png".to_vec())]
    );
    let link = dir.path().join("link.png");
    std::os::unix::fs::symlink(&image, &link).unwrap();
    assert!(read_files(vec![link.clone()]).is_err());
    assert_eq!(read_files(vec![image.clone()]).unwrap()[0].1, b"png");
    assert!(read_files(vec![image.clone(); 17]).is_err());
    assert!(path_images(vec![image.clone(); 17]).is_err());
    let folder = dir.path().join("folder.png");
    std::fs::create_dir(&folder).unwrap();
    let big = dir.path().join("big.png");
    std::fs::File::create(&big)
        .unwrap()
        .set_len(BATCH_LIMIT as u64 + 1)
        .unwrap();
    assert!(read_files(vec![big.clone()]).is_err());
    for path in [link, folder, big, dir.path().join("a.txt")] {
        assert!(path_images(vec![path.clone()]).is_err(), "{path:?}");
    }
}
