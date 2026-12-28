// Ported from RaKit `src-tauri/src/notes/files/tests.rs` (3cab6227).
use super::*;
struct Tree(PathBuf);
impl Tree {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("rakit-vault-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(path.join("notes")).unwrap();
        Self(path)
    }
    fn vault(&self) -> Vault {
        Vault::new(self.0.join("notes"))
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn item(id: i64, kind: Kind) -> Item {
    Item { id, kind }
}

#[test]
fn tray_folders_counts_notes_without_reading_markdown() {
    let tree = Tree::new();
    let mut vault = tree.vault();
    std::fs::create_dir(tree.0.join("notes/Work")).unwrap();
    std::fs::write(tree.0.join("notes/Work/Not yet valid.md"), [0xff]).unwrap();
    std::fs::write(tree.0.join("notes/Inbox.md"), "Draft").unwrap();
    assert_eq!(
        vault.tray_folders().unwrap(),
        [(None, 1), (Some("Work".into()), 1)]
    );
    assert!(vault.workspace().is_err());
}
#[test]
fn markdown_crud_rename_move_reopen_and_trash_preserve_source() {
    let tree = Tree::new();
    let mut vault = tree.vault();
    let folder = vault.folder_save(None, "Work", None).unwrap();
    let mut note = vault.create(None).unwrap();
    note.title = "Plan 猫".into();
    note.body = "# Plan\n\n- [x] done\n".into();
    note = vault.save(&note).unwrap();
    assert_eq!(
        std::fs::read_to_string(tree.0.join("notes/Plan 猫.md")).unwrap(),
        note.body
    );
    assert!(!tree.0.join("notes/Untitled note.md").exists());
    let workspace = vault
        .move_items(&[item(note.id, Kind::Note)], Some(folder.id))
        .unwrap();
    let moved = workspace.notes.iter().find(|n| n.id == note.id).unwrap();
    assert_eq!(moved.folder_id, Some(folder.id));
    // A stale folder field from an old autosave may never undo a structural move.
    note.body.push_str("next");
    note = vault.save(&note).unwrap();
    assert!(!tree.0.join("notes/Plan 猫.md").exists());
    assert_eq!(
        std::fs::read_to_string(tree.0.join("notes/Work/Plan 猫.md")).unwrap(),
        note.body
    );
    let renamed = vault
        .folder_save(Some(folder.id), "Projects", None)
        .unwrap();
    assert_eq!(renamed.id, folder.id);
    let reopened = tree.vault().workspace().unwrap();
    assert_eq!(reopened.notes[0].body, note.body);
    let workspace = vault
        .delete(&[item(folder.id, Kind::Folder), item(note.id, Kind::Note)])
        .unwrap();
    assert!(workspace.notes.is_empty());
    assert!(workspace.folders.is_empty());
    assert!(vault.save(&note).is_err());
    let batch = std::fs::read_dir(tree.0.join("notes/.trash"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(
        std::fs::read_to_string(batch.join("0/Projects/Plan 猫.md")).unwrap(),
        note.body
    );
}
#[test]
fn external_edits_replacements_renames_and_deletions_do_not_get_overwritten() {
    let tree = Tree::new();
    let mut vault = tree.vault();
    let mut note = vault.create(None).unwrap();
    let path = tree.0.join("notes/Untitled note.md");
    std::fs::write(&path, "external").unwrap();
    note.body = "local draft".into();
    assert!(vault.save(&note).unwrap_err().contains("changed on disk"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external");
    let loaded = vault.workspace().unwrap().notes.remove(0);
    assert_eq!(loaded.id, note.id);
    assert_eq!(loaded.body, "external");
    std::fs::rename(&path, tree.0.join("notes/Renamed.md")).unwrap();
    let renamed = vault.workspace().unwrap().notes.remove(0);
    assert_eq!(renamed.id, note.id);
    assert_eq!(renamed.title, "Renamed");
    std::fs::remove_file(tree.0.join("notes/Renamed.md")).unwrap();
    assert!(vault.save(&renamed).is_err());
    assert!(vault.workspace().unwrap().notes.is_empty());
}
#[test]
fn collisions_and_cycles_reject_the_whole_batch() {
    let tree = Tree::new();
    let mut vault = tree.vault();
    let a = vault.folder_save(None, "A", None).unwrap();
    let b = vault.folder_save(None, "B", None).unwrap();
    let child = vault.folder_save(None, "Child", Some(a.id)).unwrap();
    assert!(
        vault
            .move_items(&[item(a.id, Kind::Folder)], Some(child.id))
            .is_err()
    );
    let n1 = vault.create(Some(a.id)).unwrap();
    let n2 = vault.create(Some(a.id)).unwrap();
    let mut collision = vault.create(Some(b.id)).unwrap();
    collision.title = n2.title.clone();
    collision = vault.save(&collision).unwrap();
    assert!(
        vault
            .move_items(
                &[item(n1.id, Kind::Note), item(n2.id, Kind::Note)],
                Some(b.id)
            )
            .is_err()
    );
    assert!(tree.0.join("notes/A/Untitled note.md").exists());
    assert!(tree.0.join("notes/A/Untitled note (2).md").exists());
    assert!(!tree.0.join("notes/B/Untitled note.md").exists());
    let mut duplicate = n1.clone();
    duplicate.title = n2.title;
    assert!(vault.save(&duplicate).is_err());
    assert_eq!(vault.workspace().unwrap().notes.len(), 3);
    assert!(!collision.revision.is_empty());
}
#[test]
fn symlinks_hardlinks_traversal_and_invalid_files_are_bounded() {
    let tree = Tree::new();
    let mut vault = tree.vault();
    std::fs::write(tree.0.join("outside.md"), "secret").unwrap();
    std::os::unix::fs::symlink(tree.0.join("outside.md"), tree.0.join("notes/link.md")).unwrap();
    std::os::unix::fs::symlink(&tree.0, tree.0.join("notes/directory")).unwrap();
    assert!(vault.workspace().unwrap().notes.is_empty());
    let mut note = vault.create(None).unwrap();
    for title in ["../escape", "a/b", "a\\b", "a:b", ".hidden", " spaced "] {
        note.title = title.into();
        assert!(vault.save(&note).is_err(), "{title}");
    }
    note.title = "Good".into();
    note.body = "x".repeat(65537);
    assert!(vault.save(&note).is_err());
    std::fs::hard_link(tree.0.join("outside.md"), tree.0.join("notes/hard.md")).unwrap();
    assert!(vault.workspace().is_err());
    assert_eq!(
        std::fs::read_to_string(tree.0.join("outside.md")).unwrap(),
        "secret"
    );
}
#[test]
fn import_publishes_complete_tree_and_preserves_duplicate_markdown() {
    let tree = Tree::new();
    let source = tree.0.join("Docs/Sub");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("A.md"), "# A").unwrap();
    std::fs::write(source.join("A.MD"), "# Other").unwrap();
    // macOS case-insensitive volumes may expose only one file for A.md/A.MD.
    let mut expected: Vec<_> = std::fs::read_dir(&source)
        .unwrap()
        .map(|file| std::fs::read_to_string(file.unwrap().path()).unwrap())
        .collect();
    let data = crate::notes::import::scan(&tree.0.join("Docs")).unwrap();
    let mut vault = tree.vault();
    let first = vault.import(&data).unwrap();
    assert_eq!(first.notes.len(), data.notes.len());
    let second = vault.import(&data).unwrap();
    assert_eq!(second.notes.len(), data.notes.len() * 2);
    assert!(tree.0.join("notes/Docs/Sub/A.md").exists());
    assert!(tree.0.join("notes/Docs (2)/Sub/A.md").exists());
    let mut bodies: Vec<_> = data.notes.iter().map(|note| note.body.clone()).collect();
    expected.sort();
    bodies.sort();
    assert_eq!(bodies, expected);
}
#[test]
fn capacity_and_failed_import_do_not_publish_partial_trees() {
    let tree = Tree::new();
    let mut vault = tree.vault();
    for i in 0..200 {
        std::fs::write(tree.0.join(format!("notes/{i}.md")), "").unwrap();
    }
    assert!(vault.create(None).is_err());
    let source = tree.0.join("Docs");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("A.md"), "A").unwrap();
    let data = crate::notes::import::scan(&source).unwrap();
    assert!(vault.import(&data).is_err());
    assert!(!tree.0.join("notes/Docs").exists());
}

#[test]
fn import_counts_source_folder_toward_workspace_depth() {
    let tree = Tree::new();
    let mut vault = tree.vault();
    let source = tree.0.join("Docs");
    let deepest = (0..32).fold(source.clone(), |path, _| path.join("sub"));
    std::fs::create_dir_all(&deepest).unwrap();
    let note = deepest.join("A.md");
    std::fs::write(&note, "A").unwrap();
    let data = crate::notes::import::scan(&source).unwrap();
    assert!(vault.check_import(&data).is_err());
    assert!(vault.import(&data).is_err());
    assert!(!tree.0.join("notes/Docs").exists());
    std::fs::rename(&note, deepest.parent().unwrap().join("A.md")).unwrap();
    let data = crate::notes::import::scan(&source).unwrap();
    assert_eq!(vault.import(&data).unwrap().notes.len(), 1);
}

#[test]
fn refresh_uses_client_revision_so_ignored_replies_do_not_hide_changes() {
    let tree = Tree::new();
    let mut vault = tree.vault();
    std::fs::write(tree.0.join("notes/A.md"), "first").unwrap();
    let initial = vault.workspace().unwrap();
    assert!(vault.refresh(Some(&initial.revision)).unwrap().is_none());
    std::fs::write(tree.0.join("notes/A.md"), "external edit").unwrap();
    let ignored = vault.refresh(Some(&initial.revision)).unwrap().unwrap();
    let again = vault.refresh(Some(&initial.revision)).unwrap().unwrap();
    assert_eq!(again.notes[0].body, "external edit");
    assert_eq!(again.revision, ignored.revision);
    assert!(vault.refresh(Some(&again.revision)).unwrap().is_none());
}
#[test]
fn case_only_renames_preserve_note_and_folder_identity() {
    let tree = Tree::new();
    let mut vault = tree.vault();
    let folder = vault.folder_save(None, "Work", None).unwrap();
    let mut note = vault.create(Some(folder.id)).unwrap();
    note.title = "Alpha".into();
    note.body = "body".into();
    note = vault.save(&note).unwrap();
    note.title = "alpha".into();
    let saved = vault.save(&note).unwrap();
    assert_eq!(saved.id, note.id);
    assert_eq!(saved.body, "body");
    let renamed = vault.folder_save(Some(folder.id), "work", None).unwrap();
    assert_eq!(renamed.id, folder.id);
    let loaded = vault.workspace().unwrap();
    assert_eq!(loaded.notes[0].title, "alpha");
    assert_eq!(loaded.folders[0].name, "work");
}

#[test]
fn notes_initialize_without_any_database_and_reject_a_symlink_root() {
    let tree = Tree::new();
    std::fs::remove_dir(tree.0.join("notes")).unwrap();
    let mut vault = tree.vault();
    vault.initialize().unwrap();
    let note = vault.create(None).unwrap();
    assert_eq!(note.title, "Untitled note");
    assert_eq!(std::fs::read_dir(&tree.0).unwrap().count(), 1);
    std::fs::rename(tree.0.join("notes"), tree.0.join("outside")).unwrap();
    std::os::unix::fs::symlink(tree.0.join("outside"), tree.0.join("notes")).unwrap();
    assert!(vault.initialize().and_then(|()| vault.workspace()).is_err());
}
