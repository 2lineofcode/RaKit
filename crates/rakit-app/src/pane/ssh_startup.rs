//! SSH startup progress and reconnect controls. PTY output takes priority over overlays.

use super::{Pane, ReconnectSsh};
use crate::prefs::ui_text;
use crate::ui::{self, Enabled};
use crate::{icons::icon, motion::Motion};
use gpui::{prelude::*, *};
use gpui_kit::component::{Disableable, Sizable, button::Button};
use rakit_core::i18n::t;
use rakit_core::theme::Theme;
use rakit_terminal::{SshStage, SshStartup};
use std::{
    cell::RefCell,
    collections::HashMap,
    time::{Duration, Instant},
};

const SETTLE: Duration = Duration::from_secs(8);
/// Delay before showing Cancel on the loading overlay.
const PATIENCE: Duration = Duration::from_secs(4);

thread_local! {
    /// Seconds the last connection to each destination took, until the app quits.
    static DURATIONS: RefCell<HashMap<String, f32>> = RefCell::default();
}

/// The host in `ssh [options] destination`.
fn destination(command: &str) -> Option<&str> {
    let mut words = command.split_whitespace().skip_while(|word| *word != "ssh");
    words.next()?;
    while let Some(word) = words.next() {
        match word {
            "-p" | "-l" | "-i" | "-F" | "-J" | "-b" | "-c" | "-m" | "-e" | "-o" => {
                words.next();
            }
            option if option.starts_with('-') => {}
            host => return Some(host),
        }
    }
    None
}

#[derive(Default)]
pub(super) struct StartupDisplay {
    tick: Option<(Instant, Task<()>)>,
    /// Since when the server's shell has been starting, after sign-in.
    shell_since: Option<Instant>,
    host: Option<String>,
    cancelling: Option<Instant>,
}

