//! The log viewer: a bounded live buffer, filtered and virtualized. Nothing is saved.

use super::{DockerView, LOG_TAIL, Overlay, describe};
use crate::{
    dropdown::{Dropdown, Picked},
    git::date,
    network::ui,
    prefs::{Prefs, ui_text},
};
use gpui::{prelude::*, *};
use rakit_core::{
    docker::logs::{Level, Line, SOURCE_LIMIT, Stream, level, seconds},
    i18n::{t, tf},
    theme::Theme,
};
use std::{sync::Arc, time::Duration};

const STREAMS: [&str; 3] = ["All output", "stdout", "stderr"];
const LEVELS: [&str; 3] = ["All levels", "Errors", "Warn + errors"];
/// The most often the view repaints for new lines.
const REPAINT: Duration = Duration::from_millis(100);

/// Buffer revision, search, stream and level filters, pause and order.
type Key = ((u64, usize), String, [usize; 2], [bool; 2]);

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
    pub(super) wrap: bool,
    pub(super) newest_first: bool,
    /// Rows of unequal height, for wrapped lines.
    rows: ListState,
    ended: bool,
    /// Selected line numbers, anchor first.
    selection: Option<(u64, u64)>,
    source: Entity<Dropdown>,
    level: Entity<Dropdown>,
    _filters: [Subscription; 2],
    scroll: UniformListScrollHandle,
    error: Option<SharedString>,
}

/// Tells the wrapped list which rows changed, so it keeps its place.
fn sync_rows(rows: &ListState, old: &[Arc<Line>], new: &[Arc<Line>]) {
    let same = |a: &Arc<Line>, b: &Arc<Line>| a.number == b.number;
    let top = rows.logical_scroll_top();
    let anchor = old.get(top.item_ix).map(|line| line.number);
    let found = new.iter().position(|line| Some(line.number) == anchor);
    // The usual change: old rows trimmed from the front, new ones at the end.
    let trimmed = new
        .first()
        .and_then(|first| old.iter().position(|line| same(line, first)))
        .filter(|&at| {
            old.len() - at <= new.len() && old[at..].iter().zip(new).all(|(a, b)| same(a, b))
        })
        // A line on screen that is trimmed yet still listed means a new order.
        .filter(|&at| top.item_ix >= at || found.is_none());
    match trimmed {
        Some(at) if rows.item_count() == old.len() => {
            let kept = old.len() - at;
            rows.splice(0..at, 0);
            rows.splice(kept..kept, new.len() - kept);
        }
        _ => {
            rows.reset(new.len());
            if let Some(at) = found {
                rows.scroll_to(ListOffset {
                    item_ix: at,
                    offset_in_item: top.offset_in_item,
                });
            }
        }
    }
}

