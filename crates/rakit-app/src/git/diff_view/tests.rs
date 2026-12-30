use super::{Doc, LINE, Row, diff_rows, highlight, px};

#[test]
fn an_inserted_block_holds_the_other_side_still() {
    let rows = diff_rows::rows("@@ -5,2 +5,4 @@ fn a() {\n x\n+b\n+c\n y\n").unwrap();
    let doc = Doc::new(&rows, true);
    assert_eq!(doc.sides.clone().map(|side| side.len()), [3, 5]);
    assert_eq!(
        (doc.added, doc.removed, doc.changes.clone()),
        (2, 0, vec![2])
    );
    assert_eq!(doc.labels[&0].as_ref(), "↕  4 unchanged lines  ·  fn a() {");
    assert_eq!([doc.line_at(0, 3.), doc.line_at(1, 3.)], [2., 3.]);
    assert_eq!([doc.line_at(0, 4.), doc.line_at(1, 4.)], [2., 4.]);
    assert_eq!(doc.offsets(px(0.), LINE * 30.), [px(0.), px(0.)]);
    assert!(matches!(rows[0], Row::Hunk(_)));
}

#[test]
fn reveals_the_lines_a_patch_leaves_out() {
    let file = "a\nb\nc\nd\nX\nf\ng\nh\ni\nj\n";
    let patch = "@@ -4,5 +4,5 @@\n d\n-e\n+X\n f\n g\n h\n";
    let rows = diff_rows::rows(patch).unwrap();
    assert_eq!(super::hunks::patch_hunk(patch, 0), Some(patch));
    // Three lines follow the change, so there may be more.
    assert_eq!(Doc::new(&rows, false).total, rows.len() + 1);
    let head = super::hunks::revealed(&rows, 0, file).unwrap();
    assert_eq!(head.len(), rows.len() + 3);
    assert_eq!(Doc::new(&head, false).labels[&3].as_ref(), "");
    let all = super::hunks::revealed(&head, head.len(), file).unwrap();
    assert_eq!(all.len(), head.len() + 2);
    assert!(matches!(&all[all.len() - 1],
        Row::Lines(Some(old), Some(new)) if (old.line, new.line) == (10, 10)));
    assert!(super::hunks::revealed(&rows, 0, "other\n").is_none());
}

#[gpui::test]
fn the_panel_reveals_lines_and_stages_one_hunk(cx: &mut gpui::TestAppContext) {
    use crate::git::{GitPanel, Loaded, SessionTarget};
    let repo = tempfile::tempdir().unwrap();
    let cwd = repo.path().to_str().unwrap().to_owned();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("/usr/bin/git")
            .args([
                "-C",
                &cwd,
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@localhost",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let lines: String = (1..=30).map(|line| format!("line {line}\n")).collect();
    git(&["init", "--quiet"]);
    std::fs::write(repo.path().join("a.txt"), &lines).unwrap();
    git(&["add", "a.txt"]);
    git(&["commit", "--quiet", "--no-gpg-sign", "-m", "root"]);
    let changed = lines
        .replace("line 10\n", "ten\n")
        .replace("line 20\n", "twenty\n");
    std::fs::write(repo.path().join("a.txt"), changed).unwrap();

    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::prefs::Prefs::new(Default::default()));
    });
    let (panel, cx) = cx.add_window_view(|window, cx| {
        let mut panel = GitPanel::new(window, cx);
        panel.target = SessionTarget::Local(Some((cwd.clone(), 1)));
        let changes = rakit_terminal::git::status::snapshot(&cwd, &Default::default())
            .unwrap()
            .changes;
        panel.data = Some(Loaded::Changes(changes));
        panel.open_change("a.txt".into(), "modified".into(), cx);
        panel
    });
    cx.run_until_parked();
    let rows = |cx: &mut gpui::VisualTestContext| {
        panel.update(cx, |panel, _| {
            panel.rows.as_ref().as_ref().map_or(0, Vec::len)
        })
    };
    let shown = rows(cx);
    panel.update(cx, |panel, cx| panel.reveal_lines(0, cx));
    cx.run_until_parked();
    assert_eq!(rows(cx), shown + 6);
    panel.update(cx, |panel, cx| panel.stage_hunk(1, cx));
    cx.run_until_parked();
    assert_eq!(panel.update(cx, |panel, _| panel.error.clone()), None);
    let staged = git(&["diff", "--cached"]);
    assert!(staged.contains("+twenty") && !staged.contains("+ten"));
}

#[test]
fn colors_each_side_with_its_own_text() {
    let rows = diff_rows::rows("@@ -1 +1 @@\n-let a = 1;\n+// note\n").unwrap();
    let found = highlight(&rows, "rust");
    let names = found
        .iter()
        .flat_map(|sides| sides.iter().flatten().map(|(_, name)| *name))
        .collect::<Vec<_>>();
    assert!(names.contains(&"keyword") && names.contains(&"comment"));
}
