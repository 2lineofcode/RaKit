//! The context menu, styled as RaKit's `TerminalMenu`.

use super::{Command, DatabaseView};
use crate::motion::Motion;
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use rakit_core::{i18n::t, theme::Theme};

pub struct Item {
    pub label: String,
    command: Command,
    disabled: bool,
    separator: bool,
}

impl Item {
    pub fn new(label: &'static str, command: Command) -> Self {
        Self {
            label: t(label).to_owned(),
            command,
            disabled: false,
            separator: false,
        }
    }

    pub fn text(label: String, command: Command) -> Self {
        Self {
            label,
            command,
            disabled: false,
            separator: false,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn separated(mut self) -> Self {
        self.separator = true;
        self
    }
}

pub struct Menu {
    position: Point<Pixels>,
    items: Vec<Item>,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    highlight: Option<usize>,
}

impl DatabaseView {
    pub(super) fn open_menu(
        &mut self,
        position: Point<Pixels>,
        items: Vec<Item>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        let previous = window.focused(cx);
        focus.focus(window, cx);
        let highlight = items.iter().position(|item| !item.disabled);
        self.menu = Some(Menu {
            position,
            items,
            focus,
            previous,
            highlight,
        });
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            if let Some(previous) = menu.previous {
                previous.focus(window, cx);
            }
            cx.notify();
        }
    }

    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = self
            .menu
            .as_ref()
            .and_then(|menu| menu.items.get(index))
            .filter(|item| !item.disabled)
            .map(|item| item.command.clone())
        else {
            return;
        };
        self.close_menu(window, cx);
        self.command(command, window, cx);
    }

    fn menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.menu else { return };
        let enabled: Vec<_> = (0..menu.items.len())
            .filter(|&index| !menu.items[index].disabled)
            .collect();
        let at = menu
            .highlight
            .and_then(|highlight| enabled.iter().position(|&index| index == highlight));
        let step = |forward: bool| {
            let count = enabled.len();
            (count > 0).then(|| {
                let next = match (at, forward) {
                    (Some(at), true) => (at + 1) % count,
                    (Some(at), false) => (at + count - 1) % count,
                    (None, true) => 0,
                    (None, false) => count - 1,
                };
                enabled[next]
            })
        };
        match event.keystroke.key.as_str() {
            "down" => menu.highlight = step(true),
            "up" => menu.highlight = step(false),
            "enter" | "space" => {
                if let Some(index) = menu.highlight {
                    self.choose(index, window, cx);
                }
            }
            "escape" | "tab" => self.close_menu(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn menu_layer(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let mut surface = div()
            .track_focus(&menu.focus)
            .on_key_down(cx.listener(Self::menu_key))
            .on_mouse_down_out(cx.listener(|view, _, window, cx| view.close_menu(window, cx)))
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(170.))
            .p(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .shadow_lg()
            .text_size(ui_text(12.))
            .line_height(ui_text(17.))
            .text_color(rgb(theme.text));
        for (index, item) in menu.items.iter().enumerate() {
            if index > 0 && item.separator {
                surface = surface.child(div().h(px(1.)).mx(px(3.)).my(px(4.)).bg(rgb(theme.line)));
            }
            let row = div()
                .id(("database-menu", index))
                .px(px(8.))
                .py(px(5.))
                .rounded(px(4.))
                .child(item.label.clone());
            surface = surface.child(if item.disabled {
                row.opacity(0.4)
            } else {
                row.cursor_pointer()
                    .when(menu.highlight == Some(index), |row| {
                        row.bg(rgb(theme.accent_soft))
                    })
                    .on_hover(cx.listener(move |view, hovered: &bool, _, cx| {
                        if let Some(menu) = &mut view.menu
                            && *hovered
                        {
                            menu.highlight = Some(index);
                            cx.notify();
                        }
                    }))
                    .on_click(
                        cx.listener(move |view, _, window, cx| view.choose(index, window, cx)),
                    )
            });
        }
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(px(4.))
                    .child(surface.menu_in("database-menu")),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}
