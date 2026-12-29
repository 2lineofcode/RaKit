//! The start screen of an empty terminal: places to go back to, and the
//! shortcuts that were there before.

use super::Pane;
use crate::{icons::icon, prefs::ui_text};
use gpui::{prelude::*, *};
use rakit_core::{DataDir, history, i18n::t, saved, ssh, theme::Theme};
use std::collections::HashSet;

/// Rows per card at most.
const ROWS: usize = 3;
const CARD_WIDTH: f32 = 180.;
const CARD_GAP: f32 = 10.;

/// What the start screen has room for.
#[derive(Debug, PartialEq)]
struct Fit {
    greeting: bool,
    cards: usize,
    rows: usize,
}

/// Fit `cards` into a `width` by `height` area, above a line or two of
/// shortcuts. Rows go first, then the later cards, then the greeting. An area
/// not measured yet takes everything.
fn fit(width: f32, height: f32, cards: usize) -> Fit {
    if width <= 0. || height <= 0. {
        return Fit {
            greeting: true,
            cards,
            rows: ROWS,
        };
    }
    let columns = (((width - 24. + CARD_GAP) / (CARD_WIDTH + CARD_GAP)) as usize).max(1);
    let greeting = height >= 220.;
    // Padding, the greeting, and the shortcuts with their gaps.
    let room = height - 24. - if greeting { 66. } else { 0. } - 80.;
    // A card is its title and padding, plus its rows.
    let card = |rows: usize| 40. + rows as f32 * (crate::ui::CONTROL_HEIGHT + 1.);
    for count in (1..=cards).rev() {
        let lines = count.div_ceil(columns) as f32;
        for rows in (1..=ROWS).rev() {
            // Another card is worth more than a third row, not a lone one.
            if rows == 1 && count > columns {
                continue;
            }
            if lines * card(rows) + (lines - 1.) * CARD_GAP <= room {
                return Fit {
                    greeting,
                    cards: count,
                    rows,
                };
            }
        }
    }
    Fit {
        greeting,
        cards: 0,
        rows: 0,
    }
}

#[derive(Default)]
pub(super) struct Start {
    tasks: Vec<String>,
    folders: Vec<String>,
    hosts: Vec<ssh::Host>,
    saved: Vec<saved::SavedCommand>,
    /// `None` until a read is wanted.
    pub(super) load: Option<Task<()>>,
}

/// A host of the start screen was chosen; the workspace connects to it.
pub struct OpenHost(pub ssh::Host);

impl EventEmitter<OpenHost> for Pane {}

/// A recent project was chosen: open it, or with `menu` offer what else can be
/// done with it.
pub struct ChooseProject {
    pub path: std::path::PathBuf,
    pub menu: bool,
}

impl EventEmitter<ChooseProject> for Pane {}

fn read(data: &DataDir) -> (Vec<String>, Vec<ssh::Host>, Vec<saved::SavedCommand>) {
    let mut seen = HashSet::new();
    let folders = history::load(data)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .filter_map(|entry| entry.cwd)
        .filter(|cwd| seen.insert(cwd.clone()) && std::path::Path::new(cwd).is_dir())
        .take(ROWS)
        .collect();
    let mut hosts = ssh::hosts(data).unwrap_or_default();
    hosts.truncate(ROWS);
    let mut saved = saved::load(data).unwrap_or_default();
    saved.truncate(ROWS);
    (folders, hosts, saved)
}

fn greeting() -> &'static str {
    // SAFETY: `time` accepts null, and `localtime_r` only writes into `local`.
    let hour = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut local: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut local);
        local.tm_hour
    };
    match hour {
        4..11 => "Good morning",
        11..15 => "Good day",
        15..19 => "Good afternoon",
        _ => "Good evening",
    }
}

fn card(title: &'static str, rows: Vec<AnyElement>, theme: Theme) -> Div {
    div()
        .flex_1()
        .min_w(px(CARD_WIDTH))
        .flex()
        .flex_col()
        .gap(px(1.))
        .p(px(6.))
        .rounded(px(crate::ui::CARD_RADIUS))
        .border_1()
        .border_color(rgba((theme.line << 8) | 0xb3))
        // Mostly see-through, so the background motif carries on behind it.
        .bg(rgba((theme.terminal.background << 8) | 0x59))
        .child(
            div()
                .px(px(8.))
                .py(px(4.))
                .text_size(ui_text(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.muted))
                .child(t(title)),
        )
        .children(rows)
}

