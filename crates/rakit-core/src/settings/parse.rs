use super::{persistence::put, *};

impl Settings {
    pub fn load(data: &DataDir) -> Self {
        let shared = data.read_small("settings.json", 8192);
        let Some(native) = data
            .read_small(NATIVE_FILE, 8192)
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
            return shared.map_or_else(Self::default, |text| Self::parse(&text));
        };
        let mut root: Value =
            serde_json::from_str(shared.as_deref().unwrap_or(DEFAULTS)).unwrap_or_default();
        for pointer in NATIVE_KEYS {
            if let Some(value) = native.pointer(pointer) {
                put(&mut root, pointer, value.clone());
            }
        }
        Self::parse(&root.to_string())
    }

    pub fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return settings;
        };
        let string = |path: &str| value.pointer(path).and_then(Value::as_str);
        let number = |path: &str| value.pointer(path).and_then(Value::as_u64);
        if let Some(theme @ ("system" | "dark" | "light")) = string("/general/theme") {
            settings.theme = theme.into();
        }
        if let Some(accent) = string("/general/accentColor") {
            settings.accent = accent.into();
        }
        // A file without `appearance` predates themes and uses the RaKit palettes.
        let appearance = value.pointer("/general/appearance");
        settings.appearance_dark = string("/general/appearance/dark")
            .unwrap_or("rakit-dark")
            .into();
        settings.appearance_light = string("/general/appearance/light")
            .unwrap_or("rakit-light")
            .into();
        settings.custom_dark = appearance.and_then(|a| a.get("customDark")).cloned();
        settings.custom_light = appearance.and_then(|a| a.get("customLight")).cloned();
        if let Some(family) = string("/terminal/fontFamily").filter(|f| FONTS.contains(f)) {
            settings.font_family = family.into();
        }
        if let Some(weight @ (400 | 500 | 700)) = number("/terminal/fontWeight") {
            settings.font_weight = weight as u16;
        }
        if let Some(size @ 10..=24) = number("/terminal/fontSize") {
            settings.font_size = size as u16;
        }
        if let Some(size @ 10..=24) = number("/terminal/notesFontSize") {
            settings.notes_font_size = size as u16;
        }
        if let Some(matching) = value
            .pointer("/terminal/notesMatchTerminal")
            .and_then(Value::as_bool)
        {
            settings.notes_match_terminal = matching;
        }
        if let Some(height) = value
            .pointer("/terminal/lineHeight")
            .and_then(Value::as_f64)
            .filter(|h| (1.0..=2.0).contains(h))
        {
            settings.line_height = height as f32;
        }
        settings.cursor = match string("/terminal/cursorStyle") {
            Some("block") => Cursor::Block,
            Some("underline") => Cursor::Underline,
            _ => settings.cursor,
        };
        if let Some(lines @ 100..=20_000) = number("/terminal/scrollback") {
            settings.scrollback = lines as usize;
        }
        settings.option_as_meta = matches!(
            string("/terminal/optionAsMeta"),
            Some("left" | "right" | "both")
        );
        if let Some(chars) = string("/terminal/wordCharAllowlist")
            .filter(|c| c.len() <= 256 && !c.chars().any(|c| c.is_control() && !c.is_whitespace()))
        {
            settings.word_chars = chars.into();
        }
        if let Some(commands) = string("/terminal/agentCommands")
            .filter(|c| c.len() <= 256 && !c.chars().any(char::is_control))
        {
            settings.agent_commands = commands.into();
        }
        if let Some(sticky) = value
            .pointer("/terminal/stickyHeaders")
            .and_then(Value::as_bool)
        {
            settings.sticky_headers = sticky;
        }
        settings.vertical_tabs = string("/terminal/tabLayout") == Some("vertical");
        settings.vertical_tabs_collapsed = value
            .pointer("/terminal/verticalTabsCollapsed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Some(shown) = value
            .pointer("/terminal/explorerShowHidden")
            .and_then(Value::as_bool)
        {
            settings.explorer_show_hidden = shown;
        }
        if let Some(opacity @ 70..=100) = number("/general/windowOpacity") {
            settings.window_opacity = opacity;
        }
        if let Some(language @ ("en" | "id")) = string("/general/language") {
            settings.language = language.into();
        }
        if let Some(size @ 10..=24) = number("/general/codeEditorFontSize") {
            settings.code_editor_font_size = size as u16;
        }
        if let Some(scale @ 90..=120) = number("/general/uiFontScale") {
            settings.ui_font_scale = scale;
        }
        if let Some(radius @ 0..=100) = number("/general/windowBlurRadius") {
            settings.window_blur_radius = radius;
        }
        settings.window_blur = settings.window_blur_radius > 0;
        if let Some(ligatures) = value
            .pointer("/terminal/fontLigatures")
            .and_then(Value::as_bool)
        {
            settings.ligatures = ligatures;
        }
        if let Some(blink) = value
            .pointer("/terminal/cursorBlink")
            .and_then(Value::as_bool)
        {
            settings.cursor_blink = blink;
        }
        let string = |pointer: &str| value.pointer(pointer).and_then(Value::as_str);
        if let Some(name) = string("/terminal/backgroundAnimation").filter(|name| name.len() <= 40)
        {
            settings.background = name.into();
        }
        if let Some(opacity @ 0..=100) = number("/terminal/backgroundOpacity") {
            settings.background_opacity = opacity;
        }
        settings.background_image = string("/terminal/backgroundImageId").map(str::to_owned);
        if let Some(codex) = value
            .pointer("/terminal/notifications/codex")
            .and_then(Value::as_bool)
        {
            settings.notify_codex = codex;
        }
        if let Some(mode @ ("off" | "highDpi" | "always")) = string("/terminal/thinStrokes") {
            settings.thin_strokes = mode.into();
        }
        settings.quake_enabled = value
            .pointer("/terminal/quake/enabled")
            .and_then(Value::as_bool);
        if let Some(shortcut) = value
            .pointer("/terminal/quake/shortcut")
            .and_then(Value::as_str)
            .filter(|value| value.len() <= 32)
        {
            settings.quake_shortcut = shortcut.into();
        }
        if let Some(width @ 1..=100) = number("/terminal/quake/widthPercent") {
            settings.quake_width = width;
        }
        if let Some(height @ 1..=100) = number("/terminal/quake/heightPercent") {
            settings.quake_height = height;
        }
        settings.terminal_input = match string("/terminal/inputType") {
            Some("shell") => TerminalInput::Ps1,
            Some("raw") => TerminalInput::Raw,
            _ => TerminalInput::Rakit,
        };
        if let Some(enabled) = value
            .pointer("/terminal/notifications/longCommands")
            .and_then(Value::as_bool)
        {
            settings.notify_long_commands = enabled;
        }
        if let Some(seconds @ 1..=86_400) = number("/terminal/notifications/longCommandSeconds") {
            settings.long_command_seconds = seconds;
        }
        let flag = |pointer: &str| value.pointer(pointer).and_then(Value::as_bool);
        let menu = &mut settings.menu_bar;
        // The Linux system tray still supports an application icon.
        menu.enabled = flag("/systray/enabled").unwrap_or(true);
        menu.show_icon = cfg!(target_os = "linux") && flag("/systray/showIcon").unwrap_or(false);
        menu.latency_host =
            string("/systray/latencyHost").and_then(|host| validate_host(host).ok());
        if value.pointer("/systray").is_some_and(Value::is_object) {
            // Older RaKit files use the serde defaults for omitted optional fields.
            menu.network_speed = flag("/systray/networkSpeed").unwrap_or(false);
            menu.sections = [true; 5];
        }
        menu.speed_seconds = number("/systray/networkSpeedUpdateSeconds")
            .filter(|n| (1..=5).contains(n))
            .unwrap_or(menu.speed_seconds);
        menu.font_size = number("/systray/fontSize").filter(|n| (10..=16).contains(n));
        menu.close_to_tray = flag("/general/closeToTray").unwrap_or(menu.close_to_tray);
        menu.hide_from_dock = flag("/general/hideFromDock").unwrap_or(menu.hide_from_dock);
        for ((path, _), enabled) in POPUP_SECTIONS.into_iter().zip(&mut menu.sections) {
            *enabled = flag(path).unwrap_or(*enabled);
        }

        for (path, field, range) in [
            (
                "/ping/intervalSeconds",
                &mut settings.ping_interval_seconds,
                1..=60,
            ),
            (
                "/ping/notificationMisses",
                &mut settings.ping_notification_misses,
                1..=300,
            ),
            (
                "/portScan/timeoutMs",
                &mut settings.port_scan_timeout_ms,
                100..=5000,
            ),
            (
                "/portScan/concurrency",
                &mut settings.port_scan_concurrency,
                1..=128,
            ),
            ("/traceroute/maxHops", &mut settings.trace_max_hops, 1..=30),
            (
                "/traceroute/waitSeconds",
                &mut settings.trace_wait_seconds,
                1..=5,
            ),
        ] {
            if let Some(value) = number(path).filter(|value| range.contains(value)) {
                *field = value;
            }
        }
        if let Some(mode @ ("none" | "left" | "right" | "both")) = string("/terminal/optionAsMeta")
        {
            settings.option_as_meta_mode = mode.into();
        }
        for (pointer, field) in [
            (
                SHOW_TERMINAL_SHORTCUTS,
                &mut settings.show_terminal_shortcuts,
            ),
            ("/ping/notifications", &mut settings.ping_notifications),
            (
                "/ping/resumeOnStartup",
                &mut settings.ping_resume_on_startup,
            ),
            ("/traceroute/saveHistory", &mut settings.trace_save_history),
            ("/terminal/lazyNvm", &mut settings.lazy_nvm),
            ("/terminal/pairBrackets", &mut settings.pair_brackets),
            ("/terminal/agentBar", &mut settings.agent_bar),
            ("/terminal/externalAgents", &mut settings.external_agents),
            (
                "/terminal/notifyExternalAgents",
                &mut settings.notify_external_agents,
            ),
            ("/terminal/smartSelect", &mut settings.smart_select),
            ("/terminal/autosuggestions", &mut settings.autosuggestions),
            (
                "/terminal/completionsWhileTyping",
                &mut settings.completions_while_typing,
            ),
        ] {
            if let Some(on) = flag(pointer) {
                *field = on;
            }
        }
        if let Some(behavior @ ("completions" | "autosuggestions")) =
            string("/terminal/tabBehavior")
        {
            settings.tab_behavior = behavior.into();
        }
        if let Some(animation @ ("off" | "slide" | "fade" | "genie")) =
            string("/terminal/quake/animation")
        {
            settings.quake_animation = animation.into();
        }
        let features = &mut settings.ai_features;
        for (pointer, field) in [
            (AI_SUGGESTIONS, &mut features.suggestions),
            (AI_ASK, &mut features.ask),
            (AI_NOTES, &mut features.notes),
            (AI_SQL, &mut features.sql),
            (AI_COMMIT, &mut features.commit),
        ] {
            if let Some(on) = flag(pointer) {
                *field = on;
            }
        }
        if let Some(text) = string(AI_INSTRUCTIONS).filter(|text| {
            text.len() <= AI_INSTRUCTIONS_LIMIT && !text.chars().any(char::is_control)
        }) {
            features.instructions = text.into();
        }
        let ai_text = |key, max| {
            string(key)
                .filter(|text| text.len() <= max && !text.chars().any(char::is_control))
                .unwrap_or_default()
                .to_owned()
        };
        // A file from before the AI group keeps the defaults.
        let parsed = AiSettings {
            enabled: value
                .pointer("/ai/enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            codex: string("/ai/provider") == Some("codexCli"),
            name: ai_text("/ai/name", 128),
            url: ai_text("/ai/serverUrl", 512),
            model: ai_text("/ai/model", 256),
            codex_model: ai_text("/ai/codexModel", 256),
            effort: match string("/ai/codexReasoningEffort") {
                Some(effort @ ("medium" | "high" | "xhigh" | "max")) => effort.into(),
                _ => "low".into(),
            },
        };
        if value.pointer("/ai").is_some() {
            settings.ai = parsed;
            if settings.ai.codex && value.pointer("/ai/codexModel").is_none() {
                settings.ai.codex_model = settings.ai.model.clone();
            }
        }
        settings
    }
}
