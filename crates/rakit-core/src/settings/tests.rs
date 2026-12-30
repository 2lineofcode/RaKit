use super::persistence::put;
use super::*;
use serde_json::json;

#[test]
fn shell_profiles_keep_ps1_and_raw_is_opt_in() {
    for (kind, expected) in [
        ("rakit", TerminalInput::Rakit),
        ("shell", TerminalInput::Ps1),
        ("raw", TerminalInput::Raw),
    ] {
        let settings = Settings::parse(&json!({"terminal":{"inputType":kind}}).to_string());
        assert_eq!(settings.terminal_input, expected);
    }
}

/// Every preference the Settings dialog writes must be read back.
#[test]
fn every_written_preference_is_loaded_again() {
    let _test = SETTINGS_WRITE_TEST.lock().unwrap();
    let changes = [
        ("/general/theme", json!("system")),
        ("/general/accentColor", json!("teal")),
        ("/general/language", json!("id")),
        (SHOW_TERMINAL_SHORTCUTS, json!(false)),
        ("/general/closeToTray", json!(false)),
        ("/general/hideFromDock", json!(true)),
        ("/general/windowOpacity", json!(80)),
        ("/general/windowBlurRadius", json!(22)),
        ("/general/codeEditorFontSize", json!(17)),
        ("/general/uiFontScale", json!(110)),
        #[cfg(target_os = "linux")]
        ("/systray/showIcon", json!(true)),
        ("/systray/latencyHost", json!("youtube.com")),
        ("/systray/enabled", json!(false)),
        ("/systray/networkSpeed", json!(false)),
        ("/systray/networkSpeedUpdateSeconds", json!(4)),
        ("/systray/fontSize", json!(14)),
        ("/systray/popupSections/processes", json!(false)),
        ("/systray/popupSections/ping", json!(true)),
        ("/systray/popupSections/ssh", json!(true)),
        ("/systray/popupSections/notes", json!(true)),
        ("/systray/popupSections/database", json!(true)),
        ("/terminal/inputType", json!("shell")),
        ("/terminal/tabLayout", json!("vertical")),
        ("/terminal/stickyHeaders", json!(false)),
        ("/terminal/scrollback", json!(500)),
        ("/terminal/fontFamily", json!("Monaco")),
        ("/terminal/fontWeight", json!(700)),
        ("/terminal/fontSize", json!(18)),
        ("/terminal/lineHeight", json!(1.5)),
        ("/terminal/notesMatchTerminal", json!(true)),
        ("/terminal/notesFontSize", json!(20)),
        ("/terminal/thinStrokes", json!("always")),
        ("/terminal/fontLigatures", json!(false)),
        ("/terminal/cursorStyle", json!("underline")),
        ("/terminal/cursorBlink", json!(false)),
        ("/terminal/lazyNvm", json!(false)),
        ("/terminal/pairBrackets", json!(false)),
        ("/terminal/optionAsMeta", json!("both")),
        ("/terminal/autosuggestions", json!(false)),
        ("/terminal/tabBehavior", json!("autosuggestions")),
        ("/terminal/completionsWhileTyping", json!(true)),
        ("/terminal/smartSelect", json!(false)),
        ("/terminal/wordCharAllowlist", json!("_")),
        ("/terminal/agentBar", json!(false)),
        ("/terminal/agentCommands", json!("aider")),
        ("/terminal/externalAgents", json!(true)),
        ("/terminal/notifyExternalAgents", json!(true)),
        ("/terminal/quake/enabled", json!(false)),
        ("/terminal/quake/shortcut", json!("Ctrl+Alt+F1")),
        ("/terminal/quake/animation", json!("fade")),
        ("/terminal/quake/widthPercent", json!(30)),
        ("/terminal/quake/heightPercent", json!(40)),
        ("/terminal/notifications/codex", json!(false)),
        ("/terminal/notifications/longCommands", json!(false)),
        ("/terminal/notifications/longCommandSeconds", json!(30)),
        ("/ping/intervalSeconds", json!(5)),
        ("/ping/notifications", json!(false)),
        ("/ping/notificationMisses", json!(3)),
        ("/ping/resumeOnStartup", json!(false)),
        ("/portScan/timeoutMs", json!(900)),
        ("/portScan/concurrency", json!(8)),
        ("/traceroute/maxHops", json!(12)),
        ("/traceroute/waitSeconds", json!(3)),
        ("/traceroute/saveHistory", json!(false)),
        (AI_SUGGESTIONS, json!(false)),
        (AI_ASK, json!(false)),
        (AI_NOTES, json!(false)),
        (AI_SQL, json!(false)),
        (AI_COMMIT, json!(false)),
        (AI_INSTRUCTIONS, json!("Jawab dalam Bahasa Indonesia.")),
    ];
    let profile = tempfile::tempdir().unwrap();
    let data = DataDir::new(profile.path(), Some(profile.path())).unwrap();
    std::fs::write(profile.path().join("settings.json"), DEFAULTS).unwrap();
    let mut before = format!("{:?}", Settings::load(&data));
    for (pointer, value) in changes {
        let after = format!("{:?}", update(&data, pointer, value).unwrap());
        assert_ne!(before, after, "{pointer} is saved but not loaded");
        before = after;
    }
}