fn row(id: (&'static str, usize), label: String, theme: Theme) -> Stateful<Div> {
    crate::ui::list_row(id, false, theme)
        .role(Role::Button)
        .aria_label(label.clone())
        .tab_index(0)
        .focus_visible(move |row| row.bg(rgb(theme.raised)))
        .h(px(crate::ui::CONTROL_HEIGHT))
        .gap(px(8.))
        .px(px(8.))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn text(label: String) -> Div {
    div().flex_1().min_w_0().truncate().child(label)
}

/// Opening never runs a command; it starts a shell in the folder.
fn project_row(
    index: usize,
    project: &rakit_core::projects::Project,
    theme: Theme,
    cx: &Context<Pane>,
) -> AnyElement {
    let missing = crate::recent::is_missing(&project.path, cx);
    let name = project.name();
    let note = if missing {
        Some(t("Folder not found").to_owned())
    } else {
        project.branch.clone()
    };
    let hover = SharedString::from(format!(
        "{}\n{}",
        super::short_path(&project.path.to_string_lossy()),
        crate::recent::ago(crate::recent::now() - project.opened_at)
    ));
    let open = project.path.clone();
    let menu = project.path.clone();
    let right = project.path.clone();
    row(("start-project", index), name.clone(), theme)
        .debug_selector(move || format!("start-project-{index}"))
        .child(icon(
            if project.pinned { "pin" } else { "folder" },
            14.,
            if missing { theme.warning } else { theme.accent },
        ))
        .child(text(name))
        .children(note.map(|note| {
            div()
                .max_w(px(70.))
                .truncate()
                .text_size(ui_text(11.))
                .text_color(rgb(if missing { theme.warning } else { theme.muted }))
                .child(note)
        }))
        .child(
            crate::ui::icon_button(
                ("start-project-actions", index),
                "ellipsis",
                t("Project actions"),
                theme,
            )
            .size(px(crate::ui::COMPACT_HEIGHT))
            .mr(px(-6.))
            .tab_index(0)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(ChooseProject {
                    path: menu.clone(),
                    menu: true,
                });
            })),
        )
        .tooltip(move |window, cx| crate::ui::tooltip(hover.clone()).build(window, cx))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(ChooseProject {
                    path: right.clone(),
                    menu: true,
                });
            }),
        )
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(ChooseProject {
                path: open.clone(),
                menu: false,
            })
        }))
        .into_any_element()
}

