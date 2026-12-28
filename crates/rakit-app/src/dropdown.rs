//! The one dropdown: a trigger that opens a list of choices below it.

use crate::{motion::Motion, prefs::Prefs, ui};
use gpui::{prelude::*, *};
use rakit_core::i18n::t;
use std::{cell::Cell, rc::Rc};

/// The index of the option just picked.
pub struct Picked(pub usize);

pub struct Dropdown {
    /// Translated when drawn.
    options: Vec<&'static str>,
    pub selected: usize,
    /// Options read at run time; used in place of `options` when not empty.
    pub items: Vec<SharedString>,
    /// Picking does something once; the trigger keeps showing the label.
    action: bool,
    pub disabled: bool,
    label: &'static str,
    /// An icon trigger in place of the current value.
    glyph: Option<&'static str>,
    /// Zero fills the width of the parent, as a form field does.
    width: f32,
    scroll: ScrollHandle,
    /// The highlighted row while the list is open.
    open: Option<usize>,
    focus: FocusHandle,
    trigger: Rc<Cell<Bounds<Pixels>>>,
}

impl EventEmitter<Picked> for Dropdown {}

impl Dropdown {
    pub fn new(
        options: Vec<&'static str>,
        label: &'static str,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            options,
            selected: 0,
            items: Vec::new(),
            action: false,
            disabled: false,
            label,
            glyph: None,
            width,
            scroll: ScrollHandle::new(),
            open: None,
            focus: cx.focus_handle(),
            trigger: Rc::default(),
        }
    }

    pub fn icon(mut self, glyph: &'static str) -> Self {
        self.glyph = Some(glyph);
        self
    }

    #[cfg(target_os = "macos")]
    pub fn action(mut self) -> Self {
        self.action = true;
        self
    }

    fn names(&self) -> Vec<SharedString> {
        if self.items.is_empty() {
            self.options.iter().map(|name| t(name).into()).collect()
        } else {
            self.items.clone()
        }
    }

    fn set_open(&mut self, open: Option<usize>, cx: &mut Context<Self>) {
        self.open = open.filter(|_| !self.disabled);
        if let Some(at) = self.open {
            self.scroll.scroll_to_item(at);
        }
        cx.notify();
    }

    fn pick(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = index;
        self.set_open(None, cx);
        cx.emit(Picked(index));
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let last = self.names().len().saturating_sub(1);
        match (event.keystroke.key.as_str(), self.open) {
            ("down" | "up" | "enter" | "space", None) => self.set_open(Some(self.selected), cx),
            ("down", Some(at)) => self.set_open(Some((at + 1).min(last)), cx),
            ("up", Some(at)) => self.set_open(Some(at.saturating_sub(1)), cx),
            ("enter" | "space", Some(at)) => self.pick(at, cx),
            ("escape", Some(_)) => self.set_open(None, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for Dropdown {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let open = self.open.is_some();
        let trigger = self.trigger.clone();
        let button = match self.glyph {
            Some(glyph) => ui::icon_button("dropdown", glyph, t(self.label), theme)
                .relative()
                .size(px(22.))
                .when(open || self.selected != 0, |button| {
                    button.bg(rgb(theme.accent_soft))
                }),
            None => ui::value_button(
                "dropdown",
                if self.action {
                    t(self.label).into()
                } else {
                    self.names().get(self.selected).cloned().unwrap_or_default()
                },
                open,
                theme,
            )
            .aria_label(t(self.label))
            .map(|button| match self.width {
                0. => button.w_full(),
                width => button.w(px(width)),
            })
            .tab_index(0)
            .when(self.disabled, |button| button.opacity(0.45)),
        }
        .track_focus(&self.focus)
        .on_key_down(cx.listener(Self::key))
        .child(
            canvas(move |bounds, _, _| trigger.set(bounds), |_, _, _, _| {})
                .absolute()
                .inset_0(),
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.focus.focus(window, cx);
            let open = match this.open {
                Some(_) => None,
                None => Some(this.selected),
            };
            this.set_open(open, cx);
        }));
        let list = self.open.map(|at| {
            let rows = self.names().into_iter().enumerate().map(|(index, name)| {
                ui::menu_item(
                    ("choice", index),
                    name,
                    !self.action && index == self.selected,
                    index == at,
                    theme,
                )
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.open.is_some_and(|at| at != index) {
                        this.set_open(Some(index), cx);
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.pick(index, cx)))
            });
            let list = ui::menu(theme)
                .track_scroll(&self.scroll)
                .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    // The trigger closes it itself; closing here would reopen it.
                    if !this.trigger.get().contains(&event.position) {
                        this.set_open(None, cx);
                    }
                }))
                .children(rows);
            deferred(
                anchored()
                    .snap_to_window_with_margin(px(8.))
                    .child(div().pt(px(4.)).child(list.menu_in("dropdown-list"))),
            )
            .with_priority(2)
        });
        div()
            .flex_none()
            .flex()
            .flex_col()
            .when(self.width == 0., |root| root.w_full())
            .child(button)
            .children(list)
    }
}
