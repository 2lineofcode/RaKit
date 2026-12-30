//! Settings field bindings and row layout using the shared UI controls.

use super::*;

/// A control that has no effect until another setting changes.
pub(super) fn disabled(control: AnyElement, unused: bool) -> AnyElement {
    if !unused {
        return control;
    }
    div()
        .opacity(0.55)
        .child(div().occlude().child(control))
        .into_any_element()
}

/// The dialog's text field.
pub(super) fn field(
    input: &Entity<InputState>,
    label: impl Into<SharedString>,
    theme: Theme,
    window: &Window,
    cx: &App,
) -> Div {
    crate::ui::text_field(input, label, None, Vec::new(), window, cx, theme)
}

impl SettingsPanel {
    pub(super) fn row(
        &mut self,
        theme: Theme,
        label: &'static str,
        note: impl Into<SharedString>,
        control: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let note: SharedString = note.into();
        let label = t(label);
        let revealed = self.reveal.is_some_and(|(name, _)| t(name) == label);
        let pending = self
            .reveal
            .is_some_and(|(name, pending)| pending && t(name) == label);
        let panel = cx.entity().downgrade();
        let scroll = self.scroll.clone();
        div()
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(20.))
            .px(px(16.))
            .py(px(10.))
            .rounded(px(crate::ui::CARD_RADIUS))
            .when(revealed, |row| row.bg(rgb(theme.accent_soft)))
            .child(
                div()
                    .min_w_0()
                    .child(div().child(label))
                    .when(!note.is_empty(), |text| {
                        text.child(
                            div()
                                .mt(px(5.))
                                .max_w(px(440.))
                                .text_size(ui_text(11.))
                                .line_height(ui_text(16.))
                                .text_color(rgb(theme.muted))
                                .child(note),
                        )
                    }),
            )
            .child(control)
            .when(pending, |row| {
                // Scroll the row into the middle once its place is known.
                row.child(
                    canvas(
                        move |bounds, window, _| {
                            let view = scroll.bounds();
                            let mut offset = scroll.offset();
                            let below = bounds.bottom() - view.bottom();
                            if below > px(0.) {
                                offset.y -= below + view.size.height / 3.;
                                offset.y = offset.y.max(-scroll.max_offset().y);
                                scroll.set_offset(offset);
                            }
                            window.on_next_frame(move |_, cx| {
                                let _ = panel.update(cx, |this, cx| {
                                    if let Some(reveal) = &mut this.reveal {
                                        reveal.1 = false;
                                    }
                                    cx.notify();
                                });
                            });
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .into_any_element()
    }

    /// A box showing the current option; clicking lists the others.
    pub(super) fn select(
        &self,
        choices: &[Choice],
        id: &'static str,
        width: f32,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(choice) = choices.iter().find(|choice| choice.id == id) else {
            return div().into_any_element();
        };
        let name = choice
            .options
            .iter()
            .find(|(option, _)| *option == choice.value)
            .map_or_else(|| choice.value.to_string(), |(_, name)| name.clone());
        let open = self.menu.as_ref().is_some_and(|menu| menu.id == id);
        let bounds = self.bounds.clone();
        let bar = &Prefs::get(cx).settings.menu_bar;
        let inactive = match id {
            LATENCY_HOST => !bar.enabled,
            "/systray/networkSpeedUpdateSeconds" => !bar.enabled || !bar.network_speed,
            "/systray/fontSize" => !bar.has_item(),
            _ => false,
        };
        if inactive {
            return disabled(
                crate::ui::value_button(id, name, false, theme)
                    .w(px(width))
                    .into_any_element(),
                true,
            );
        }
        crate::ui::value_button(id, name, open, theme)
            .w(px(width))
            .child(
                canvas(
                    move |painted, _, _| {
                        bounds.borrow_mut().insert(id, painted);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.open_menu(id, window, cx)))
            .into_any_element()
    }

    pub(super) fn options_menu(
        &self,
        choices: &[Choice],
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let id = menu.id;
        let choice = choices.iter().find(|choice| choice.id == id)?;
        let anchor = *self.bounds.borrow().get(id)?;
        let rows = choice
            .options
            .iter()
            .enumerate()
            .map(|(index, (option, name))| {
                let chosen = *option == choice.value;
                crate::ui::menu_item(
                    ("option", index),
                    name.clone(),
                    chosen,
                    index == menu.highlighted,
                    theme,
                )
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if let Some(menu) = &mut this.menu
                        && menu.highlighted != index
                    {
                        menu.highlighted = index;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.pick(id, index, window, cx)))
            });
        let list = crate::ui::menu(theme)
            .min_w(anchor.size.width)
            .track_scroll(&menu.scroll)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .children(rows);
        Some(
            deferred(
                anchored()
                    .position(anchor.bottom_left() + point(px(0.), px(3.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(list.menu_in("settings-options")),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    pub(super) fn number(
        &self,
        pointer: &str,
        label: &'static str,
        theme: Theme,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let Some(at) = NUMBERS.iter().position(|field| field.pointer == pointer) else {
            return div().into_any_element();
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                field(&self.numbers[at], label, theme, window, cx)
                    .w(px(76.))
                    .on_mouse_down_out(self.blur_on_press(&self.numbers[at])),
            )
            .child(
                div()
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.muted))
                    .child(NUMBERS[at].unit),
            )
            .into_any_element()
    }

    /// GPUI keeps a field focused on an outside press; RaKit commits it then.
    pub(super) fn blur_on_press(
        &self,
        input: &Entity<InputState>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        let input = input.clone();
        let focus = self.focus.clone();
        move |_, window, cx| {
            if input.focus_handle(cx).is_focused(window) {
                focus.focus(window, cx);
            }
        }
    }

    pub(super) fn range(
        &self,
        slider: &Entity<SliderState>,
        unit: &'static str,
        theme: Theme,
        cx: &App,
    ) -> AnyElement {
        let value = slider.read(cx).value().start().round();
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .w(px(166.))
            .child(
                div().flex_1().child(
                    Slider::new(slider)
                        .bg(rgb(theme.accent))
                        .text_color(rgb(theme.panel)),
                ),
            )
            .child(
                div()
                    .min_w(px(36.))
                    .flex()
                    .justify_end()
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.muted))
                    .child(format!("{value}{unit}")),
            )
            .into_any_element()
    }

    pub(super) fn check(
        &self,
        choices: &[Choice],
        id: &'static str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(choice) = choices.iter().find(|choice| choice.id == id) else {
            return div().into_any_element();
        };
        let bar = &Prefs::get(cx).settings.menu_bar;
        if cfg!(target_os = "macos")
            && !bar.has_item()
            && matches!(id, "/general/closeToTray" | "/general/hideFromDock")
        {
            return crate::ui::toggle(id, false, theme).into_any_element();
        }
        let on = choice.value == Value::Bool(true);
        if matches!(
            id,
            "/terminal/externalAgents" | "/terminal/notifyExternalAgents"
        ) && self.data.is_none()
        {
            return disabled(crate::ui::toggle(id, false, theme).into_any_element(), true);
        }
        if (id == "/terminal/notifyExternalAgents" && !Prefs::get(cx).settings.external_agents)
            || (id == "/systray/networkSpeed" && !bar.enabled)
            || (id.starts_with("/systray/popupSections/") && !bar.has_item())
        {
            return disabled(crate::ui::toggle(id, on, theme).into_any_element(), true);
        }
        crate::ui::toggle(id, on, theme)
            .on_click(cx.listener(move |this, _, _, cx| this.set(id, (!on).into(), cx)))
            .into_any_element()
    }

    pub(super) fn swatches(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let current = Prefs::get(cx).settings.accent.clone();
        div()
            .flex()
            .gap(px(6.))
            .children(ACCENTS.into_iter().map(|(name, _, dark, light)| {
                let chosen = current == name;
                div()
                    .id(name)
                    .w(px(25.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(26.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_2()
                            .border_color(rgba(if chosen { (theme.text << 8) | 0xff } else { 0 }))
                            .child(div().size(px(18.)).rounded_full().bg(rgb(if theme.dark {
                                dark
                            } else {
                                light
                            }))),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set("/general/accentColor", name.into(), cx)
                    }))
            }))
            .into_any_element()
    }

    pub(super) fn radios(
        &self,
        choices: &[Choice],
        id: &'static str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(choice) = choices.iter().find(|choice| choice.id == id) else {
            return div().into_any_element();
        };
        div()
            .flex()
            .gap(px(14.))
            .children(
                choice
                    .options
                    .iter()
                    .enumerate()
                    .map(|(index, (option, name))| {
                        let chosen = *option == choice.value;
                        let option = option.clone();
                        div()
                            .id(("radio", index))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .cursor_pointer()
                            .child(
                                div()
                                    .size(px(13.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(if chosen {
                                        theme.accent
                                    } else {
                                        theme.control_border
                                    }))
                                    .children(chosen.then(|| {
                                        div().size(px(7.)).rounded_full().bg(rgb(theme.accent))
                                    })),
                            )
                            .child(name.clone())
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.set(id, option.clone(), cx)),
                            )
                    }),
            )
            .into_any_element()
    }

    /// RaKit's sample of the composer below the input type.
    pub(super) fn input_example(&self, theme: Theme, cx: &App) -> Option<AnyElement> {
        let settings = &Prefs::get(cx).settings;
        let chip = |glyph: &'static str, text: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .px(px(7.))
                .h(px(22.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(theme.control_border))
                .bg(rgb(theme.control))
                .text_size(ui_text(11.))
                .text_color(rgb(theme.secondary))
                .child(icon(glyph, 12., theme.secondary))
                .child(text)
        };
        Some(
            div()
                .px(px(12.))
                .pb(px(12.))
                .pt(px(8.))
                .child(
                    div()
                        .mb(px(5.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(t("Input example")),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap(px(9.))
                        .min_h(px(66.))
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(px(5.))
                        .border_1()
                        .border_color(rgb(theme.line))
                        .bg(rgb(theme.panel))
                        .when(settings.terminal_input == TerminalInput::Rakit, |sample| {
                            sample.child(
                                div()
                                    .flex()
                                    .gap(px(6.))
                                    .child(chip("folder", "~/Projects/RaKit"))
                                    .child(chip("git-branch", "main"))
                                    .child(chip("file", "3 · +24 −6")),
                            )
                        })
                        .child(
                            div()
                                .font_family(SharedString::from(Prefs::get(cx).terminal_font(cx)))
                                .text_size(px(f32::from(settings.font_size)))
                                .text_color(rgb(theme.muted))
                                .child(if settings.terminal_input != TerminalInput::Rakit {
                                    self.prompt_preview
                                        .as_ref()
                                        .and_then(|(_, text)| text.clone())
                                        .unwrap_or_else(|| t("Loading…").to_owned())
                                } else {
                                    t("Enter a command…").to_owned()
                                }),
                        ),
                )
                .into_any_element(),
        )
    }
}