impl Pane {
    /// Read the cards' contents off the main thread, once per prompt.
    pub(super) fn load_start(&mut self, cx: &mut Context<Self>) {
        if self.start.load.is_some() {
            return;
        }
        let shell = self.shell_context();
        let cwd = shell
            .cwd
            .filter(|_| !shell.remote && !self.terminal.is_ssh());
        self.start.tasks.clear();
        // Folders may have been moved since the last prompt.
        crate::recent::check(cx);
        let task = cx.background_spawn(async move {
            let tasks = cwd
                .as_deref()
                .map(rakit_terminal::completion::project_tasks)
                .unwrap_or_default();
            DataDir::from_env().ok().map(|d| (read(&d), tasks))
        });
        self.start.load = Some(cx.spawn(async move |this, cx| {
            let Some(((folders, hosts, saved), tasks)) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.start.tasks = tasks;
                (this.start.folders, this.start.hosts, this.start.saved) = (folders, hosts, saved);
                cx.notify();
            });
        }));
    }

    /// The greeting and cards. A remote shell shows the greeting alone: the
    /// cards are about this Mac.
    pub(super) fn start_cards(&self, theme: Theme, area: Size<Pixels>, cx: &Context<Self>) -> Div {
        let local =
            !self.floating && !self.terminal.is_ssh() && !self.terminal.shell_context().remote;
        let projects = crate::recent::list(cx);
        let wanted = if local {
            [
                self.composer_ready() && !self.start.tasks.is_empty(),
                !projects.is_empty(),
                !self.start.folders.is_empty(),
                !self.start.hosts.is_empty(),
                self.composer_ready() && !self.start.saved.is_empty(),
            ]
        } else {
            [false; 5]
        };
        let fit = fit(
            f32::from(area.width).min(664.),
            f32::from(area.height),
            wanted.iter().filter(|wanted| **wanted).count(),
        );
        // Later cards are the first to go.
        let mut left = fit.cards;
        let shown = wanted.map(|wanted| {
            let shown = wanted && left > 0;
            left -= usize::from(shown);
            shown
        });
        let mut cards = div().flex().flex_wrap().items_start().gap(px(CARD_GAP));
        if shown[0] {
            let rows =
                self.start
                    .tasks
                    .iter()
                    .take(fit.rows)
                    .enumerate()
                    .map(|(index, command)| {
                        let command = command.clone();
                        row(("start-task", index), command.clone(), theme)
                            .child(icon("terminal", 14., theme.accent))
                            .child(text(command.clone()))
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                let _ = pane.insert_saved(&command, true, window, cx);
                            }))
                            .into_any_element()
                    });
            cards = cards.child(card("Project tasks", rows.collect(), theme));
        }
        if shown[1] {
            let rows = projects
                .iter()
                .take(fit.rows)
                .enumerate()
                .map(|(index, project)| project_row(index, project, theme, cx));
            cards = cards.child(card("Recent projects", rows.collect(), theme));
        }
        if shown[2] {
            let rows = self
                .start
                .folders
                .iter()
                .take(fit.rows)
                .enumerate()
                .map(|(index, path)| {
                    let target = path.clone();
                    let label = super::short_path(path);
                    row(("start-folder", index), label.clone(), theme)
                        .child(icon("folder", 14., theme.accent))
                        .child(text(label))
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            pane.input_focus(cx).focus(window, cx);
                            pane.change_directory(&target, window, cx);
                        }))
                        .into_any_element()
                });
            cards = cards.child(card("Recent folders", rows.collect(), theme));
        }
        if shown[3] {
            let rows = self
                .start
                .hosts
                .iter()
                .take(fit.rows)
                .enumerate()
                .map(|(index, host)| {
                    let target = host.clone();
                    let label = if host.label.is_empty() {
                        host.address.clone()
                    } else {
                        host.label.clone()
                    };
                    row(("start-host", index), label.clone(), theme)
                        .child(icon("server", 14., theme.success))
                        .child(text(label))
                        .child(
                            div()
                                .text_size(ui_text(11.))
                                .text_color(rgb(theme.muted))
                                .child(host.username.clone()),
                        )
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(OpenHost(target.clone()))))
                        .into_any_element()
                });
            cards = cards.child(card("SSH hosts", rows.collect(), theme));
        }
        if shown[4] {
            let rows = self
                .start
                .saved
                .iter()
                .take(fit.rows)
                .enumerate()
                .map(|(index, entry)| {
                    let command = entry.command.clone();
                    row(("start-saved", index), entry.name.clone(), theme)
                        .child(icon("bookmark", 14., theme.secondary))
                        .child(text(entry.name.clone()))
                        // Filled in, never run: the user presses Enter.
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            let command = command.clone();
                            pane.composer
                                .update(cx, |editor, cx| editor.set_value(command, window, cx));
                            pane.composer_focus(cx).focus(window, cx);
                        }))
                        .into_any_element()
                });
            cards = cards.child(card("Saved commands", rows.collect(), theme));
        }
        let greeting = fit.greeting.then(|| {
            div()
                .child(
                    div()
                        .text_size(ui_text(22.))
                        .line_height(ui_text(30.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.heading))
                        .child(t(greeting())),
                )
                .child(
                    div()
                        .text_color(rgb(theme.muted))
                        .child(t("Where to next?")),
                )
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(greeting)
            .children((fit.cards > 0).then_some(cards))
    }
}

#[cfg(test)]
mod tests {
    use super::{Fit, fit};

    #[test]
    fn a_small_pane_shows_less_instead_of_cutting_off() {
        let shown = |greeting, cards, rows| Fit {
            greeting,
            cards,
            rows,
        };
        assert_eq!(fit(664., 284., 4), shown(true, 3, 2));
        assert_eq!(fit(1000., 600., 3), shown(true, 3, 3));
        // A 640 by 420 window.
        assert_eq!(fit(628., 284., 2), shown(true, 2, 2));
        // Too narrow for a second card under this height.
        assert_eq!(fit(300., 284., 2), shown(true, 1, 2));
        assert_eq!(fit(628., 160., 2), shown(false, 0, 0));
    }
}