impl Logs {
    fn new(title: String, sources: Vec<(String, String)>, cx: &mut Context<DockerView>) -> Self {
        let source = cx.new(|cx| Dropdown::new(STREAMS.to_vec(), "Stream", 112., cx));
        let level = cx.new(|cx| Dropdown::new(LEVELS.to_vec(), "Level", 124., cx));
        let filters = [&source, &level]
            .map(|filter| cx.subscribe(filter, |_, _, _: &Picked, cx| cx.notify()));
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
            wrap: true,
            newest_first: false,
            rows: ListState::new(0, ListAlignment::Top, px(200.)),
            ended: false,
            selection: None,
            source,
            level,
            _filters: filters,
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

    /// Filters and orders again only when the lines or the filters changed.
    pub(super) fn update(&mut self, query: &str, cx: &App) {
        let kind = self.source.read(cx).selected;
        let least = match self.level.read(cx).selected {
            1 => Level::Error,
            2 => Level::Warning,
            _ => Level::Plain,
        };
        let Some(stream) = &self.stream else {
            return;
        };
        let buffer = stream.buffer.lock().unwrap();
        self.error = buffer.error.as_ref().map(|error| describe(error).into());
        self.ended = buffer.ended;
        let paused = self.frozen.is_some();
        let revision = match &self.frozen {
            Some(frozen) => (0, frozen.len()),
            None => buffer.revision(),
        };
        let key: Key = (
            revision,
            query.to_owned(),
            [kind, least as usize],
            [paused, self.newest_first],
        );
        if self.key.as_ref() == Some(&key) {
            return;
        }
        let matches = |line: &&Arc<Line>| {
            (kind == 0 || line.stderr == (kind == 2))
                && (least == Level::Plain || level(&line.text) >= least)
                && (query.is_empty() || line.text.to_lowercase().contains(query))
        };
        let mut shown: Vec<Arc<Line>> = match &self.frozen {
            Some(frozen) => frozen.iter().filter(matches).cloned().collect(),
            None => buffer.lines.iter().filter(matches).cloned().collect(),
        };
        drop(buffer);
        // Followers arrive one container at a time; the reader wants time order.
        // Docker pads its timestamps, so they sort as text.
        if self.names.len() > 1 {
            shown.sort_by(|a, b| a.time.cmp(&b.time));
        }
        if self.newest_first {
            shown.reverse();
        }
        sync_rows(&self.rows, &self.shown, &shown);
        self.shown = Arc::new(shown);
        self.key = Some(key);
        if self.follow && !paused && !self.shown.is_empty() {
            let (item, strategy) = if self.newest_first {
                (0, ScrollStrategy::Top)
            } else {
                (self.shown.len() - 1, ScrollStrategy::Bottom)
            };
            self.scroll.scroll_to_item(item, strategy);
            // Past the end, the list fills upwards from the last row.
            self.rows.scroll_to(ListOffset {
                item_ix: if self.newest_first {
                    0
                } else {
                    self.shown.len()
                },
                offset_in_item: px(0.),
            });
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
        // Copied lines keep the full timestamp the daemon gave.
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

/// What every row of the log list draws from.
struct Rows {
    lines: Arc<Vec<Arc<Line>>>,
    names: Vec<SharedString>,
    name_width: f32,
    selection: Option<(u64, u64)>,
    timestamps: bool,
    wrap: bool,
    theme: Theme,
    view: WeakEntity<DockerView>,
}

impl Rows {
    fn row(&self, index: usize) -> Stateful<Div> {
        let theme = self.theme;
        let line = &self.lines[index];
        let number = line.number;
        let selected = self
            .selection
            .is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&number));
        let color = match level(&line.text) {
            Level::Error => Some(theme.error),
            Level::Warning => Some(theme.warning),
            Level::Plain => None,
        };
        let view = self.view.clone();
        div()
            .id(("log-line", number))
            .flex()
            .items_start()
            .gap(px(10.))
            .px(px(12.))
            .py(px(1.))
            .min_h(px(20.))
            .when(!self.wrap, |row| row.h(px(20.)).whitespace_nowrap())
            .when(self.wrap, |row| row.w_full())
            .hover(move |row| row.bg(rgb(theme.raised)))
            .when(selected, |row| row.bg(rgb(theme.raised)))
            // One container: line numbers. Several: which one wrote the line.
            .when(self.names.is_empty(), |row| {
                row.child(
                    div()
                        .flex_none()
                        .w(px(36.))
                        .text_right()
                        .text_color(rgb(theme.muted))
                        .child((index + 1).to_string()),
                )
            })
            .when(self.timestamps && !line.time.is_empty(), |row| {
                let time = seconds(&line.time).map_or_else(|| line.time.clone(), date::clock);
                row.child(
                    div()
                        .flex_none()
                        .w(px(58.))
                        .text_color(rgb(theme.muted))
                        .child(time),
                )
            })
            .children(self.names.get(line.source).map(|name| {
                // One colour per source, so lines can be told apart.
                let colors = [
                    theme.accent,
                    theme.success,
                    theme.syntax_type,
                    theme.syntax_function,
                    theme.syntax_string,
                    theme.syntax_number,
                    theme.syntax_keyword,
                    theme.secondary,
                ];
                div()
                    .flex_none()
                    .w(px(self.name_width))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(colors[line.source % colors.len()]))
                    .child(name.clone())
            }))
            .child(
                div()
                    .when(self.wrap, |text| text.flex_1().min_w_0())
                    .when_some(color, |text, color| text.text_color(rgb(color)))
                    .child(line.text.clone()),
            )
            .on_click(move |event, _, cx| {
                let extend = event.modifiers().shift;
                let _ = view.update(cx, |view, cx| {
                    if let Overlay::Logs(logs) = &mut view.overlay {
                        logs.click(number, extend);
                        cx.notify();
                    }
                });
            })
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

    /// `embedded` is a tab of a page that already names what is shown.
    pub(super) fn logs_page(
        &mut self,
        embedded: bool,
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
        let (wrap, newest_first) = (logs.wrap, logs.newest_first);
        let ended = logs.ended;
        let title = logs.title.clone();
        let source = logs.source.clone();
        let level_filter = logs.level.clone();
        let filtered = !query.is_empty()
            || source.read(cx).selected != 0
            || level_filter.read(cx).selected != 0;
        let error = logs.error.clone();
        let error_free = error.is_none();
        let truncated = logs.truncated;
        let lines = logs.shown.clone();
        let selection = logs.selection;
        let scroll = logs.scroll.clone();
        let scroll_bar = scroll.clone();
        let rows = logs.rows.clone();
        let names = if logs.names.len() > 1 {
            logs.names.clone()
        } else {
            vec![]
        };

        let toggle = |id: &'static str,
                      label: &'static str,
                      on: bool,
                      cx: &mut Context<Self>,
                      run: fn(&mut Logs)| {
            crate::ui::chip(id, t(label), on, true, theme)
                .h(px(crate::ui::CONTROL_HEIGHT))
                .debug_selector(move || id.into())
                .on_click(cx.listener(move |view, _, _, cx| {
                    if let Overlay::Logs(logs) = &mut view.overlay {
                        run(logs);
                        cx.notify();
                    }
                }))
        };
        let toolbar = ui::results_toolbar()
            .gap_x(px(6.))
            .when(!embedded, |bar| {
                bar.child(ui::icon_button(
                    "logs-back",
                    "arrow-left",
                    t("Back"),
                    true,
                    theme,
                    cx.listener(|view, _, window, cx| view.back(window, cx)),
                ))
                .child(ui::title(title).max_w(px(240.)).truncate())
            })
            .child(
                ui::search_box(&search, "Search logs", theme, window, cx)
                    .w_auto()
                    .flex_1()
                    .min_w(px(130.)),
            )
            .child(level_filter)
            .child(source)
            .child(
                ui::actions()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(toggle("logs-follow", "Follow", follow, cx, |logs| {
                        logs.follow = !logs.follow;
                        logs.key = None;
                    }))
                    .child(toggle("logs-wrap", "Wrap", wrap, cx, |logs| {
                        logs.wrap = !logs.wrap;
                        logs.key = None;
                    }))
                    .child(toggle("logs-time", "Time", timestamps, cx, |logs| {
                        logs.timestamps = !logs.timestamps;
                        logs.rows.remeasure();
                    }))
                    // Holds these lines still while new ones keep arriving.
                    .child(toggle(
                        "logs-pause",
                        "Freeze",
                        paused,
                        cx,
                        Logs::toggle_pause,
                    ))
                    .child(Self::log_button(
                        "logs-order",
                        if newest_first {
                            "Newest first"
                        } else {
                            "Oldest first"
                        },
                        true,
                        theme,
                        cx,
                        |logs| {
                            logs.newest_first = !logs.newest_first;
                            logs.key = None;
                        },
                    ))
                    .child(ui::icon_button(
                        "logs-copy",
                        "copy",
                        t("Copy selected"),
                        has_selection,
                        theme,
                        cx.listener(|view, _, _, cx| view.copy_logs(cx)),
                    ))
                    .child(ui::icon_button(
                        "logs-clear",
                        "trash",
                        t("Clear"),
                        true,
                        theme,
                        cx.listener(|view, _, _, cx| {
                            if let Overlay::Logs(logs) = &mut view.overlay {
                                logs.clear();
                                cx.notify();
                            }
                        }),
                    )),
            );

        let body = if count == 0 {
            let title = match &error {
                Some(_) => "Unable to read logs",
                None if filtered => "No matching lines",
                None => "No log output yet",
            };
            div()
                .flex_1()
                .min_h_0()
                .child(ui::empty("list", t(title), error, theme))
                .into_any_element()
        } else {
            let font: SharedString = Prefs::get(cx).terminal_font(cx).into();
            // Room for the longest name, so messages start in one column.
            let longest = names.iter().map(|name| name.chars().count()).max();
            let view = Rows {
                lines: lines.clone(),
                name_width: longest.map_or(0., |count| (count as f32 * 7. + 8.).min(150.)),
                names,
                selection,
                timestamps,
                wrap,
                theme,
                view: cx.entity().downgrade(),
            };
            if wrap {
                list(rows, move |index, _, _| view.row(index).into_any_element())
                    .size_full()
                    .font_family(font)
                    .text_size(ui_text(11.))
                    .into_any_element()
            } else {
                // The widest line decides how far the list scrolls sideways.
                let widest = lines
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, line)| line.text.len())
                    .map(|(index, _)| index);
                let list = uniform_list("docker-log-lines", lines.len(), move |range, _, _| {
                    range.map(|index| view.row(index)).collect()
                })
                .with_width_from_item(widest)
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .track_scroll(&scroll)
                .size_full()
                .font_family(font)
                .text_size(ui_text(11.));
                crate::ui::sideways_list("docker-log-across", list, &scroll_bar).into_any_element()
            }
        };

        let mut status = vec![match count {
            1 => t("1 line").to_owned(),
            _ => tf("{0} lines", &[&ui::grouped(count)]),
        }];
        if dropped > 0 {
            status.push(tf(
                "{0} older lines dropped",
                &[&ui::grouped(dropped as usize)],
            ));
        }
        if paused {
            status.push(t("View frozen").into());
        }
        if ended && error_free {
            status.push(t("The log stream ended").into());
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
                    // Scrolling away to read stops the view from jumping back.
                    .on_scroll(cx.listener(|view, event: &ScrollEvent, window, cx| {
                        let down = event.delta.pixel_delta(window.line_height()).y;
                        if let Overlay::Logs(logs) = &mut view.overlay
                            && logs.follow
                            && if logs.newest_first {
                                down < px(0.)
                            } else {
                                down > px(0.)
                            }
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

#[cfg(test)]
mod tests {
    // Named: gpui's own `test` macro must not shadow the built-in one.
    use super::{Line, sync_rows};
    use gpui::{ListAlignment, ListOffset, ListState, px};
    use std::sync::Arc;

    fn lines(numbers: impl IntoIterator<Item = u64>) -> Vec<Arc<Line>> {
        numbers
            .into_iter()
            .map(|number| {
                Arc::new(Line {
                    number,
                    source: 0,
                    stderr: false,
                    time: String::new(),
                    text: String::new(),
                })
            })
            .collect()
    }

    #[test]
    fn the_wrapped_list_keeps_its_place_while_lines_change() {
        let rows = ListState::new(0, ListAlignment::Top, px(0.));
        let at = |rows: &ListState| (rows.item_count(), rows.logical_scroll_top().item_ix);
        let first = lines(0..10);
        sync_rows(&rows, &[], &first);
        assert_eq!(at(&rows), (10, 0));
        rows.scroll_to(ListOffset {
            item_ix: 5,
            offset_in_item: px(0.),
        });
        // Trimmed at the front and grown at the end: line 5 stays on top.
        let second = lines(2..14);
        sync_rows(&rows, &first, &second);
        assert_eq!(at(&rows), (12, 3));
        // Reordered: the same line is found again.
        let third = lines((2..14).rev());
        sync_rows(&rows, &second, &third);
        assert_eq!(at(&rows), (12, 8));
    }
}
