//! The page frame and its tabs.

use super::{resources::Kind, *};
use crate::motion::Motion as _;
use crate::{
    network::ui::{self, Tone},
    prefs::{Prefs, ui_text},
    ui as controls,
};
use rakit_core::theme::Theme;

/// `95s` as `1m`, the two largest parts at most.
pub(super) fn duration(seconds: i64) -> String {
    let (days, hours, minutes) = (seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60);
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m")
    } else {
        format!("{seconds}s")
    }
}

pub(super) fn memory(bytes: u64) -> String {
    const GIB: f64 = 1024. * 1024. * 1024.;
    let value = bytes as f64;
    ui::localized(if value >= GIB {
        format!("{:.2} GiB", value / GIB)
    } else {
        format!("{:.1} MiB", value / (1024. * 1024.))
    })
}

pub(super) fn percent(value: f64) -> String {
    ui::localized(format!("{value:.1}%"))
}

/// The image without the digest that pins it, which hides the tag.
pub(super) fn image_name(image: &str) -> &str {
    image.split_once("@sha256:").map_or(image, |(name, _)| name)
}

/// The second, muted line of a table cell.
pub(super) fn detail(text: String, theme: Theme) -> Div {
    div()
        .truncate()
        .text_size(ui_text(11.))
        .text_color(rgb(theme.secondary))
        .child(text)
}

