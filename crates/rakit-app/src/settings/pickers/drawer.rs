use super::*;

impl SettingsPanel {
    /// Choices left by the search, as ids in list order.
    pub(super) fn filtered(&self, cx: &App) -> Vec<(String, String)> {
        let Some(picker) = &self.picker else {
            return Vec::new();
        };
        let query = picker.query.read(cx).value().trim().to_lowercase();
        let mut all: Vec<(String, String)> = match &picker.kind {
            Kind::Themes { presets, .. } => presets
                .iter()
                .map(|preset| (preset.id.clone(), preset.name.clone()))
                .collect(),
            Kind::Background { .. } => crate::background::choices()
                .into_iter()
                .map(|(key, name)| (key.into(), t(name).into()))
                .collect(),
        };
        // A to Z, with RaKit's own theme and the photo first, and Off last.
        all.sort_by_cached_key(|(id, name)| {
            let rank = match id.as_str() {
                "custom" => 0,
                "off" => 2,
                _ if name.starts_with("RaKit") => 0,
                _ => 1,
            };
            (rank, name.to_lowercase())
        });
        all.into_iter()
            .filter(|(_, name)| name.to_lowercase().contains(&query))
            .collect()
    }

    pub(super) fn selected(&self, cx: &App) -> String {
        let settings = &Prefs::get(cx).settings;
        match self.picker.as_ref().map(|picker| &picker.kind) {
            Some(Kind::Themes { dark: true, .. }) => settings.appearance_dark.clone(),
            Some(Kind::Themes { .. }) => settings.appearance_light.clone(),
            _ => crate::background::resolve(&settings.background).into(),
        }
    }

    pub(super) fn reveal_choice(&mut self, cx: &App) {
        let selected = self.selected(cx);
        let at = self.filtered(cx).iter().position(|(id, _)| *id == selected);
        if let (Some(picker), Some(at)) = (&self.picker, at) {
            picker.scroll.scroll_to_item(at);
        }
    }

    pub(super) fn choose(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(picker) = &self.picker else {
            return;
        };
        let settings = &mut cx.global_mut::<Prefs>().settings;
        match picker.kind {
            Kind::Themes { dark: true, .. } => settings.appearance_dark = id,
            Kind::Themes { .. } => settings.appearance_light = id,
            Kind::Background { .. } => settings.background = id,
        }
        self.preview(cx);
    }

    fn step_choice(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.custom.is_some())
        {
            return;
        }
        cx.stop_propagation();
        let list = self.filtered(cx);
        if list.is_empty() {
            return;
        }
        let selected = self.selected(cx);
        let count = list.len();
        let next = match list.iter().position(|(id, _)| *id == selected) {
            Some(at) => (at + if forward { 1 } else { count - 1 }) % count,
            None if forward => 0,
            None => count - 1,
        };
        if let Some(picker) = &self.picker {
            picker.scroll.scroll_to_item(next);
        }
        self.choose(list[next].0.clone(), cx);
    }

    /// The drawer over the right edge of the window.
    pub(in crate::settings) fn picker(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(dialog) = &self.picker.as_ref()?.crop {
            return Some(self.crop_dialog(dialog, theme, window, cx));
        }
        let themes = matches!(self.picker.as_ref()?.kind, Kind::Themes { .. });
        let (title, body) = if themes {
            (t("Themes"), self.theme_body(theme, window, cx))
        } else {
            (
                t("Terminal Background"),
                self.background_body(theme, window, cx).into_any_element(),
            )
        };
        let width = px(300.).min(window.viewport_size().width - px(56.));
        let drawer = div()
            .id("picker")
            .occlude()
            .w(width)
            .h_full()
            .flex()
            .flex_col()
            .p(px(14.))
            .rounded(px(ui::CARD_RADIUS))
            .bg(rgb(theme.terminal.background))
            .shadow_lg()
            .font_family(".SystemUIFont")
            .text_size(ui_text(12.))
            .line_height(ui_text(17.))
            .text_color(rgb(theme.text))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step_choice(false, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step_choice(true, cx)))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb(px(10.))
                    .child(heading("color-mode", title, theme))
                    .child(
                        icon_button("picker-close", "x", t("Close"), theme).on_click(
                            cx.listener(|this, _, window, cx| this.cancel_picker(window, cx)),
                        ),
                    ),
            )
            .children(self.error.clone().map(|error| {
                div()
                    .mb(px(8.))
                    .text_color(rgb(theme.warning))
                    .child(rakit_core::i18n::translate(&error))
            }))
            .child(body)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .pt(px(12.))
                    .child(button("picker-cancel", t("Cancel"), theme).on_click(
                        cx.listener(|this, _, window, cx| this.cancel_picker(window, cx)),
                    ))
                    .child(primary_button("picker-apply", t("Apply"), theme).on_click(
                        cx.listener(|this, _, window, cx| this.apply_picker(window, cx)),
                    )),
            );
        Some(
            div()
                .id("picker-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .justify_end()
                .p(px(ui::GAP))
                .bg(rgba(0x0000_0022))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.cancel_picker(window, cx)),
                )
                .child(drawer.drawer_in("picker-drawer"))
                .into_any_element(),
        )
    }
}

pub(super) fn choice_row(
    index: usize,
    id: String,
    name: String,
    chosen: bool,
    theme: Theme,
    cx: &mut Context<SettingsPanel>,
) -> Stateful<Div> {
    ui::list_row(("choice", index), chosen, theme)
        .justify_between()
        .gap(px(10.))
        .min_h(px(36.))
        .px(px(10.))
        .py(px(6.))
        .child(div().flex_1().min_w_0().truncate().child(name))
        .on_click(cx.listener(move |this, _, _, cx| this.choose(id.clone(), cx)))
}

/// The drawer's search box.
pub(super) fn search(
    input: &Entity<InputState>,
    label: &'static str,
    theme: Theme,
    window: &Window,
    cx: &App,
) -> Div {
    ui::text_field(input, label, Some("search"), Vec::new(), window, cx, theme)
}

pub(super) fn choice_list(scroll: &ScrollHandle, rows: Vec<Stateful<Div>>) -> impl IntoElement {
    div()
        .id("choice-list")
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .gap(px(4.))
        .overflow_y_scroll()
        .track_scroll(scroll)
        .children(rows)
}
