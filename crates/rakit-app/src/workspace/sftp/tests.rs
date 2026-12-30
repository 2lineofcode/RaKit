use super::{LEFT, RIGHT, SftpView};
use crate::prefs::Prefs;
use gpui::TestAppContext;
use rakit_core::DataDir;

#[gpui::test]
fn local_panel_keeps_selection_across_focus_changes_and_excludes_hidden_files(
    cx: &mut TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("files");
    std::fs::create_dir(&folder).unwrap();
    for name in ["visible.txt", ".hidden"] {
        std::fs::write(folder.join(name), "").unwrap();
    }
    let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Default::default()));
    });
    let (view, cx) = cx.add_window_view(|window, cx| SftpView::new(data, window, cx));
    cx.executor().allow_parking();
    view.update(cx, |view, cx| view.open_local(true, cx));
    cx.simulate_path_prompt_response(|_| Some(vec![folder.clone()]));
    cx.run_until_parked();
    view.update_in(cx, |view, window, cx| {
        assert_eq!(view.panels[LEFT].names(), ["visible.txt"]);
        view.toggle_hidden(LEFT, cx);
        view.choose(LEFT, "visible.txt", false, false);
        view.choose(LEFT, ".hidden", true, false);
        assert_eq!(view.panels[LEFT].items().len(), 2);
        view.panels[LEFT].list.focus(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("f6");
    cx.run_until_parked();
    view.update_in(cx, |view, window, cx| {
        assert!(view.panels[RIGHT].identity.is_focused(window));
        assert_eq!(view.panels[LEFT].items().len(), 2);
        view.toggle_hidden(LEFT, cx);
        assert_eq!(view.panels[LEFT].items(), ["visible.txt"]);
        assert!(!view.panels[LEFT].selected.contains(".hidden"));
    });
}
