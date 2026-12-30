use super::{Prefs, SettingsPanel, theme};
use gpui::TestAppContext;

#[gpui::test]
fn import_only_updates_the_drawer_that_requested_it(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("theme.json");
    let theme = theme::export(&Default::default(), true).to_string();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Default::default()));
    });
    let (panel, cx) = cx.add_window_view(|window, cx| SettingsPanel::new(window, None, cx));
    for (valid, reopen) in [(true, true), (false, true), (false, false), (true, false)] {
        let contents = if valid { theme.as_str() } else { "invalid" };
        std::fs::write(&path, contents).unwrap();
        panel.update_in(cx, |panel, window, cx| {
            panel.open_themes(window, cx);
            panel.import_theme(window, cx);
            if reopen {
                panel.cancel_picker(window, cx);
                if valid {
                    panel.open_themes(window, cx);
                } else {
                    panel.open_background(window, cx);
                }
            }
        });
        cx.simulate_path_prompt_response(|_| Some(vec![path.clone()]));
        cx.run_until_parked();
        panel.update_in(cx, |panel, window, cx| {
            let prefs = &Prefs::get(cx).settings;
            assert_eq!(
                prefs.custom_dark.is_some() || prefs.custom_light.is_some(),
                valid && !reopen
            );
            assert_eq!(panel.error.is_some(), !valid && !reopen);
            panel.cancel_picker(window, cx);
        });
    }
}
