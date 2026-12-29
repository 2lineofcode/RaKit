//! The hover card of a terminal tab: where it is and what it is doing.

use super::Workspace;
use crate::icons::icon;
use crate::motion::Motion;
use crate::prefs::Prefs;
use crate::ui;
use gpui::{prelude::*, *};
use rakit_core::i18n::t;
use rakit_core::theme::Theme;
use rakit_terminal::AgentStatus;

type GitSummary = (String, usize, Option<(u64, u64)>);

/// A snapshot taken when the pointer arrives.
pub(super) struct TabCard {
    glyph: &'static str,
    title: String,
    shortcut: Option<usize>,
    path: Option<String>,
    git: Option<GitSummary>,
    agent: Option<(&'static str, Option<AgentStatus>)>,
    busy: bool,
    exit: Option<u8>,
    seconds: Option<f64>,
    command: Option<String>,
    panes: usize,
}

impl Workspace {
    pub(super) fn tab_card(&self, tab: u32, cx: &App) -> Option<TabCard> {
        let index = self.index_of(tab)?;
        let tab = &self.tabs[index];
        let pane = self.views[&tab.active].pane.read(cx);
        let shell = pane.shell_context();
        let title = self.title(tab, cx);
        let path = super::tabs::folder_label(pane).filter(|path| *path != title);
        Some(TabCard {
            glyph: if self.views[&tab.active].ssh.is_some() || pane.in_ssh() {
                "server"
            } else if path.is_some() || title.contains('/') {
                "folder"
            } else {
                "terminal"
            },
            title,
            shortcut: (index < 9).then_some(index + 1),
            path,
            git: pane.git_summary().map(|git| {
                let lines = git.lines.as_ref().map(|lines| (lines.added, lines.removed));
                (git.branch.clone(), git.files, lines)
            }),
            agent: pane.detected_agent().map(|name| (name, shell.agent.status)),
            busy: shell.busy,
            exit: shell.exit_status,
            seconds: shell.command_duration.map(|time| time.as_secs_f64()),
            command: pane.last_command(),
            panes: tab.layout.panes().len(),
        })
    }
}

pub(super) fn agent_state(status: Option<AgentStatus>, theme: Theme) -> (&'static str, u32) {
    match status {
        Some(AgentStatus::Working) => (t("Working"), theme.accent),
        Some(AgentStatus::Blocked) => (t("Waiting for you"), theme.warning),
        Some(AgentStatus::Done) => (t("Done"), theme.success),
        Some(AgentStatus::Failed) => (t("Failed"), theme.error),
        Some(AgentStatus::Cancelled) => (t("Cancelled"), theme.muted),
        None => (t("Running"), theme.success),
    }
}

impl TabCard {
    /// The state in words and its color.
    fn state(&self, theme: Theme) -> (String, u32) {
        if let Some((name, status)) = self.agent {
            let (state, color) = agent_state(status, theme);
            return (format!("{name} · {state}"), color);
        }
        if self.busy {
            return (t("Running").to_string(), theme.success);
        }
        let took = self
            .seconds
            .map(|seconds| format!(" · {seconds:.1}s"))
            .unwrap_or_default();
        match self.exit {
            Some(0) => (format!("{}{took}", t("Succeeded")), theme.success),
            Some(code) => (format!("{} ({code}){took}", t("Failed")), theme.error),
            None => (t("Idle").to_string(), theme.muted),
        }
    }
}

impl Render for TabCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let (state, color) = self.state(theme);
        let line = || div().flex().items_center().gap(px(6.)).min_w_0();
        let muted = |text: String| div().text_color(rgb(theme.muted)).child(text);
        ui::hover_card(theme)
            .child(
                line()
                    .child(icon(self.glyph, 14., theme.heading))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme.heading))
                            .child(self.title.clone()),
                    )
                    .children(self.shortcut.map(|number| {
                        muted(rakit_core::keybindings::format_chord(&format!(
                            "cmd+{number}"
                        )))
                    })),
            )
            .children(self.path.clone().map(|path| {
                muted(path)
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
            }))
            .child(div().h(px(1.)).my(px(2.)).bg(rgb(theme.line)))
            .child(
                line()
                    .child(div().flex_none().size(px(6.)).rounded_full().bg(rgb(color)))
                    .child(state),
            )
            .children(self.git.clone().map(|(branch, files, lines)| {
                line()
                    .child(icon("git-branch", 11., theme.success))
                    .child(div().min_w_0().truncate().child(branch))
                    .children((files > 0).then(|| muted(format!("{files} {}", t("files")))))
                    .children(lines.filter(|_| files > 0).map(|(added, removed)| {
                        line()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_color(rgb(theme.success))
                                    .child(format!("+{added}")),
                            )
                            .child(
                                div()
                                    .text_color(rgb(theme.error))
                                    .child(format!("−{removed}")),
                            )
                    }))
            }))
            .children(self.command.clone().map(|command| {
                div()
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(ui::CONTROL_RADIUS))
                    .bg(rgb(theme.control))
                    .font_family(Prefs::get(cx).settings.font_family.clone())
                    .truncate()
                    .child(command)
            }))
            .children((self.panes > 1).then(|| muted(format!("{} {}", self.panes, t("panes")))))
            .menu_in("tab-card")
    }
}
