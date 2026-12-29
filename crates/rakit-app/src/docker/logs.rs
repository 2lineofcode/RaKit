//! The log viewer: a bounded live buffer, filtered and virtualized. Nothing is saved.

use super::{DockerView, LOG_TAIL, Overlay, describe};
use crate::{
    dropdown::{Dropdown, Picked},
    network::ui,
    prefs::{Prefs, ui_text},
};
use gpui::{prelude::*, *};
use rakit_core::{
    docker::logs::{Line, SOURCE_LIMIT, Stream},
    i18n::{t, tf},
    theme::Theme,
};
use std::{sync::Arc, time::Duration};

const STREAMS: [&str; 3] = ["All output", "stdout", "stderr"];
/// The most often the view repaints for new lines.
const REPAINT: Duration = Duration::from_millis(100);

/// Buffer revision, search, stream filter and pause.
type Key = ((u64, usize), String, usize, bool);

pub(super) struct Logs {
    pub(super) search: Option<(Entity<super::InputState>, Subscription)>,
    title: String,
    ids: Vec<String>,
    names: Vec<SharedString>,
    truncated: bool,
    pub(super) stream: Option<Stream>,
    _pump: Option<Task<()>>,
    /// The lines on screen while paused; the buffer keeps filling behind them.
    frozen: Option<Vec<Arc<Line>>>,
    pub(super) shown: Arc<Vec<Arc<Line>>>,
    key: Option<Key>,
    pub(super) timestamps: bool,
    pub(super) follow: bool,
    /// Selected line numbers, anchor first.
    selection: Option<(u64, u64)>,
    source: Entity<Dropdown>,
    _source: Subscription,
    scroll: UniformListScrollHandle,
    error: Option<SharedString>,
}

impl Logs {
    fn new(title: String, sources: Vec<(String, String)>, cx: &mut Context<DockerView>) -> Self {
        let source = cx.new(|cx| Dropdown::new(STREAMS.to_vec(), "Stream", 120., cx));
        let picked = cx.subscribe(&source, |_, _, _: &Picked, cx| cx.notify());
        let truncated = sources.len() > SOURCE_LIMIT;
        let (ids, names): (Vec<_>, Vec<_>) = sources
            .into_iter()
            .take(SOURCE_LIMIT)
            .map(|(id, name)| (id, SharedString::from(name)))
            .unzip();
        Self {
            search: None,
            title,
            ids,
            names,
            truncated,
            stream: None,
            _pump: None,
            frozen: None,
            shown: Arc::default(),
            key: None,
            timestamps: true,
            follow: true,
            selection: None,
            source,
            _source: picked,
            scroll: UniformListScrollHandle::new(),
            error: None,
        }
    }

    /// Ends the followers; what is on screen stays.
    pub(super) fn stop(&mut self) -> Option<async_channel::Receiver<()>> {
        self._pump = None;
        self.stream.as_ref().map(|stream| {
            stream.stop();
            stream.finished.clone()
        })
    }

    pub(super) fn toggle_pause(&mut self) {
        self.frozen = match self.frozen.take() {
            Some(_) => None,
            None => self.stream.as_ref().map(|stream| {
                let buffer = stream.buffer.lock().unwrap();
                buffer.lines.iter().cloned().collect()
            }),
        };
        self.key = None;
    }

    fn clear(&mut self) {
        if let Some(stream) = &self.stream {
            stream.buffer.lock().unwrap().clear();
        }
        if let Some(frozen) = &mut self.frozen {
            frozen.clear();
        }
        self.selection = None;
        self.key = None;
    }

    /// Filters again only when the lines or the filters changed.
    pub(super) fn update(&mut self, query: &str, cx: &App) {
        let kind = self.source.read(cx).selected;
        let Some(stream) = &self.stream else {
            return;
        };
        let buffer = stream.buffer.lock().unwrap();
        self.error = buffer.error.as_ref().map(|error| describe(error).into());
        let paused = self.frozen.is_some();
        let revision = match &self.frozen {
            Some(frozen) => (0, frozen.len()),
            None => buffer.revision(),
        };
        let key = (revision, query.to_owned(), kind, paused);
        if self.key.as_ref() == Some(&key) {
            return;
        }
        let matches = |line: &&Arc<Line>| {
            (kind == 0 || line.stderr == (kind == 2))
                && (query.is_empty() || line.text.to_lowercase().contains(query))
        };
        self.shown = Arc::new(match &self.frozen {
            Some(frozen) => frozen.iter().filter(matches).cloned().collect(),
            None => buffer.lines.iter().filter(matches).cloned().collect(),
        });
        self.key = Some(key);
        if self.follow && !paused && !self.shown.is_empty() {
            self.scroll
                .scroll_to_item(self.shown.len() - 1, ScrollStrategy::Bottom);
        }
    }

