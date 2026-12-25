// Ported from RaKit `src-tauri/src/notes/tests/import_tests.rs` (3cab6227).
use super::*;
struct Tree(std::path::PathBuf);
impl Tree {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("rakit-notes-import-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(path.join("Docs/Work")).unwrap();
        Self(path)
    }
    fn root(&self) -> std::path::PathBuf {
        self.0.join("Docs")
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn import_scan_preserves_markdown_tree_and_never_follows_links() {
    let tree = Tree::new();
    let root = tree.root();
    std::fs::write(root.join("Alpha.md"), "# Alpha\n").unwrap();
    std::fs::write(root.join("Work/Task.MD"), "\u{feff}Task **body**").unwrap();
    std::fs::write(root.join("large.md"), vec![b'x'; 65537]).unwrap();
    std::fs::write(root.join("bad.md"), [0xff]).unwrap();
    std::fs::write(root.join("null.md"), b"a\0b").unwrap();
    std::fs::write(root.join(".hidden.md"), "secret").unwrap();
    std::fs::write(root.join("image.png"), "image").unwrap();
    std::fs::write(tree.0.join("outside.md"), "outside").unwrap();
    std::os::unix::fs::symlink(tree.0.join("outside.md"), root.join("link.md")).unwrap();
    std::os::unix::fs::symlink(&tree.0, root.join("linked-folder")).unwrap();
    let data = scan(&root).unwrap();
    assert_eq!(data.notes.len(), 2);
    assert_eq!(data.notes[0].title, "Alpha");
    assert_eq!(data.notes[1].title, "Task");
    assert_eq!(data.notes[1].body, "Task **body**");
    assert_eq!(data.folders[data.notes[1].folder].name, "Work");
    assert_eq!(data.folders[1].parent, Some(0));
    assert_eq!(data.skipped_count, 5);
    assert_eq!(
        std::fs::read_to_string(root.join("Work/Task.MD")).unwrap(),
        "\u{feff}Task **body**"
    );
    assert!(std::fs::read_to_string(tree.0.join("outside.md")).unwrap() == "outside");
}
#[test]
fn ignores_empty_and_non_markdown_folders_but_keeps_note_ancestors() {
    let tree = Tree::new();
    for index in 0..150 {
        let folder = tree.root().join(format!("empty-{index}"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("image.png"), "not markdown").unwrap();
    }
    std::fs::create_dir_all(tree.root().join("Work/Nested")).unwrap();
    std::fs::write(tree.root().join("Work/Nested/Kept.md"), "# Kept").unwrap();
    let data = scan(&tree.root()).unwrap();
    assert_eq!(data.notes.len(), 1);
    assert_eq!(
        data.folders
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Docs", "Work", "Nested"]
    );
    assert_eq!(data.folders[2].parent, Some(1));
    assert_eq!(data.notes[0].folder, 2);
    for index in 0..101 {
        let folder = tree.root().join(format!("filled-{index}"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("note.md"), "x").unwrap();
    }
    assert!(
        scan(&tree.root())
            .err()
            .unwrap()
            .contains("100 Markdown folders")
    );
}
#[test]
fn scan_and_import_gate_enforce_bounds_without_partial_writes() {
    let tree = Tree::new();
    std::fs::write(tree.root().join("boundary.md"), vec![b'a'; 65536]).unwrap();
    assert_eq!(scan(&tree.root()).unwrap().notes[0].body.len(), 65536);
    for index in 0..200 {
        std::fs::write(tree.root().join(format!("note-{index}.md")), "x").unwrap();
    }
    assert!(scan(&tree.root()).err().unwrap().contains("200 notes"));
}
