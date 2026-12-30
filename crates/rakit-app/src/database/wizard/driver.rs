use super::*;

impl DatabaseView {
    fn focus_wizard_driver(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(wizard) = self.wizard()
            && wizard.search.focus_handle(cx).is_focused(window)
            && !wizard.search.read(cx).is_composing()
            && let Some(first) =
                (0..DRIVERS.len()).find(|&driver| wizard.matches_driver(driver, cx))
        {
            if !wizard.matches_driver(wizard.driver, cx) {
                wizard.select_driver(first);
            }
            wizard.picked = true;
            wizard.driver_focus[wizard.driver].focus(window, cx);
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn move_driver_focus(
        &mut self,
        index: usize,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let Some(wizard) = self.wizard() else {
            return;
        };
        let mut matching =
            (0..DRIVERS.len()).filter(|&candidate| wizard.matches_driver(candidate, cx));
        let next = match event.keystroke.key.as_str() {
            "home" => matching.next(),
            "end" => matching.next_back(),
            "left" | "up" => matching.rfind(|&candidate| candidate < index),
            "right" | "down" => matching.find(|&candidate| candidate > index),
            _ => return,
        };
        wizard.select_driver(next.unwrap_or(index));
        wizard.picked = true;
        wizard.driver_focus[wizard.driver].focus(window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn driver_picker(
        &self,
        wizard: &Wizard,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let matches = (0..DRIVERS.len()).any(|driver| wizard.matches_driver(driver, cx));
        let mut list = div()
            .id("database-driver-list")
            .role(Role::Group)
            .aria_label(t("Connection type"))
            .max_h((window.viewport_size().height - px(300.)).max(px(96.)))
            .min_h(px(120.))
            .overflow_y_scroll()
            .flex()
            .flex_wrap()
            .content_start()
            .gap(px(8.));
        list = if matches {
            list = list.child(
                div()
                    .w_full()
                    .text_size(ui_text(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.secondary))
                    .child(t(CATEGORY)),
            );
            for (index, engine) in DRIVERS.into_iter().enumerate() {
                if !wizard.matches_driver(index, cx) {
                    continue;
                }
                let driver = driver_label(index);
                let picked = wizard.picked && index == wizard.driver;
                let mark = driver_logo(engine, 22.);
                let detail = if engine.is_some() {
                    "Connect to a server over the network"
                } else if cfg!(target_os = "linux") {
                    "Open a local database file"
                } else {
                    "Open a database file on this Mac"
                };
                let card=ui::choice_card_with(("database-driver",index),mark,driver,t(detail),picked,theme)
                    .aria_label(driver)
                    .aria_toggled(if picked {Toggled::True} else {Toggled::False})
                    .flex_1().min_w(px(200.))
                    .track_focus(&wizard.driver_focus[index])
                    .on_key_down(cx.listener(move |view,event:&KeyDownEvent,window,cx|{
                        view.move_driver_focus(index,event,window,cx)
                    }))
                    .on_click(cx.listener(move |view,event:&ClickEvent,window,cx|{
                        if let Some(wizard)=view.wizard(){
                            wizard.select_driver(index);
                            wizard.picked=true;
                        }
                        let enter=matches!(event,ClickEvent::Keyboard(key) if key.button==KeyboardButton::Enter);
                        if enter || event.click_count()==2{
                            view.wizard_go(Step::Setup,window,cx);
                        }
                        cx.notify();
                    }));
                list = list.child(card);
            }
            list
        } else {
            list.child(
                div()
                    .flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(theme.secondary))
                    .child(t("No matching connection types")),
            )
        };
        let mut trailing = Vec::new();
        if !wizard.search.read(cx).value().is_empty() {
            let state = wizard.search.clone();
            trailing.push(
                icon_button("database-search-clear", "x", t("Clear search"), theme)
                    .size(px(22.))
                    .role(Role::Button)
                    .aria_label(t("Clear search"))
                    .tab_index(0)
                    .on_click(cx.listener(move |_, _, window, cx| {
                        state.update(cx, |input, cx| input.set_value("", window, cx));
                        state.focus_handle(cx).focus(window, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        let search = ui::text_field(
            &wizard.search,
            t("Search connection types"),
            Some("search"),
            trailing,
            window,
            cx,
            theme,
        );
        div().flex().flex_col().gap(px(12.)).child(
                    div()
                        .child(search)
                        .capture_action(cx.listener(|view, _: &MoveDown, window, cx| {
                            view.focus_wizard_driver(window, cx);
                        }))
                        .capture_action(cx.listener(|view, _: &MoveUp, window, cx| {
                            view.focus_wizard_driver(window, cx);
                        }))
                        .capture_action(cx.listener(|view, action: &Enter, window, cx| {
                            if !action.shift && !action.secondary
                                && matches!(&view.dialog, Some(Dialog::Wizard(wizard))
                                    if wizard.search.focus_handle(cx).is_focused(window) && !wizard.search.read(cx).is_composing())
                            {
                                cx.stop_propagation();
                                view.wizard_next(window, cx);
                            }
                        })),
                )
                .child(list)
    }
}
