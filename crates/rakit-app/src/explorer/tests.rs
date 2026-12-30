use super::{Explorer, Prefs};
use gpui::{AppContext, TestAppContext};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[gpui::test]
fn switching_roots_discards_pending_work_but_keeps_uploads(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    for path in [&first, &second] {
        std::fs::create_dir(path).unwrap();
    }
    std::fs::write(first.join("old.txt"), "old").unwrap();
    std::fs::write(second.join("new.txt"), "new").unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Default::default()));
    });
    let mut tree = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let explorer = cx.new(|cx| Explorer::new(window, cx));
        tree = Some(explorer.clone());
        gpui_kit::base::Root::new(explorer, window, cx)
    });
    let tree = tree.unwrap();
    cx.executor().allow_parking();
    let upload = Arc::new(AtomicBool::new(false));
    let next = second.to_string_lossy().into_owned();
    cx.update(|window, cx| {
        tree.update(cx, |tree, cx| {
            tree.set_root(Some(first.to_string_lossy().into_owned()), window, cx);
            let listing = tree.scope.clone();
            tree.uploading = Some(upload.clone());
            tree.set_finding(true, window, cx);
            tree.find
                .update(cx, |input, cx| input.set_value("old", window, cx));
            tree.find_files(cx);
            let search = tree.seeking.as_ref().unwrap().0.clone();
            tree.run(
                window,
                cx,
                |_, _, _| Ok(()),
                |_, _, _, _| panic!("late result"),
            );
            let request = tree.stop.clone();
            tree.set_remote_root(None, true, window, cx);
            assert!(tree.ssh_context && tree.root.is_none());
            assert!(listing.load(Ordering::Acquire));
            assert!(request.load(Ordering::Acquire));
            assert!(search.load(Ordering::Acquire));
            assert!(!upload.load(Ordering::Acquire));
            assert!(tree.saved_tree().is_none());
            tree.set_root(Some(next.clone()), window, cx);
        })
    });
    cx.run_until_parked();
    tree.read_with(cx, |tree, _| {
        assert!(!tree.ssh_context && !tree.loading);
        assert!(tree.found.is_none() && tree.matches.is_none());
        assert_eq!(tree.listings.len(), 1);
        assert_eq!(tree.listings[&next].entries[0].name, "new.txt");
        assert!(!upload.load(Ordering::Acquire));
    });
    tree.update_in(cx, |tree, window, cx| tree.focus.focus(window, cx));
    cx.simulate_keystrokes("end");
    tree.read_with(cx, |tree, _| {
        assert_eq!(tree.selected.as_ref().unwrap().name, "new.txt")
    });
    cx.simulate_keystrokes("left");
    tree.read_with(cx, |tree, _| {
        assert_eq!(tree.selected.as_ref().unwrap().path, next)
    });
}