pub(super) fn primary(text: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .truncate()
        .text_size(ui_text(13.))
        .text_color(rgb(theme.heading))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

impl DockerView {
    pub(super) fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        if keys.key == "c"
            && (keys.modifiers.platform || keys.modifiers.control)
            && matches!(self.overlay, Overlay::Logs(_))
        {
            self.copy_logs(cx);
            cx.stop_propagation();
        }
    }

    pub(super) fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Prefs::get(cx).theme;
        let narrow = window.viewport_size().width < px(820.);
        let compact = narrow || self.mini;
        let mut sidebar = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(8.))
            .bg(rgb(theme.panel))
            .when(!compact, |bar| {
                bar.child(
                    div()
                        .px(px(10.))
                        .py(px(12.))
                        .text_size(ui_text(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.heading))
                        .child("DOCKER"),
                )
            });
        for (index, (tab, glyph, label)) in TABS.into_iter().enumerate() {
            let active = self.tab == tab;
            let id = ("docker-tab", index);
            let label = t(label);
            let item = if compact {
                controls::icon_segment(id, glyph, label, label, active, theme)
            } else {
                controls::list_row(id, active, theme)
                    .aria_label(label)
                    .tab_index(0)
                    .px(px(10.))
                    .gap(px(10.))
                    .child(crate::icons::icon(
                        glyph,
                        18.,
                        if active {
                            theme.accent
                        } else {
                            theme.secondary
                        },
                    ))
                    .text_size(ui_text(13.))
                    .text_color(rgb(theme.secondary))
                    .child(label)
                    .children(self.data.as_ref().and_then(|data| {
                        let count = match tab {
                            Tab::Dashboard => return None,
                            Tab::Containers => self.standalone(),
                            Tab::Compose => data
                                .containers
                                .iter()
                                .filter_map(|c| c.project.as_ref().map(|p| &p.name))
                                .collect::<HashSet<_>>()
                                .len(),
                            Tab::Images => data.images.len(),
                            Tab::Volumes => data.volumes.len(),
                            Tab::Networks => data.networks.len(),
                        };
                        Some(detail(count.to_string(), theme).ml_auto())
                    }))
                    .when(active, |row| {
                        row.font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.heading))
                    })
            };
            sidebar = sidebar.child(
                item.debug_selector(move || format!("docker-nav-{index}"))
                    .h(px(34.))
                    .on_click(
                        cx.listener(move |view, _, window, cx| view.show_tab(tab, window, cx)),
                    ),
            );
        }
        if !compact && let Some(data) = &self.data {
            let running = data
                .containers
                .iter()
                .filter(|c| c.state == State::Running)
                .count();
            let folded = self.daemon_folded;
            let row = |label, value: String| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(detail(t(label).into(), theme))
                    .child(primary(value, theme).text_size(ui_text(12.)))
            };
            let mut card = containers::surface_card(theme)
                .mt_auto()
                .flex_none()
                .p(px(10.))
                .gap(px(0.))
                .bg(rgb(theme.surface))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .p(px(3.))
                                .rounded_full()
                                .bg(rgb(theme.success).opacity(0.18))
                                .child(containers::dot(theme.success)),
                        )
                        .child(primary(t("Daemon"), theme))
                        .child(
                            detail(t("Running").into(), theme)
                                .ml_auto()
                                .text_color(rgb(theme.success)),
                        )
                        .child(
                            controls::icon_button(
                                "docker-daemon",
                                if folded { "chevron-up" } else { "chevron-down" },
                                t(if folded { "Expand" } else { "Collapse" }),
                                theme,
                            )
                            .size(px(20.))
                            .debug_selector(|| "docker-daemon".into())
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.daemon_folded = !view.daemon_folded;
                                cx.notify();
                            })),
                        ),
                );
            self.daemon_slot.set(!folded, !cx.reduce_motion());
            if self.daemon_slot.present() {
                let mut details = div().flex().flex_col().gap(px(5.)).pt(px(5.)).child(row(
                    "Containers",
                    format!("{running} / {}", data.containers.len()),
                ));
                if let Some((cpus, total)) = data.host {
                    details = details.child(row("Host CPUs", cpus.to_string()));
                    let live = matches!(self.tab, Tab::Dashboard | Tab::Containers | Tab::Compose)
                        && matches!(self.overlay, Overlay::None);
                    if live
                        && total > 0
                        && (!self.stats.is_empty()
                            || data.containers.iter().all(|c| c.state == State::Stopped))
                    {
                        let used = self.stats.values().map(|s| s.memory).sum::<u64>();
                        details = details
                            .child(row("Memory", memory(used)))
                            .child(containers::usage_bar(
                                used as f64 / total as f64,
                                theme.success,
                                theme,
                            ))
                            .child(detail(
                                format!("{}: {}", t("Host memory"), memory(total)),
                                theme,
                            ));
                    } else {
                        details = details.child(row("Host memory", memory(total)));
                    }
                }
                card = card.child(self.daemon_slot.wrap(details));
            }
            sidebar = sidebar.child(card);
        }
        let crumbs = match self.overlay {
            Overlay::Inspect(_) => None,
            _ if self.problem.is_none() => self.crumbs(theme, cx),
            _ => None,
        };
        let paged = crumbs.is_some();
        let title = match self.overlay {
            Overlay::Logs(_) => "Logs",
            Overlay::Inspect(_) => "Inspect",
            Overlay::None => TABS[self.tab as usize].2,
        };
        // Where changes go, always in view.
        let endpoint = self.context.as_ref().map(|c| c.endpoint.clone());
        let destination = ui::results_toolbar()
            .py(px(12.))
            .border_b_1()
            .border_color(rgb(theme.line))
            // A narrow window keeps the sidebar small on its own.
            .children((!narrow).then(|| {
                controls::icon_button(
                    "docker-sidebar",
                    if self.mini {
                        "panel-left-open"
                    } else {
                        "panel-left"
                    },
                    t(if self.mini {
                        "Expand sidebar"
                    } else {
                        "Collapse sidebar"
                    }),
                    theme,
                )
                .debug_selector(|| "docker-sidebar".into())
                .on_click(cx.listener(|view, _, _, cx| view.toggle_sidebar(cx)))
            }))
            .child(crumbs.unwrap_or_else(|| {
                div()
                    .text_size(ui_text(18.))
                    .line_height(ui_text(24.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.heading))
                    .child(t(title))
            }))
            .child(detail(t("Context").into(), theme).ml_auto())
            .child(self.contexts_menu.clone())
            .children(
                self.remote()
                    .then(|| ui::badge(t("Remote daemon"), Tone::Warning, theme)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(
                        self.action
                            .as_ref()
                            .map(|(_, title)| ui::loading(title.clone(), theme).py(px(0.))),
                    )
                    .child(ui::filled_button(
                        "docker-refresh",
                        "refresh",
                        t("Refresh"),
                        // Polling would dim it every few seconds.
                        true,
                        theme,
                        cx.listener(|view, _, _, cx| {
                            view.notice = None;
                            view.refresh(cx);
                        }),
                    )),
            );

        let place = if let Some(id) = &self.selected {
            format!("container:{id}")
        } else if let Some(name) = &self.page.project {
            format!("project:{name}")
        } else {
            let overlay = match self.overlay {
                Overlay::None => 0,
                Overlay::Logs(_) => 1,
                Overlay::Inspect(_) => 2,
            };
            format!("tab:{}:{overlay}", self.tab as usize)
        };
        // Rows arrive again with another section, and once the data is here.
        let section = (self.page.section, matches!(self.overlay, Overlay::Logs(_)));
        self.enter(format!("{place}:{section:?}:{}", self.data.is_some()));
        let body = if let Some(problem) = self.problem.clone() {
            self.problem_page(&problem, theme, cx)
        } else if self.data.is_none() {
            ui::page(theme).child(ui::loading(t("Loading…"), theme))
        } else {
            match self.overlay {
                Overlay::Inspect(_) => self.inspect_page(theme, cx),
                _ if self.opened().is_some() => self.container_page(theme, window, cx),
                _ if self.opened_project().is_some() => self.project_page(theme, window, cx),
                Overlay::Logs(_) => self.logs_page(false, theme, window, cx),
                Overlay::None => match self.tab {
                    Tab::Dashboard => self.dashboard(theme, cx),
                    Tab::Containers => self.containers(theme, window, cx),
                    Tab::Compose => self.compose(theme, window, cx),
                    Tab::Images => self.images(theme, window, cx),
                    Tab::Volumes => self.resources(Kind::Volume, theme, window, cx),
                    Tab::Networks => self.resources(Kind::Network, theme, window, cx),
                },
            }
        };
        let notice = self.notice.clone().into_iter().collect();
        self.toasts.show(notice, window, cx);
        let frame = Prefs::get(cx).frame_fill(theme.frame);
        let navigation = ui::page(theme).gap(px(0.)).bg(rgb(theme.panel)).child(
            div()
                .id("docker-navigation")
                .flex_1()
                .min_h_0()
                .flex()
                .overflow_y_scroll()
                .child(sidebar.w_full()),
        );
        // Two cards on the window frame, like Notes and Database.
        div()
            .size_full()
            .flex()
            .min_h_0()
            .min_w_0()
            .gap(px(controls::GAP))
            .child(self.sidebar_width.wrap(
                controls::card(navigation, frame),
                px(if compact { 54. } else { 204. }),
            ))
            .child(
                controls::card(
                    ui::page(theme)
                        .flex_1()
                        .gap(px(0.))
                        .child(destination)
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                // Pages open flush under the title; lists keep their gap.
                                .when(!paged, |area| area.pt(px(12.)))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .flex()
                                        .flex_col()
                                        .child(body)
                                        .fade_up(SharedString::from(place)),
                                ),
                        )
                        .children(endpoint.map(|endpoint| {
                            ui::results_toolbar()
                                .border_t_1()
                                .border_color(rgb(theme.line))
                                .bg(rgb(theme.panel))
                                .child(crate::icons::icon("docker-network", 14., theme.secondary))
                                .child(detail(endpoint, theme).flex_1())
                                .children(
                                    self.data
                                        .as_ref()
                                        .and_then(|data| data.version.as_ref())
                                        .map(|v| {
                                            detail(
                                                format!(
                                                    "Docker Engine {}   ·   CLI {}",
                                                    v.server, v.client
                                                ),
                                                theme,
                                            )
                                        }),
                                )
                        })),
                    frame,
                )
                .flex_1(),
            )
    }

    fn problem_page(
        &mut self,
        problem: &docker::Error,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let (glyph, title, help) = match problem {
            docker::Error::NotInstalled => (
                "warning",
                "Docker is not installed.",
                "Install the Docker CLI, then refresh.",
            ),
            docker::Error::DaemonDown(_) => (
                "docker-stop",
                "The Docker daemon is not running.",
                "Start Docker Desktop or the docker service, then refresh.",
            ),
            docker::Error::PermissionDenied(_) => (
                "error",
                "Permission to use Docker was denied.",
                "Give your account access to the Docker socket. RaKit never runs sudo.",
            ),
            docker::Error::Context(_) => (
                "warning",
                "This Docker context is not available.",
                "Choose another context or fix it with the docker context command.",
            ),
            _ => ("error", "Docker data unavailable", "Refresh to try again."),
        };
        let mut text = t(help).to_owned();
        if !problem.detail().is_empty() {
            text.push('\n');
            text.push_str(problem.detail());
        }
        ui::page(theme).child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .child(ui::empty(glyph, t(title), Some(text.into()), theme).h_auto())
                .child(ui::text_button(
                    "docker-retry",
                    Some("refresh"),
                    t("Try again"),
                    self.refresh.is_none(),
                    theme,
                    cx.listener(|view, _, _, cx| view.refresh(cx)),
                )),
        )
    }

    pub(super) fn search_toolbar(
        &mut self,
        label: &'static str,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let search = Self::input(&mut self.search, "Search…", window, cx);
        ui::results_toolbar().gap_x(px(8.)).child(
            ui::search_box(&search, label, theme, window, cx)
                .w_auto()
                .flex_1()
                .min_w(px(180.)),
        )
    }

    fn inspect_page(&mut self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let Overlay::Inspect(inspect) = &self.overlay else {
            return ui::page(theme);
        };
        let lines = inspect.lines.clone();
        let scroll = inspect.scroll.clone();
        let text = lines.join("\n");
        let widest = lines
            .iter()
            .enumerate()
            .max_by_key(|(_, line)| line.len())
            .map(|(index, _)| index);
        let title = inspect.title.clone();
        let font: SharedString = Prefs::get(cx).terminal_font(cx).into();
        let toolbar = ui::toolbar(theme)
            .child(ui::icon_button(
                "inspect-back",
                "arrow-left",
                t("Back"),
                true,
                theme,
                cx.listener(|view, _, window, cx| view.back(window, cx)),
            ))
            .child(ui::title(title))
            .child(
                div()
                    .text_color(rgb(theme.muted))
                    .child(t("Secrets are hidden.")),
            )
            .child(ui::actions().child(ui::text_button(
                "inspect-copy",
                Some("copy"),
                t("Copy"),
                true,
                theme,
                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone())),
            )));
        let list = uniform_list("docker-inspect", lines.len(), move |range, _, _| {
            range
                .map(|index| {
                    div()
                        .h(px(18.))
                        .px(px(12.))
                        .whitespace_nowrap()
                        .child(lines[index].clone())
                })
                .collect()
        })
        .with_width_from_item(widest)
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(&scroll)
        .size_full()
        .font_family(font)
        .text_size(ui_text(11.));
        let list = crate::ui::sideways_list("docker-inspect-across", list, &scroll);
        let head = div().h(px(4.));
        ui::page(theme)
            .child(toolbar)
            .child(ui::table(head, list, theme))
    }
}
