mod details;
#[cfg(target_os = "linux")]
mod linux_apps;
mod metrics;
mod table;
mod tree;

use crate::{
    icons::icon,
    prefs::{Prefs, ui_text},
    workspace::ClosePane,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Escape, InputEvent, InputState};
use rakit_core::{DataDir, i18n::t, theme::Theme};
use rakit_network::system_monitor::{
    Dashboard, Details, Process, Snapshot, Status,
    layout::{self, DEFAULT_ORDER, Metric, Visibility, WidthChange, Widths},
};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

pub struct Close;
impl EventEmitter<Close> for Monitor {}

const DEFAULT_COLUMNS: [u16; 6] = [160, 112, 112, 108, 68, 84];
/// Narrow enough to fit a small window, wide enough to show a whole value.
const MIN_COLUMNS: [u16; 6] = [160, 112, 108, 72, 68, 80];

struct ProcessDialog {
    process: Process,
    details: Option<Result<Details, String>>,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    busy: bool,
    message: Option<String>,
}

pub struct Monitor {
    /// Held by the toolbar button that opens the page.
    pub(super) return_focus: FocusHandle,
    data: DataDir,
    focus: FocusHandle,
    search: Entity<InputState>,
    _search_events: Subscription,
    _visibility_events: Subscription,
    visible: bool,
    sampling: bool,
    waiting: bool,
    sample_epoch: u32,
    has_process_sample: bool,
    dashboard: Option<Dashboard>,
    timer: Option<Task<()>>,
    snapshot: Option<Snapshot>,
    processes: Rc<Vec<Process>>,
    exits: HashMap<String, (Instant, Process, Option<String>)>,
    images: Rc<HashMap<String, Arc<Image>>>,
    order: [Metric; 8],
    widths: Widths,
    visibility: Visibility,
    layout_ready: bool,
    writing: bool,
    queued_order: bool,
    queued_widths: [Option<WidthChange>; 3],
    write_error: Option<String>,
    kpi_focus: FocusHandle,
    grip_focus: [FocusHandle; 8],
    sort_focus: [FocusHandle; 6],
    column_focus: [FocusHandle; 6],
    notice: Option<String>,
    sort: (usize, bool),
    toggled: HashSet<String>,
    pinned: HashSet<String>,
    selected: Option<String>,
    scroll: UniformListScrollHandle,
    kpi_scroll: ScrollHandle,
    kpi_detail: Option<(Metric, Point<Pixels>)>,
    menu: Option<(table::Menu, Point<Pixels>)>,
    menu_items: [FocusHandle; 7],
    menu_return_focus: Option<FocusHandle>,
    dialog: Option<ProcessDialog>,
    stop: Option<details::StopRequest>,
    resize: Option<table::Resize>,
    /// Set once a column is resized here; saved widths are fitted until then.
    resized: bool,
    kpi_slot: crate::motion::Reveal,
}