impl Pane {
    pub(super) fn render_ssh_recovery(
        &self,
        status: &'static str,
        empty: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let action = if self.reconnecting {
            t("Reconnecting…")
        } else {
            t("Reconnect")
        };
        let reconnect = ui::primary_button("ssh-reconnect", action, theme)
            .text_size(ui_text(13.))
            .enabled(!self.reconnecting)
            .when(!self.reconnecting, |button| {
                button
                    .tab_index(0)
                    .focus_visible(move |button| {
                        button
                            .bg(rgb(theme.accent_contrast))
                            .text_color(rgb(theme.accent))
                    })
                    .on_click(cx.listener(|pane, _, window, cx| {
                        if !pane.reconnecting {
                            pane.focus.focus(window, cx);
                            cx.emit(ReconnectSsh);
                        }
                    }))
            });
        let content = div().flex().items_center().gap(px(12.));
        if empty {
            let identity = self.ssh_identity.as_ref();
            content
                .absolute()
                .inset_0()
                .flex_col()
                .justify_center()
                .px(px(16.))
                .text_center()
                .child(
                    div()
                        .size(px(40.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(rgb(theme.control))
                        .child(icon("plug", 20., theme.secondary)),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .truncate()
                                .text_size(ui_text(18.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme.heading))
                                .child(identity.map_or(t(status), |(name, _)| name).to_owned()),
                        )
                        .children(identity.map(|(_, address)| {
                            div()
                                .truncate()
                                .text_size(ui_text(12.))
                                .text_color(rgb(theme.secondary))
                                .child(address.clone())
                        }))
                        .children(identity.map(|_| {
                            div()
                                .text_size(ui_text(13.))
                                .text_color(rgb(theme.muted))
                                .child(t(status))
                        })),
                )
                .child(reconnect)
        } else {
            content
                .flex_none()
                .px(px(12.))
                .py(px(8.))
                .border_t_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.terminal.background))
                .text_size(ui_text(12.))
                .text_color(rgb(theme.secondary))
                .child(icon("plug", 16., theme.secondary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .children(self.ssh_identity.as_ref().map(|(name, _)| {
                            div()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme.heading))
                                .child(name.clone())
                        }))
                        .child(t(status)),
                )
                .child(reconnect)
        }
    }

    pub(super) fn render_ssh_startup(
        &mut self,
        progress: Option<SshStartup>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, Option<AnyElement>) {
        let Some(progress) = progress else {
            let finished = std::mem::take(&mut self.ssh_startup);
            if let (Some((since, _)), Some(host)) = (finished.tick, finished.host)
                && self.terminal.shell_context().remote_cwd.is_some()
            {
                DURATIONS.with_borrow_mut(|map| map.insert(host, since.elapsed().as_secs_f32()));
            }
            return (None, None);
        };
        let started = progress.started;
        if self
            .ssh_startup
            .tick
            .as_ref()
            .is_none_or(|(since, _)| *since != started)
        {
            let tick = cx.spawn(async move |pane, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let active = pane.update(cx, |pane, cx| {
                        let active = pane
                            .terminal
                            .shell_context()
                            .ssh_startup
                            .is_some_and(|current| current.started == started);
                        if active {
                            cx.notify();
                        }
                        active
                    });
                    if !matches!(active, Ok(true)) {
                        break;
                    }
                }
            });
            self.ssh_startup.tick = Some((started, tick));
            self.ssh_startup.shell_since = None;
            self.ssh_startup.host = self
                .running
                .as_ref()
                .and_then(|run| destination(run.command()))
                .map(str::to_owned);
        }
        let cancelling = self.ssh_startup.cancelling == Some(started);
        let stage = if cancelling {
            "Cancelling SSH connection…"
        } else {
            match progress.stage {
                SshStage::PreparingTerminal => "Preparing SSH terminal…",
                SshStage::CheckingConfig => "Checking OpenSSH configuration…",
                SshStage::OpeningConnection => "Opening SSH connection…",
                SshStage::StartingRemoteShell => "Starting remote shell…",
            }
        };
        let seconds = started.elapsed().as_secs();
        let elapsed = format!("Elapsed {} s", seconds);
        let cancel = Button::new("cancel-ssh-startup")
            .small()
            .outline()
            .label(t("Cancel"))
            .disabled(cancelling)
            .on_click(cx.listener(move |pane, _, window, cx| {
                if pane.terminal.cancel_ssh_startup(started) {
                    pane.ssh_startup.cancelling = Some(started);
                    pane.focus.focus(window, cx);
                    cx.notify();
                }
            }));
        // Sign-in prompts need the terminal at once. What a login shell prints while
        // it starts does not, unless it goes on long enough to be asking something.
        let starting = progress.stage == SshStage::StartingRemoteShell;
        let settling = starting
            && self
                .ssh_startup
                .shell_since
                .get_or_insert_with(Instant::now)
                .elapsed()
                < SETTLE;
        if progress.has_output && !settling {
            let status = div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(4.))
                .border_t_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.panel))
                .text_size(ui_text(11.))
                .text_color(rgb(theme.secondary))
                .child(div().flex_1().truncate().child(stage))
                .child(elapsed)
                .child(cancel);
            return (None, Some(status.into_any_element()));
        }

        let current = match progress.stage {
            SshStage::PreparingTerminal | SshStage::CheckingConfig => 0,
            SshStage::OpeningConnection => 1,
            SshStage::StartingRemoteShell => 2,
        };
        let first = if progress.stage == SshStage::PreparingTerminal {
            "Prepare the terminal"
        } else {
            "Check OpenSSH configuration"
        };
        let steps = [first, "Connect and sign in", "Start the remote shell"];
        let steps = steps.into_iter().enumerate().map(|(index, label)| {
            let mark = if index < current {
                icon("check", 13., theme.success).into_any_element()
            } else if index == current {
                icon("loader", 13., theme.accent)
                    .with_animation(
                        "ssh-startup-spinner",
                        Animation::new(Duration::from_millis(900)).repeat(),
                        |icon, delta| {
                            icon.with_transformation(Transformation::rotate(percentage(delta)))
                        },
                    )
                    .into_any_element()
            } else {
                div()
                    .size(px(5.))
                    .rounded_full()
                    .bg(rgb(theme.control_border))
                    .into_any_element()
            };
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().w(px(14.)).flex().justify_center().child(mark))
                .child(label)
                .text_color(rgb(if index == current {
                    theme.text
                } else {
                    theme.muted
                }))
        });
        // The stages have no measurable share, so the bar only shows life.
        let bar = div()
            .relative()
            .h(px(2.))
            .w_full()
            .overflow_hidden()
            .rounded_full()
            .bg(rgb(theme.line))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .h_full()
                    .w(relative(0.3))
                    .rounded_full()
                    .bg(rgb(theme.accent))
                    .with_animation(
                        "ssh-startup-bar",
                        Animation::new(Duration::from_millis(1300))
                            .repeat()
                            .with_easing(ease_in_out),
                        |bar, delta| bar.left(relative(-0.3 + 1.3 * delta)),
                    ),
            );
        let usual = self
            .ssh_startup
            .host
            .as_ref()
            .and_then(|host| DURATIONS.with_borrow(|map| map.get(host).copied()));
        let timing = match usual {
            Some(usual) if (seconds as f32) <= usual => {
                format!("{seconds} s · about {} s last time", usual.round().max(1.))
            }
            Some(_) => format!("{seconds} s · slower than last time"),
            None => format!("{seconds} s"),
        };
        let name = self
            .ssh_startup
            .host
            .clone()
            .unwrap_or_else(|| "SSH connection".into());
        let card = div()
            .w_full()
            .max_w(px(300.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .size(px(48.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(12.))
                    .bg(rgb(theme.accent_soft))
                    .child(icon("server", 24., theme.accent)),
            )
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .font_family("Menlo")
                    .text_size(ui_text(14.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme.text))
                    .child(name),
            )
            .child(bar)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    .text_size(ui_text(12.))
                    .children(steps),
            )
            .child(
                div()
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.muted))
                    .child(if cancelling {
                        "Cancelling…".to_owned()
                    } else {
                        timing
                    }),
            )
            // Keeps its height while empty, so nothing above it jumps.
            .child(
                div()
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .when(started.elapsed() >= PATIENCE, |row| row.child(cancel)),
            );
        let overlay = div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .px(px(16.))
            .overflow_hidden()
            .bg(rgb(theme.terminal.background))
            .font_family(".SystemUIFont")
            .child(card.rise_in("ssh-startup"));
        (Some(overlay.into_any_element()), None)
    }
}
