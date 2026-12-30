use super::{Choice, Group, Target, named, search::fuzzy_items, sources::ssh_item};
use rakit_core::ssh::Host;

#[gpui::test]
fn project_task_search_offers_a_standalone_draft(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let data = rakit_core::DataDir::new(root.path(), Some(root.path())).unwrap();
    std::fs::write(root.path().join("Makefile"), "rakit-check:\n").unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::prefs::Prefs::new(Default::default()));
    });
    let cwd = root.path().to_str().unwrap().to_owned();
    let (palette, cx) = cx.add_window_view(|window, cx| {
        super::Palette::new(data, "rakit-check", Some(cwd), None, window, cx)
    });
    cx.run_until_parked();
    palette.read_with(cx, |palette, cx| {
        let entries = palette.entries(cx);
        assert_eq!(entries.len(), 1);
        assert!(matches!(&entries[0].target, Target::Choice(Choice::Insert(command, true)) if command == "make rakit-check"));
    });
}

#[test]
fn ssh_items_keep_the_vault_id_and_search_relevance() {
    let host = ssh_item(Host {
        id: 42,
        label: "Git Checkout".into(),
        address: "git.example.test".into(),
        username: "dev".into(),
        port: Some(2222),
        ..Host::default()
    });
    assert_eq!(host.detail, "dev@git.example.test:2222");
    assert_eq!(host.category, Some("SSH"));
    assert!(matches!(host.target, Target::Choice(Choice::Ssh(42))));

    let groups = [Group {
        label: "SSH",
        items: vec![
            named(
                "action:other",
                "Gather archived network logs",
                "terminal",
                Choice::Terminal,
            ),
            host,
        ],
    }];
    let matches = fuzzy_items(&groups, "gco");
    assert_eq!(matches.len(), 2);
    assert_eq!(matches[0].key, "ssh:42");
}

#[gpui::test]
fn recent_keys_still_resolve_to_their_original_actions(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let data = rakit_core::DataDir::new(root.path(), Some(root.path())).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::prefs::Prefs::new(Default::default()));
    });
    let (palette, cx) =
        cx.add_window_view(|window, cx| super::Palette::new(data, "", None, None, window, cx));
    palette.update(cx, |palette, cx| {
        #[cfg(target_os = "linux")]
        {
            let items = palette.groups(cx);
            assert!(
                items
                    .iter()
                    .flat_map(|group| &group.items)
                    .any(|item| item.key == "page:ipscan"
                        && matches!(item.target, Target::Choice(Choice::Network(3))))
            );
        }
        palette.recent = ["page:terminal", "action:split-right", "page:ports"]
            .map(String::from)
            .into();
        let recent = palette.groups(cx).remove(0).items;
        assert_eq!(recent.len(), 3);
        assert!(matches!(recent[0].target, Target::Choice(Choice::Terminal)));
        assert!(matches!(
            recent[1].target,
            Target::Choice(Choice::SplitRight)
        ));
        assert!(matches!(
            recent[2].target,
            Target::Choice(Choice::Network(4))
        ));
    });
}
