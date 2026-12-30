use super::*;

impl Workspace {
    pub(super) fn start_rename(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        let name = self.tabs[index].name.clone().unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("Use automatic title"))
                .default_value(name)
        });
        let events = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.finish_rename(true, window, cx);
            }
        });
        input.focus_handle(cx).focus(window, cx);
        input.update(cx, |input, cx| input.select_all(window, cx));
        self.menu = None;
        self.rename = Some(Rename {
            tab: id,
            input,
            _events: events,
        });
        cx.notify();
    }

    fn finish_rename(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        if save && let Some(index) = self.index_of(rename.tab) {
            let name: String = rename
                .input
                .read(cx)
                .value()
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim()
                .chars()
                .take(80)
                .collect();
            // An empty name goes back to following the folder.
            self.tabs[index].name = (!name.is_empty()).then_some(name);
        }
        self.focus_active(window, cx);
    }

    pub(in crate::workspace) fn rename_dialog(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rename = self.rename.as_ref()?;
        let theme = Prefs::get(cx).theme;
        let dialog = crate::ui::dialog(theme)
            .w(px(400.))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.finish_rename(false, window, cx);
            }))
            // Workspace shortcuts wait until the dialog is gone.
            .capture_action(|_: &CloseTab, _, cx| cx.stop_propagation())
            .capture_action(|_: &crate::workspace::ClosePane, _, cx| cx.stop_propagation())
            .on_mouse_down_out(
                cx.listener(|this, _, window, cx| this.finish_rename(false, window, cx)),
            )
            .child(
                crate::ui::dialog_header("pencil", t("Rename tab"), theme).child(
                    crate::ui::dialog_close("rename-dismiss", theme).on_click(
                        cx.listener(|this, _, window, cx| this.finish_rename(false, window, cx)),
                    ),
                ),
            )
            .child(crate::ui::dialog_field(
                t("Tab name"),
                crate::ui::text_field(
                    &rename.input,
                    t("Tab name"),
                    None,
                    Vec::new(),
                    window,
                    cx,
                    theme,
                )
                .h(px(32.)),
                theme,
            ))
            .child(
                crate::ui::dialog_footer(theme)
                    .child(
                        crate::ui::dialog_button(
                            "rename-cancel",
                            t("Cancel"),
                            crate::ui::Kind::Plain,
                            true,
                            theme,
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| {
                                this.finish_rename(false, window, cx)
                            }),
                        ),
                    )
                    .child(
                        crate::ui::dialog_button(
                            "rename-save",
                            t("Save"),
                            crate::ui::Kind::Primary,
                            true,
                            theme,
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.finish_rename(true, window, cx)),
                        ),
                    ),
            );
        Some(
            crate::ui::scrim()
                .child(dialog.dialog_in("rename-dialog"))
                .into_any_element(),
        )
    }
}