#[test]
fn invalid_settings_are_set_aside_and_saving_works_again() {
    let _test = SETTINGS_WRITE_TEST.lock().unwrap();
    let profile = tempfile::tempdir().unwrap();
    let data = DataDir::new(profile.path(), Some(profile.path())).unwrap();
    assert!(!recover(&data).unwrap());
    std::fs::write(profile.path().join("settings.json"), "{broken").unwrap();
    assert!(update(&data, "/terminal/fontSize", json!(18)).is_err());
    assert!(recover(&data).unwrap());
    assert!(!recover(&data).unwrap());
    let saved = update(&data, "/terminal/fontSize", json!(18)).unwrap();
    assert_eq!(saved.font_size, 18);
    let kept = std::fs::read_dir(profile.path())
        .unwrap()
        .filter_map(Result::ok)
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("settings.invalid-")
        })
        .unwrap();
    assert_eq!(std::fs::read_to_string(kept.path()).unwrap(), "{broken");
}

#[test]
fn menu_bar_visibility_is_independent_of_close_behavior() {
    let mut menu =
        Settings::parse(r#"{"general":{"closeToTray":false},"systray":{"networkSpeed":true}}"#)
            .menu_bar;
    assert!(!menu.close_to_tray && menu.has_item());
    menu.network_speed = false;
    assert!(!menu.has_item());
    menu.latency_host = Some("localhost".into());
    assert!(menu.has_item());
    menu.enabled = false;
    assert!(!menu.has_item());
    menu.enabled = true;
    assert!(menu.has_item());
}

#[test]
fn menu_bar_reads_and_preserves_legacy_settings() {
    let _test = SETTINGS_WRITE_TEST.lock().unwrap();
    assert_eq!(Settings::parse(DEFAULTS).menu_bar, MenuBar::default());
    let old = Settings::parse(r#"{"systray":{"showIcon":true,"latencyHostId":5,"fontSize":null}}"#)
        .menu_bar;
    assert_eq!(old.latency_host, None);
    assert_eq!(old.show_icon, cfg!(target_os = "linux"));
    for invalid in ["-c", "https://example.org", "a b", ""] {
        let value = json!({"systray":{"latencyHost":invalid}});
        assert!(
            Settings::parse(&value.to_string())
                .menu_bar
                .latency_host
                .is_none()
        );
    }
    assert!(!old.network_speed);
    assert_eq!(old.sections, [true; 5]);

    let profile = tempfile::tempdir().unwrap();
    let data = DataDir::new(profile.path(), Some(profile.path())).unwrap();
    let path = profile.path().join("settings.json");
    assert_eq!(
        Settings::load(&data).menu_bar.latency_host.as_deref(),
        Some("1.1.1.1")
    );
    update(&data, "/systray/latencyHost", Value::Null).unwrap();
    assert_eq!(Settings::load(&data).menu_bar.latency_host, None);
    std::fs::write(&path, DEFAULTS).unwrap();
    update_many(
        &data,
        vec![
            ("/systray/latencyHost", Value::from("example.org")),
            ("/systray/networkSpeedUpdateSeconds", Value::from(5)),
            ("/systray/fontSize", Value::from(16)),
            ("/systray/popupSections/notes", Value::from(true)),
        ],
    )
    .unwrap();
    let saved = Settings::load(&data).menu_bar;
    assert_eq!(saved.latency_host.as_deref(), Some("example.org"));
    assert_eq!(saved.speed_seconds, 5);
    assert_eq!(saved.font_size, Some(16));
    assert_eq!(saved.sections, [true, false, false, true, false]);
    let json: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let defaults: Value = serde_json::from_str(DEFAULTS).unwrap();
    assert_eq!(json["terminal"], defaults["terminal"]);
    assert_eq!(json["systray"]["latencyHost"], "example.org");
}

#[test]
fn ui_font_scale_round_trips_with_legacy_settings() {
    let _test = SETTINGS_WRITE_TEST.lock().unwrap();
    let profile = tempfile::tempdir().unwrap();
    let data = DataDir::new(profile.path(), Some(profile.path())).unwrap();
    let path = profile.path().join("settings.json");
    std::fs::write(
        &path,
        r#"{"general":{"uiFontScale":90,"language":"id"},"terminal":{"fontSize":18}}"#,
    )
    .unwrap();

    assert_eq!(Settings::load(&data).ui_font_scale, 90);
    assert_eq!(Settings::load(&data).language, "id");
    update(&data, "/general/uiFontScale", Value::from(120)).unwrap();

    let saved = Settings::load(&data);
    assert_eq!(saved.ui_font_scale, 120);
    assert_eq!(saved.code_editor_font_size, 13);
    assert_eq!(saved.font_size, 18);
    let json: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(json["general"]["language"], "id");
    for invalid in [89, 121] {
        assert_eq!(
            Settings::parse(&format!(r#"{{"general":{{"uiFontScale":{invalid}}}}}"#)).ui_font_scale,
            100
        );
    }
}

#[test]
fn fresh_and_reset_appearance_match() {
    let fresh = Settings::default();
    let reset = Settings::parse(DEFAULTS);
    assert_eq!(fresh.theme, reset.theme);
    assert_eq!(fresh.theme, "dark");
    assert!(fresh.show_terminal_shortcuts && reset.show_terminal_shortcuts);
    assert_eq!(fresh.accent, reset.accent);
    assert_eq!(fresh.appearance_dark, reset.appearance_dark);
    assert_eq!(fresh.appearance_light, reset.appearance_light);
    assert_eq!(fresh.code_editor_font_size, reset.code_editor_font_size);
    assert_eq!(fresh.line_height, reset.line_height);
    assert_eq!(fresh.thin_strokes, reset.thin_strokes);
    assert_eq!(fresh.cursor, reset.cursor);
    assert_eq!(fresh.scrollback, reset.scrollback);
    assert_eq!(fresh.background, reset.background);
    assert_eq!(fresh.background_opacity, reset.background_opacity);
    assert_eq!(fresh.quake_width, reset.quake_width);
    assert_eq!(fresh.quake_height, reset.quake_height);
}

#[test]
fn invalid_values_fall_back_to_the_defaults() {
    let defaults = Settings::parse(DEFAULTS);
    for (pointer, value) in [
        ("/general/theme", Value::from("other")),
        ("/general/windowOpacity", 69.into()),
        ("/general/windowBlurRadius", 101.into()),
        ("/general/codeEditorFontSize", 9.into()),
        ("/general/codeEditorFontSize", 25.into()),
        ("/general/uiFontScale", 121.into()),
        ("/terminal/fontSize", 25.into()),
        ("/terminal/scrollback", 99.into()),
        ("/terminal/thinStrokes", "auto".into()),
        ("/terminal/fontLigatures", 1.into()),
        ("/terminal/smartSelect", "true".into()),
        ("/terminal/wordCharAllowlist", "😀".repeat(65).into()),
        ("/terminal/wordCharAllowlist", "\u{1b}".into()),
        ("/terminal/quake/widthPercent", 0.into()),
    ] {
        let mut root: Value = serde_json::from_str(DEFAULTS).unwrap();
        put(&mut root, pointer, value);
        let parsed = Settings::parse(&root.to_string());
        assert_eq!(format!("{parsed:?}"), format!("{defaults:?}"), "{pointer}");
    }
}

#[test]
fn choices_round_trip_through_settings_json() {
    let _test = SETTINGS_WRITE_TEST.lock().unwrap();
    let profile = tempfile::tempdir().unwrap();
    let data = DataDir::new(profile.path(), Some(profile.path())).unwrap();
    let saved = update_many(
        &data,
        vec![
            ("/general/language", "id".into()),
            ("/general/windowOpacity", 90.into()),
            ("/terminal/fontSize", 18.into()),
            ("/terminal/thinStrokes", "always".into()),
            ("/terminal/wordCharAllowlist", ".-/日本 \t".into()),
            ("/terminal/quake/widthPercent", 90.into()),
            ("/terminal/quake/animation", "genie".into()),
            ("/terminal/notifications/longCommandSeconds", 30.into()),
        ],
    )
    .unwrap();
    for settings in [saved, Settings::load(&data)] {
        assert_eq!(settings.language, "id");
        assert_eq!(settings.window_opacity, 90);
        assert_eq!(settings.font_size, 18);
        assert_eq!(settings.thin_strokes, "always");
        assert_eq!(settings.word_chars, ".-/日本 \t");
        assert_eq!(settings.quake_width, 90);
        assert_eq!(settings.quake_animation, "genie");
        assert_eq!(settings.long_command_seconds, 30);
    }
}

#[test]
fn failed_updates_keep_both_settings_files() {
    let _guard = SETTINGS_WRITE_TEST
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let data = DataDir::new(dir.path(), Some(dir.path())).unwrap();
    let shared = dir.path().join("settings.json");
    let native = dir.path().join(NATIVE_FILE);
    let original = r#"{"terminal":{"agentBar":true},"unknown":42}"#;
    std::fs::write(&native, original).unwrap();
    std::fs::write(&shared, "{broken").unwrap();
    assert!(
        update_many(
            &data,
            vec![
                ("/terminal/agentBar", json!(false)),
                ("/terminal/fontSize", json!(16))
            ]
        )
        .is_err()
    );
    assert_eq!(std::fs::read_to_string(&native).unwrap(), original);
    std::fs::remove_file(&shared).unwrap();
    std::fs::create_dir(&shared).unwrap();
    assert!(restore(&data).is_err());
    assert_eq!(std::fs::read_to_string(&native).unwrap(), original);
}

#[test]
fn invalid_native_settings_are_preserved() {
    let _guard = SETTINGS_WRITE_TEST
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let data = DataDir::new(dir.path(), Some(dir.path())).unwrap();
    let path = dir.path().join(NATIVE_FILE);
    for bad in ["{broken", "[]", &" ".repeat(8193)] {
        std::fs::write(&path, bad).unwrap();
        assert!(update(&data, "/terminal/agentBar", json!(false)).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), bad);
    }
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink("missing", &path).unwrap();
    assert!(update(&data, "/terminal/agentBar", json!(false)).is_err());
    assert!(path.is_symlink());
}

#[test]
fn failed_native_reset_rolls_back_shared_preferences() {
    let _guard = SETTINGS_WRITE_TEST.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let data = DataDir::new(dir.path(), Some(dir.path())).unwrap();
    let shared = dir.path().join("settings.json");
    std::fs::create_dir(dir.path().join(NATIVE_FILE)).unwrap();
    assert!(restore(&data).is_err());
    assert!(!shared.exists());
    let original = r#"{"terminal":{"fontSize":20}}"#;
    std::fs::write(&shared, original).unwrap();
    assert!(restore(&data).is_err());
    assert_eq!(std::fs::read_to_string(&shared).unwrap(), original);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn failed_native_publish_preserves_shared_settings() {
    use super::persistence::{NativeChange, save, stage};
    let _guard = SETTINGS_WRITE_TEST.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let data = DataDir::new(dir.path(), Some(dir.path())).unwrap();
    let shared = dir.path().join("settings.json");
    std::fs::write(&shared, "{ }").unwrap();
    let next = stage(&data, &json!({"general":{"theme":"dark"}})).unwrap();
    let native = stage(&data, &json!({"terminal":{"agentBar":false}})).unwrap();
    std::fs::create_dir(dir.path().join(NATIVE_FILE)).unwrap();
    assert!(save(&data, Some(next), NativeChange::Replace(native)).is_err());
    assert_eq!(std::fs::read_to_string(shared).unwrap(), "{ }");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}
