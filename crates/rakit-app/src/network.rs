mod host_input;
mod ip_scanner;
mod local_ports;
mod ping;
mod port_scan;
mod traceroute;
pub(super) mod ui;

use crate::{prefs::Prefs, workspace::ClosePane};
use gpui::{prelude::*, *};
use gpui_kit::component::input::Escape;
use rakit_core::{DataDir, i18n::t};

const TABS: [&str; 5] = [
    "Ping",
    "Traceroute",
    "Port Scan",
    "IP Scanner",
    "Local Ports",
];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum HostTool {
    Ping,
    Traceroute,
    PortScan,
    Ssh,
}

#[derive(Clone, PartialEq, Action)]
#[action(namespace = network_tools, no_json)]
pub(super) struct OpenHost(pub HostTool, pub String);

pub struct NetworkTools {
    data: DataDir,
    focus: FocusHandle,
    tab_focus: [FocusHandle; 5],
    tab: usize,
    visible: bool,
    ping: Entity<ping::PingPane>,
    traceroute: Option<Entity<traceroute::TraceroutePane>>,
    port_scan: Option<Entity<port_scan::PortScanPane>>,
    ip_scanner: Option<Entity<ip_scanner::IpScannerPane>>,
    local_ports: Option<Entity<local_ports::LocalPortsPane>>,
}

/// An address to draft as a new SSH host.
pub struct ConnectSsh(pub String);
impl EventEmitter<ConnectSsh> for NetworkTools {}

pub struct Close;
impl EventEmitter<Close> for NetworkTools {}

impl NetworkTools {
    pub fn new(data: DataDir, cx: &mut Context<Self>) -> Self {
        let ping = cx.new(|cx| ping::PingPane::new(data.clone(), cx));
        ping.update(cx, |pane, cx| pane.set_visible(false, cx));
        Self {
            data,
            focus: cx.focus_handle(),
            tab_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            tab: 0,
            visible: false,
            ping,
            traceroute: None,
            port_scan: None,
            ip_scanner: None,
            local_ports: None,
        }
    }

    pub fn ping(&self, cx: &App) -> std::sync::Arc<rakit_network::ping::Ping> {
        self.ping.read(cx).service()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.tab_focus[self.tab].focus(window, cx);
        match self.tab {
            1 => {
                let pane = self.traceroute.clone().unwrap();
                pane.update(cx, |pane, cx| pane.focus(window, cx));
            }
            2 => {
                let pane = self.port_scan.clone().unwrap();
                pane.update(cx, |pane, cx| pane.focus(window, cx));
            }
            3 => {
                let pane = self.ip_scanner.clone().unwrap();
                pane.update(cx, |pane, cx| pane.focus(window, cx));
            }
            4 => {
                let pane = self.local_ports.clone().unwrap();
                pane.update(cx, |pane, cx| pane.focus(window, cx));
            }
            _ => {
                let pane = self.ping.clone();
                pane.update(cx, |pane, cx| pane.focus(window, cx));
            }
        }
    }

    pub fn show_tab(&mut self, tab: usize, window: &mut Window, cx: &mut Context<Self>) {
        if tab < TABS.len() {
            self.select(tab, window, cx);
        }
    }

    /// Only Ping has a dialog.
    pub fn dialog_open(&self, cx: &App) -> bool {
        self.tab == 0 && self.ping.read(cx).dialog_open()
    }

    pub fn set_visible(&mut self, visible: bool, window: &Window, cx: &mut Context<Self>) {
        self.visible = visible;
        self.update_activity(window, cx);
    }

    /// Ping probes keep running while hidden, so it takes new settings directly.
    /// The other tools read theirs from disk when a run starts.
    pub fn apply_settings(&self, cx: &mut App) {
        if let Some(pane) = &self.traceroute {
            pane.update(cx, |pane, cx| pane.reload_history(cx));
        }
        let settings = &Prefs::get(cx).settings;
        self.ping.read(cx).apply_settings(
            settings.ping_interval_seconds,
            settings.ping_notifications,
            settings.ping_notification_misses,
        );
    }

    fn update_activity(&mut self, window: &Window, cx: &mut Context<Self>) {
        let visible = self.visible && window.is_visible();
        self.ping.update(cx, |pane, cx| {
            pane.set_visible(visible && self.tab == 0, cx)
        });
        if let Some(pane) = &self.traceroute {
            pane.update(cx, |pane, cx| {
                pane.set_visible(visible && self.tab == 1, cx)
            });
        }
        if let Some(pane) = &self.port_scan {
            pane.update(cx, |pane, cx| {
                pane.set_visible(visible && self.tab == 2, cx)
            });
        }
        if let Some(pane) = &self.ip_scanner {
            pane.update(cx, |pane, cx| {
                pane.set_visible(visible && self.tab == 3, cx)
            });
        }
        if let Some(pane) = &self.local_ports {
            pane.update(cx, |pane, cx| pane.set_active(visible && self.tab == 4, cx));
        }
    }

