//! RaKit's host field with autocomplete from the shared host history.

use super::ui;
use crate::motion::Motion;
use crate::{
    icons::icon,
    prefs::{Prefs, ui_text},
    ui as controls,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Escape, InputEvent, InputState, MoveDown, MoveUp};
use rakit_core::{DataDir, i18n::t};
use rakit_network::host_history;

pub(super) struct Submit;

pub(super) struct HostInput {
    data: DataDir,
    pub(super) input: Entity<InputState>,
    history: Vec<String>,
    selected: Option<usize>,
    open: bool,
    pub(super) disabled: bool,
    _events: Subscription,
}

impl EventEmitter<Submit> for HostInput {}

impl HostInput {
    pub(super) fn new(data: DataDir, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("Hostname or IPv4 address")));
        let events = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            // Focus alone shows nothing: the field takes it as a tool opens,
            // and the list would cover the results unasked.
            InputEvent::Focus => {
                this.selected = None;
                this.load(cx);
            }
            InputEvent::Blur => {
                this.open = false;
                cx.notify();
            }
            InputEvent::Change => {
                this.open = true;
                this.selected = None;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                match this
                    .selected
                    .and_then(|index| this.matches(cx).get(index).cloned())
                {
                    Some(host) => this.choose(host, window, cx),
                    None => {
                        this.open = false;
                        cx.emit(Submit);
                    }
                }
            }
        });
        let mut this = Self {
            data,
            input,
            history: Vec::new(),
            selected: None,
            open: false,
            disabled: false,
            _events: events,
        };
        // A field focused as it appears gets no focus event, so read the history now.
        this.load(cx);
        this
    }

    pub(super) fn value(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    pub(super) fn set(&self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_value(value, window, cx));
        cx.notify();
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.focus_handle(cx).focus(window, cx);
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let data = self.data.clone();
        let load = cx.background_spawn(async move { host_history::load(&data) });
        cx.spawn(async move |this, cx| {
            if let Ok(history) = load.await {
                let _ = this.update(cx, |this, cx| {
                    this.history = history;
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn matches(&self, cx: &App) -> Vec<String> {
        let query = self.value(cx).trim().to_ascii_lowercase();
        self.history
            .iter()
            .filter(|host| host.to_ascii_lowercase().contains(&query))
            .take(20)
            .cloned()
            .collect()
    }

    /// Whether there is anything worth listing.
    fn expanded(&self, cx: &App) -> bool {
        let matches = self.matches(cx);
        let typed = self.value(cx);
        self.open
            && !self.disabled
            && !matches.is_empty()
            // What is already typed in full is not a suggestion.
            && !(matches.len() == 1 && matches[0].eq_ignore_ascii_case(typed.trim()))
    }

    fn choose(&mut self, host: String, window: &mut Window, cx: &mut Context<Self>) {
        self.set(host, window, cx);
        self.open = false;
        self.selected = None;
    }

    fn remove(&mut self, host: String, cx: &mut Context<Self>) {
        let data = self.data.clone();
        self.history.retain(|entry| entry != &host);
        self.selected = None;
        cx.background_spawn(async move {
            let _ = host_history::remove(&data, &host);
        })
        .detach();
        cx.notify();
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let count = self.matches(cx).len();
        if count == 0 {
            return;
        }
        self.open = true;
        self.selected = Some(match (self.selected, down) {
            (None, true) => 0,
            (Some(index), true) => (index + 1) % count,
            (None | Some(0), false) => count - 1,
            (Some(index), false) => index - 1,
        });
        cx.notify();
    }
}

impl Render for HostInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let matches = self.matches(cx);
        let expanded = self.expanded(cx);
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.open = true;
                    cx.notify();
                }),
            )
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if this.expanded(cx) {
                    this.open = false;
                    this.selected = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(true, cx)))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(false, cx)))
            .child(ui::input_box(
                &self.input,
                "Hostname or IPv4 address",
                self.disabled,
                theme,
                window,
                cx,
            ))
            .when(expanded, |field| {
                field.child(deferred(
                    div()
                        .id("host-suggestions")
                        .occlude()
                        .absolute()
                        .top(px(38.))
                        .left_0()
                        .right_0()
                        .max_h(px(180.))
                        .overflow_y_scroll()
                        .p(px(4.))
                        .rounded(px(controls::CARD_RADIUS))
                        .border_1()
                        .border_color(ui::alpha(theme.heading, 0x18))
                        .bg(rgb(theme.surface))
                        .shadow_lg()
                        .text_size(ui_text(12.))
                        .child(
                            div()
                                .px(px(8.))
                                .pt(px(4.))
                                .pb(px(3.))
                                .text_size(ui_text(11.))
                                .text_color(rgb(theme.muted))
                                .child(t("Recent")),
                        )
                        .children(matches.into_iter().enumerate().map(|(index, host)| {
                            let chosen = host.clone();
                            let removed = host.clone();
                            controls::list_row(
                                ("host-suggestion", index),
                                self.selected == Some(index),
                                theme,
                            )
                            .group("suggestion")
                            .h(px(controls::CONTROL_HEIGHT))
                            .gap(px(8.))
                            .px(px(8.))
                            // Keep the field focused, or the list closes before the click.
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                window.prevent_default()
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.choose(chosen.clone(), window, cx)
                            }))
                            .child(icon("rotate-ccw-clock", 13., theme.muted))
                            .child(div().flex_1().min_w_0().truncate().child(host))
                            .child(
                                ui::icon_button(
                                    ("host-remove", index),
                                    "x",
                                    t("Delete from history"),
                                    true,
                                    theme,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.remove(removed.clone(), cx);
                                    }),
                                )
                                .size(px(controls::COMPACT_HEIGHT))
                                .invisible()
                                .group_hover("suggestion", |button| button.visible()),
                            )
                        }))
                        .menu_in("host-suggestions-in"),
                ))
            })
    }
}