impl Monitor {
    pub fn new(data: DataDir, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("Search processes")));
        let search_events = cx.subscribe(&search, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                this.kpi_detail = None;
            }
            cx.notify();
        });
        let visibility_events = cx.observe_window_visibility(window, |this, _, window, cx| {
            this.activity(window, cx);
        });
        let mut monitor = Self {
            data,
            focus: cx.focus_handle(),
            search,
            _search_events: search_events,
            _visibility_events: visibility_events,
            visible: false,
            sampling: false,
            waiting: true,
            sample_epoch: 0,
            has_process_sample: false,
            dashboard: Some(Dashboard::default()),
            timer: None,
            snapshot: None,
            processes: Rc::default(),
            exits: HashMap::new(),
            images: Rc::default(),
            order: DEFAULT_ORDER,
            widths: Widths::default(),
            visibility: Visibility {
                hidden_columns: [false; 5],
                show_kpi: true,
            },
            layout_ready: false,
            writing: false,
            queued_order: false,
            queued_widths: [None, None, None],
            write_error: None,
            kpi_focus: cx.focus_handle().tab_stop(true),
            grip_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            sort_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            column_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            notice: None,
            sort: (2, true),
            toggled: HashSet::new(),
            pinned: HashSet::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            kpi_scroll: ScrollHandle::new(),
            kpi_detail: None,
            menu: None,
            menu_items: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            menu_return_focus: None,
            dialog: None,
            stop: None,
            resize: None,
            resized: false,
            return_focus: cx.focus_handle().tab_stop(true),
            kpi_slot: Default::default(),
        };
        monitor.load_layout(cx);
        monitor
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.search.focus_handle(cx).focus(window, cx);
    }

    /// Focus the page itself, so its shortcuts work before anything is clicked.
    pub fn focus_page(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dialog_open() {
            self.kpi_detail = None;
            self.close_menu(window, cx);
            self.focus(window, cx);
            cx.notify();
        }
    }

    pub fn dialog_open(&self) -> bool {
        self.dialog.is_some() || self.stop.is_some()
    }

    pub fn set_visible(&mut self, visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if !visible {
            self.kpi_detail = None;
            self.menu = None;
            self.dialog = None;
            self.stop = None;
        }
        self.activity(window, cx);
    }

    fn activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible && window.is_visible() {
            self.waiting = true;
            self.sample(window, cx);
        } else {
            self.sample_epoch = self.sample_epoch.wrapping_add(1);
            self.timer = None;
        }
        cx.notify();
    }

    fn sample(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.visible || !window.is_visible() || self.sampling {
            return;
        }
        let Some(mut dashboard) = self.dashboard.take() else {
            return;
        };
        self.timer = None;
        self.sampling = true;
        let epoch = self.sample_epoch;
        let known: HashSet<_> = self.images.keys().cloned().collect();

        let job = cx.background_spawn(async move {
            let mut snapshot = dashboard.sample(0);
            #[cfg(target_os = "linux")]
            let icons = linux_apps::collect(&mut snapshot, &known);
            #[cfg(target_os = "macos")]
            let icons = snapshot
                .system
                .processes
                .iter_mut()
                .flatten()
                .filter_map(|process| {
                    let encoded = process.icon.take()?;
                    if known.contains(&process.identity) {
                        return None;
                    }
                    let bytes = rakit_network::system_monitor::icon_bytes(&encoded)?;
                    Some((
                        process.identity.clone(),
                        Arc::new(Image::from_bytes(ImageFormat::Png, bytes)),
                    ))
                })
                .collect::<Vec<_>>();
            (dashboard, snapshot, icons)
        });
        cx.spawn_in(window, async move |entity, cx| {
            let (dashboard, snapshot, icons) = job.await;
            let _ = entity.update_in(cx, |this, window, cx| {
                this.dashboard = Some(dashboard);
                this.sampling = false;
                if !this.visible || !window.is_visible() {
                    return;
                }
                if this.sample_epoch != epoch {
                    this.sample(window, cx);
                    return;
                }
                this.receive(snapshot, icons);
                let timer = cx.background_executor().timer(Duration::from_secs(5));
                this.timer = Some(cx.spawn_in(window, async move |this, cx| {
                    timer.await;
                    let _ = this.update_in(cx, |this, window, cx| this.sample(window, cx));
                }));
                cx.notify();
            });
        })
        .detach();
    }

    fn receive(&mut self, mut snapshot: Snapshot, icons: Vec<(String, Arc<Image>)>) {
        let pending = snapshot.system.process_rates_pending;
        let has_process_sample = snapshot.system.processes.is_some();
        if (pending || !has_process_sample)
            && let Some(previous) = &self.snapshot
        {
            snapshot.system.cpu = snapshot.system.cpu.or(previous.system.cpu);
            snapshot.system.traffic = snapshot.system.traffic.or(previous.system.traffic);
            snapshot.hardware.cpu_watts =
                snapshot.hardware.cpu_watts.or(previous.hardware.cpu_watts);
            snapshot.hardware.gpu_watts =
                snapshot.hardware.gpu_watts.or(previous.hardware.gpu_watts);
        }
        self.waiting = pending || !has_process_sample;
        if let Some(mut processes) = snapshot.system.processes.take() {
            let now = Instant::now();
            let present: HashSet<_> = processes
                .iter()
                .map(|p| p.pid)
                .chain(snapshot.system.omitted_process_pids.iter().copied())
                .collect();
            self.exits.retain(|_, (at, p, _)| {
                now.duration_since(*at).as_secs() < 8 && !present.contains(&p.pid)
            });
            if !pending && !processes.is_empty() {
                let previous: HashMap<_, _> = self
                    .processes
                    .iter()
                    .map(|p| (p.pid, p.identity.as_str()))
                    .collect();
                for p in self
                    .processes
                    .iter()
                    .filter(|p| p.status != Some(Status::Exited) && !present.contains(&p.pid))
                {
                    let mut exited = p.clone();
                    exited.status = Some(Status::Exited);
                    exited.can_signal = false;
                    let parent = p
                        .parent_pid
                        .and_then(|pid| previous.get(&pid))
                        .map(ToString::to_string);
                    self.exits.insert(p.identity.clone(), (now, exited, parent));
                }
            }
            let identities: HashMap<_, _> = processes
                .iter()
                .chain(self.exits.values().map(|(_, p, _)| p))
                .map(|p| (p.pid, p.identity.clone()))
                .collect();
            processes.extend(self.exits.values().map(|(_, p, parent)| {
                let mut p = p.clone();
                if p.parent_pid.and_then(|pid| identities.get(&pid)) != parent.as_ref() {
                    p.parent_pid = None;
                }
                p
            }));
            let active: HashSet<_> = processes.iter().map(|p| p.identity.as_str()).collect();
            self.pinned.retain(|id| active.contains(id.as_str()));
            self.toggled
                .retain(|id| active.contains(id.as_str()) || tree::GROUPS.contains(&id.as_str()));
            let images = Rc::make_mut(&mut self.images);
            images.retain(|id, _| active.contains(id.as_str()));
            images.extend(icons);
            self.processes = Rc::new(processes);
            self.has_process_sample = true;
        }
        self.snapshot = Some(snapshot);
    }

    pub(crate) fn saved_sort(&self) -> (usize, bool) {
        self.sort
    }

    pub(crate) fn restore_sort(&mut self, sort: Option<(usize, bool)>) {
        if let Some(sort) = sort.filter(|(column, _)| *column <= self.sort_focus.len()) {
            self.sort = sort;
        }
    }

    fn apply_visibility(&mut self, visibility: Visibility) {
        self.visibility = visibility;
        if self.sort.0 > 0 && visibility.hidden_columns[self.sort.0 - 1] {
            self.sort = (0, false);
        }
    }

    fn load_layout(&mut self, cx: &mut Context<Self>) {
        let data = self.data.clone();
        let job = cx.background_spawn(async move {
            Ok::<_, String>((
                layout::load_order(&data)?,
                layout::system_monitor_widths(&data)?,
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((order, widths)) => {
                        this.order = order;
                        if let Some(visibility) = widths.visibility {
                            this.apply_visibility(visibility);
                        }
                        this.widths = widths;
                        this.layout_ready = true;
                        this.notice = None;
                    }
                    Err(error) => this.notice = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn persist(&mut self, change: Option<WidthChange>, cx: &mut Context<Self>) {
        if !self.layout_ready || !self.data.is_writable() {
            return;
        }
        let index = match change {
            Some(WidthChange::Columns(_)) => 0,
            Some(WidthChange::Kpi(_)) => 1,
            Some(WidthChange::Visibility(_)) => 2,
            None => {
                self.queued_order = true;
                self.write_layout(cx);
                return;
            }
        };
        self.queued_widths[index] = change;
        self.write_layout(cx);
    }

    fn write_layout(&mut self, cx: &mut Context<Self>) {
        if self.writing || (!self.queued_order && self.queued_widths.iter().all(Option::is_none)) {
            return;
        }
        self.writing = true;
        let order = std::mem::take(&mut self.queued_order).then_some(self.order);
        let changes = std::mem::take(&mut self.queued_widths);
        let data = self.data.clone();
        let job = cx.background_spawn(async move {
            let result = (|| {
                if let Some(order) = order {
                    layout::save_system_monitor_order(&data, &order)?;
                }
                for change in changes.iter().flatten() {
                    layout::save_system_monitor_widths(&data, *change)?;
                }
                Ok::<_, String>(())
            })();
            (result, changes)
        });
        cx.spawn(async move |this, cx| {
            let (result, changes) = job.await;
            let _ = this.update(cx, |this, cx| {
                this.writing = false;
                this.write_error = result.err();
                if this.write_error.is_none() {
                    this.write_layout(cx);
                } else {
                    this.queued_order |= order.is_some();
                    for (slot, change) in this.queued_widths.iter_mut().zip(changes) {
                        *slot = slot.or(change);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stop.is_some() {
            self.cancel_stop(window, cx);
            return;
        }
        if let Some(dialog) = self.dialog.take() {
            if let Some(previous) = dialog.previous.filter(|focus| {
                focus.is_rendered(window)
                    && self.processes.iter().any(|p| {
                        p.identity == dialog.process.identity && p.status != Some(Status::Exited)
                    })
            }) {
                previous.focus(window, cx);
            } else {
                self.focus(window, cx);
            }
        } else if self.menu.is_some() {
            self.close_menu(window, cx);
        } else if self.kpi_detail.take().is_none() {
            cx.emit(Close);
        }
        cx.notify();
    }

    fn toggle_kpi(&mut self, cx: &mut Context<Self>) {
        if !self.layout_ready {
            return;
        }
        self.visibility.show_kpi = !self.visibility.show_kpi;
        self.kpi_detail = None;
        self.persist(Some(WidthChange::Visibility(self.visibility)), cx);
        cx.notify();
    }

    fn kpi_width(&self, width: f32) -> f32 {
        let max = (width - 437.).clamp(0., 360.);
        self.widths
            .kpi_width
            .map_or(width * 0.21, f32::from)
            .clamp(160_f32.min(max), max)
    }
}

pub(crate) const CONTEXT: &str = "SystemMonitor";

actions!(system_monitor, [ToggleSidebar, FindProcesses]);

impl Render for Monitor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let width = f32::from(window.viewport_size().width).min(1472.) - 32.;
        let kpi_width = self.kpi_width(width);
        let status = if !self.has_process_sample {
            "Collecting system metrics…"
        } else if self.waiting {
            "Updating…"
        } else {
            "Live data"
        };
        let status_color = if status == "Live data" {
            theme.success
        } else {
            theme.warning
        };
        let system = self.snapshot.as_ref().map(|s| &s.system);
        let device = [
            system.and_then(|s| s.chip).map(str::to_owned),
            #[cfg(target_os = "linux")]
            system.and_then(|s| s.kernel).map(|v| format!("Linux {v}")),
            #[cfg(target_os = "macos")]
            system
                .and_then(|s| s.macos_version)
                .map(|v| format!("macOS {v}")),
            system
                .and_then(|s| s.uptime_seconds)
                .map(|seconds| rakit_core::i18n::tf("Up {0}", &[&metrics::uptime(seconds)])),
        ];
        let summary: Vec<String> = device.into_iter().flatten().collect();
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .child(
                bare_button(
                    "monitor-sidebar",
                    if self.visibility.show_kpi {
                        "layout-sidebar-left"
                    } else {
                        "layout-sidebar-left-off"
                    },
                    theme,
                )
                .tooltip({
                    let label = if self.visibility.show_kpi {
                        "Hide KPI panel"
                    } else {
                        "Show KPI panel"
                    };
                    move |window, cx| {
                        crate::ui::tooltip(crate::ui::shortcut_hint(
                            t(label),
                            &ToggleSidebar,
                            CONTEXT,
                            window,
                            cx,
                        ))
                        .build(window, cx)
                    }
                })
                .on_click(cx.listener(|this, _, _, cx| this.toggle_kpi(cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(ui_text(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.heading))
                            .child(t("System Monitor")),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .mt(px(3.))
                            .overflow_hidden()
                            .children(summary.into_iter().map(|item| {
                                div()
                                    .flex_none()
                                    .px(px(7.))
                                    .rounded_full()
                                    .bg(rgb(theme.control))
                                    .text_size(ui_text(10.5))
                                    .text_color(rgb(theme.secondary))
                                    .child(item)
                            })),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(10.))
                    .py(px(4.))
                    .rounded_full()
                    .bg(rgba((status_color << 8) | 0x1c))
                    .text_size(ui_text(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(status_color))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(status_color)))
                    .child(t(status)),
            );
        // The saved choice is taken as is; only later toggles move.
        let kpi_present = if self.layout_ready {
            self.kpi_slot.set(self.visibility.show_kpi);
            self.kpi_slot.present()
        } else {
            self.visibility.show_kpi
        };
        let sidebar = kpi_present.then(|| {
            let panel = div()
                .flex()
                .min_h_0()
                .child(self.metrics(kpi_width, theme, cx))
                .child(self.kpi_divider(width, theme, cx));
            self.kpi_slot.wrap(panel, px(kpi_width + 5.), 0.)
        });
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .children(sidebar)
            .child(
                self.table(
                    (width
                        - if self.visibility.show_kpi {
                            kpi_width + 5.
                        } else {
                            0.
                        })
                    .max(0.),
                    theme,
                    window,
                    cx,
                ),
            );
        div()
            .id("system-monitor")
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_kpi(cx)))
            .on_action(cx.listener(|this, _: &FindProcesses, window, cx| this.find(window, cx)))
            .track_focus(&self.focus)
            .size_full()
            .min_h_0()
            .min_w_0()
            .relative()
            .flex()
            .justify_center()
            .bg(rgb(theme.terminal.background))
            .text_size(ui_text(12.))
            .text_color(rgb(theme.text))
            .font_family(".SystemUIFont")
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                // The release can get lost, so a move without the button ends the drag.
                if event.pressed_button == Some(MouseButton::Left) {
                    this.resize_move(event.position.x, cx)
                } else {
                    this.resize_end(cx)
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.resize_end(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.resize_end(cx)),
            )
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.dismiss(window, cx)))
            .on_action(cx.listener(|this, _: &ClosePane, window, cx| this.dismiss(window, cx)))
            .child(
                div()
                    .w_full()
                    .max_w(px(1472.))
                    .h_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(16.))
                    .pt(px(16.))
                    .pb(px(16.))
                    .child(header)
                    .child(body),
            )
            .children(self.overlay(theme, window, cx))
    }
}

/// A button whose caller sets its own name and hint.
fn bare_button(id: impl Into<ElementId>, glyph: &'static str, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(crate::ui::CONTROL_HEIGHT))
        .rounded(px(crate::ui::CONTROL_RADIUS))
        .cursor_pointer()
        .tab_index(0)
        .role(Role::Button)
        .hover(move |el| el.bg(rgb(theme.raised)))
        .child(icon(glyph, 16., theme.secondary))
}