    pub(super) fn click(&mut self, number: u64, extend: bool) {
        self.selection = Some(match self.selection {
            Some((anchor, _)) if extend => (anchor, number),
            _ => (number, number),
        });
    }

    fn row_text(&self, line: &Line) -> String {
        let mut text = String::new();
        if self.timestamps && !line.time.is_empty() {
            text.push_str(&line.time);
            text.push(' ');
        }
        if self.names.len() > 1
            && let Some(name) = self.names.get(line.source)
        {
            text.push_str(name);
            text.push_str(" | ");
        }
        text.push_str(&line.text);
        text
    }

    /// The selected lines that the filters still show.
    pub(super) fn selection_text(&self) -> Option<String> {
        let (a, b) = self.selection?;
        let lines: Vec<String> = self
            .shown
            .iter()
            .filter(|line| (a.min(b)..=a.max(b)).contains(&line.number))
            .map(|line| self.row_text(line))
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    fn dropped(&self) -> u64 {
        self.stream
            .as_ref()
            .map_or(0, |stream| stream.buffer.lock().unwrap().dropped)
    }
}

impl DockerView {
    pub(super) fn open_logs(
        &mut self,
        title: String,
        sources: Vec<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if sources.is_empty() {
            return;
        }
        self.inspecting = None;
        self.overlay = Overlay::Logs(Box::new(Logs::new(title, sources, cx)));
        self.restart_logs(cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn restart_logs(&mut self, cx: &mut Context<Self>) {
        let docker = self.docker.clone();
        let Overlay::Logs(logs) = &mut self.overlay else {
            return;
        };
        let Some(docker) = docker else {
            return;
        };
        logs.stop();
        logs.frozen = None;
        logs.selection = None;
        logs.key = None;
        logs.shown = Arc::default();
        match Stream::start(&docker, &logs.ids, LOG_TAIL) {
            Ok(stream) => {
                let changed = stream.changed.clone();
                logs.stream = Some(stream);
                logs._pump = Some(cx.spawn(async move |view, cx| {
                    while changed.recv().await.is_ok() {
                        if view.update(cx, |_, cx| cx.notify()).is_err() {
                            return;
                        }
                        cx.background_executor().timer(REPAINT).await;
                    }
                    let _ = view.update(cx, |_, cx| cx.notify());
                }));
            }
            Err(error) => logs.error = Some(describe(&error).into()),
        }
    }

    pub(super) fn copy_logs(&mut self, cx: &mut Context<Self>) {
        if let Overlay::Logs(logs) = &self.overlay
            && let Some(text) = logs.selection_text()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// A toolbar button that changes the open log view.
    fn log_button(
        id: &'static str,
        label: &'static str,
        enabled: bool,
        theme: Theme,
        cx: &mut Context<Self>,
        run: fn(&mut Logs),
    ) -> Stateful<Div> {
        ui::text_button(
            id,
            None,
            t(label),
            enabled,
            theme,
            cx.listener(move |view, _, _, cx| {
                if let Overlay::Logs(logs) = &mut view.overlay {
                    run(logs);
                    cx.notify();
                }
            }),
        )
    }

    pub(super) fn logs_page(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Overlay::Logs(logs) = &mut self.overlay else {
            return ui::page(theme);
        };
        let search = Self::input(&mut logs.search, "Search logs…", window, cx);
        let query = search.read(cx).value().trim().to_lowercase();
        logs.update(&query, cx);
        let count = logs.shown.len();
        let dropped = logs.dropped();
        let paused = logs.frozen.is_some();
        let has_selection = logs.selection.is_some();
        let (timestamps, follow) = (logs.timestamps, logs.follow);
        let title = logs.title.clone();
        let source = logs.source.clone();
        let error = logs.error.clone();
        let truncated = logs.truncated;
        let lines = logs.shown.clone();
        let selection = logs.selection;
        let scroll = logs.scroll.clone();
        let scroll_bar = scroll.clone();
        let names = if logs.names.len() > 1 {
            logs.names.clone()
        } else {
            vec![]
        };

        let toolbar = ui::results_toolbar()
            .child(ui::icon_button(
                "logs-back",
                "arrow-left",
                t("Back"),
                true,
                theme,
                cx.listener(|view, _, window, cx| view.back(window, cx)),
            ))
            .child(ui::title(title).max_w(px(240.)).truncate())
            .child(
                ui::search_box(&search, "Search logs", theme, window, cx)
                    .w_auto()
                    .flex_1()
                    .min_w(px(160.)),
            )
            .child(source)
            .child(
                ui::actions()
                    .flex_wrap()
                    .child(Self::log_button(
                        "logs-pause",
                        if paused { "Resume view" } else { "Pause view" },
                        true,
                        theme,
                        cx,
                        Logs::toggle_pause,
                    ))
                    .child(
                        Self::log_button("logs-time", "Timestamps", true, theme, cx, |logs| {
                            logs.timestamps = !logs.timestamps;
                        })
                        .when(timestamps, |b| b.text_color(rgb(theme.accent))),
                    )
                    .child(
                        Self::log_button("logs-follow", "Auto-scroll", true, theme, cx, |logs| {
                            logs.follow = !logs.follow;
                            logs.key = None;
                        })
                        .when(follow, |b| b.text_color(rgb(theme.accent))),
                    )
                    .child(ui::text_button(
                        "logs-copy",
                        None,
                        t("Copy selected"),
                        has_selection,
                        theme,
                        cx.listener(|view, _, _, cx| view.copy_logs(cx)),
                    ))
                    .child(Self::log_button(
                        "logs-clear",
                        "Clear",
                        true,
                        theme,
                        cx,
                        Logs::clear,
                    )),
            );

        let body = if count == 0 {
            let title = match &error {
                Some(_) => "Unable to read logs",
                None if !query.is_empty() => "No matching lines",
                None => "No log output yet",
            };
            div()
                .flex_1()
                .min_h_0()
                .child(ui::empty("list", t(title), error, theme))
                .into_any_element()
        } else {
            let weak = cx.entity().downgrade();
            let font: SharedString = Prefs::get(cx).terminal_font(cx).into();
            // The widest line decides how far the list scrolls sideways.
            let widest = lines
                .iter()
                .enumerate()
                .max_by_key(|(_, line)| line.text.len())
                .map(|(index, _)| index);
            let list = uniform_list("docker-log-lines", lines.len(), move |range, _, _| {
                range
                    .map(|index| {
                        let line = &lines[index];
                        let number = line.number;
                        let selected =
                            selection.is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&number));
                        let weak = weak.clone();
                        div()
                            .id(("log-line", number))
                            .flex()
                            .gap(px(8.))
                            .px(px(12.))
                            .h(px(20.))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(54.))
                                    .text_right()
                                    .text_color(rgb(theme.muted))
                                    .child(number.to_string()),
                            )
                            .whitespace_nowrap()
                            .when(selected, |row| row.bg(rgb(theme.raised)))
                            .when(timestamps && !line.time.is_empty(), |row| {
                                row.child(
                                    div().text_color(rgb(theme.muted)).child(line.time.clone()),
                                )
                            })
                            .children(names.get(line.source).map(|name| {
                                div().text_color(rgb(theme.accent)).child(name.clone())
                            }))
                            .child(
                                div()
                                    .when(line.stderr, |text| text.text_color(rgb(theme.warning)))
                                    .child(line.text.clone()),
                            )
                            .on_click(move |event, _, cx| {
                                let extend = event.modifiers().shift;
                                let _ = weak.update(cx, |view, cx| {
                                    if let Overlay::Logs(logs) = &mut view.overlay {
                                        logs.click(number, extend);
                                        cx.notify();
                                    }
                                });
                            })
                    })
                    .collect()
            })
            .with_width_from_item(widest)
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .track_scroll(&scroll)
            .size_full()
            .font_family(font)
            .text_size(ui_text(11.));
            crate::ui::sideways_list("docker-log-across", list, &scroll_bar).into_any_element()
        };

        let mut status = vec![tf("{0} lines", &[&ui::grouped(count)])];
        if dropped > 0 {
            status.push(tf(
                "{0} older lines dropped",
                &[&ui::grouped(dropped as usize)],
            ));
        }
        if paused {
            status.push(t("View paused").into());
        }
        if truncated {
            status.push(tf(
                "Showing {0} containers only",
                &[&SOURCE_LIMIT.to_string()],
            ));
        }
        status.push(t("Logs are not saved").into());

        ui::page(theme)
            .child(toolbar)
            .child(
                div()
                    .id("docker-logs")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .mx(px(ui::PAGE))
                    .py(px(4.))
                    .overflow_hidden()
                    .rounded(px(crate::ui::CARD_RADIUS))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.panel))
                    // Scrolling up to read stops the view from jumping down.
                    .on_scroll(cx.listener(|view, event: &ScrollEvent, window, cx| {
                        if event.delta.pixel_delta(window.line_height()).y > px(0.)
                            && let Overlay::Logs(logs) = &mut view.overlay
                            && logs.follow
                        {
                            logs.follow = false;
                            cx.notify();
                        }
                    }))
                    .child(body),
            )
            .child(ui::note(status.join(" · "), theme))
    }
}