    fn select(&mut self, tab: usize, window: &mut Window, cx: &mut Context<Self>) {
        let data = &self.data;
        match tab {
            1 => {
                self.traceroute.get_or_insert_with(|| {
                    cx.new(|cx| traceroute::TraceroutePane::new(data.clone(), cx))
                });
            }
            2 => {
                self.port_scan.get_or_insert_with(|| {
                    cx.new(|cx| port_scan::PortScanPane::new(data.clone(), cx))
                });
            }
            3 => {
                self.ip_scanner.get_or_insert_with(|| {
                    cx.new(|cx| ip_scanner::IpScannerPane::new(data.clone(), cx))
                });
            }
            4 => {
                self.local_ports.get_or_insert_with(|| {
                    cx.new(|cx| local_ports::LocalPortsPane::new(data.clone(), cx))
                });
            }
            _ => {}
        }
        self.tab = tab;
        self.update_activity(window, cx);
        cx.notify();
    }

    pub(super) fn open_host(
        &mut self,
        action: &OpenHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Sent from the Ping drawer, which does not stay open behind the other tool.
        if self.tab == 0 && action.0 != HostTool::Ping {
            self.ping.update(cx, |pane, cx| pane.close_details(cx));
        }
        match action.0 {
            HostTool::Ping => {
                self.select(0, window, cx);
                self.ping
                    .update(cx, |pane, cx| pane.offer_host(action.1.clone(), window, cx));
            }
            HostTool::Traceroute => {
                self.select(1, window, cx);
                self.traceroute
                    .as_ref()
                    .unwrap()
                    .update(cx, |pane, cx| pane.offer_host(&action.1, window, cx));
            }
            HostTool::PortScan => {
                self.select(2, window, cx);
                self.port_scan
                    .as_ref()
                    .unwrap()
                    .update(cx, |pane, cx| pane.offer_host(&action.1, window, cx));
            }
            HostTool::Ssh => {
                cx.emit(ConnectSsh(action.1.clone()));
                return;
            }
        }
        self.focus(window, cx);
    }
}

impl Render for NetworkTools {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let pane: AnyView = match self.tab {
            1 => self.traceroute.as_ref().unwrap().clone().into(),
            2 => self.port_scan.as_ref().unwrap().clone().into(),
            3 => self.ip_scanner.as_ref().unwrap().clone().into(),
            4 => self.local_ports.as_ref().unwrap().clone().into(),
            _ => self.ping.clone().into(),
        };
        div()
            .id("network-tools")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &Escape, _, cx| cx.emit(Close)))
            .on_action(cx.listener(|_, _: &ClosePane, _, cx| cx.emit(Close)))
            .on_action(
                cx.listener(|this, action: &OpenHost, window, cx| {
                    this.open_host(action, window, cx)
                }),
            )
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .bg(rgb(theme.surface))
            .font_family(".SystemUIFont")
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_end()
                    .gap(px(4.))
                    .h(px(40.))
                    .px(px(12.))
                    .bg(rgb(theme.frame))
                    .relative()
                    // Painted first, so the selected tab covers its part of the hairline.
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(1.))
                            .bg(rgb(theme.line)),
                    )
                    .children(TABS.into_iter().enumerate().map(|(index, label)| {
                        let selected = self.tab == index;
                        div()
                            .id(("network-tab", index))
                            .track_focus(&self.tab_focus[index])
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .h(px(33.))
                            .px(px(13.))
                            .rounded_t(px(7.))
                            .border_1()
                            .border_b_0()
                            .relative()
                            .border_color(transparent_black())
                            .text_size(crate::prefs::ui_text(12.))
                            .text_color(rgb(theme.muted))
                            .map(|tab| {
                                if selected {
                                    tab.border_color(rgb(theme.line))
                                        .bg(rgb(theme.surface))
                                        .text_color(rgb(theme.accent))
                                } else {
                                    tab.mb(px(1.)).h(px(32.)).hover(move |tab| {
                                        tab.bg(rgb(theme.raised)).text_color(rgb(theme.heading))
                                    })
                                }
                            })
                            .focus_visible(move |tab| tab.border_color(rgb(theme.accent)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select(index, window, cx);
                                this.focus(window, cx);
                            }))
                            .on_key_down(cx.listener(
                                move |this, event: &KeyDownEvent, window, cx| {
                                    if event.keystroke.modifiers.modified() {
                                        return;
                                    }
                                    let next = match event.keystroke.key.as_str() {
                                        "left" => (index + TABS.len() - 1) % TABS.len(),
                                        "right" => (index + 1) % TABS.len(),
                                        "home" => 0,
                                        "end" => TABS.len() - 1,
                                        _ => return,
                                    };
                                    this.select(next, window, cx);
                                    this.tab_focus[next].focus(window, cx);
                                    cx.stop_propagation();
                                },
                            ))
                            .child(t(label))
                    })),
            )
            .child(div().flex().flex_1().min_h_0().min_w_0().child(pane))
    }
}
