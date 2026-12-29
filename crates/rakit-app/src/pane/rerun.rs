//! Running a finished block's command again, through the composer's own
//! submission path. The draft being typed is left alone.

use super::Pane;
use gpui::{prelude::*, *};
use rakit_core::{
    i18n::{t, tf},
    risk::looks_destructive,
};
use rakit_terminal::Block;

/// What has to be shown before a command runs again.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Review {
    /// Where it ran, when that is not where it would run now.
    moved_from: Option<String>,
    destructive: bool,
}

impl Review {
    fn needed(&self) -> bool {
        self.moved_from.is_some() || self.destructive
    }
}

impl Pane {
    /// Whether a block holds a shell command of its own. Input typed into a
    /// running program never becomes a block, and starting a CLI agent would
    /// send it its prompt again.
    pub(super) fn can_rerun(&self, block: &Block, cx: &App) -> bool {
        let command = block.command.trim();
        !command.is_empty()
            && command.len() <= 64 * 1024
            && !command.split(['\n', ';', '|', '&']).any(|part| {
                part.split_whitespace()
                    .find(|word| {
                        !word.contains('=')
                            && !word.starts_with('-')
                            && !matches!(
                                *word,
                                "env" | "nohup" | "exec" | "command" | "npx" | "bunx"
                            )
                    })
                    .is_some_and(|program| super::attach::agent_named(program, None).is_some())
            })
            && super::attach::custom_agent(
                command,
                &crate::prefs::Prefs::get(cx).settings.agent_commands,
            )
            .is_none()
    }

    fn review(&self, block: &Block, session: u64) -> Review {
        let shell = self.shell_context();
        let now = if shell.remote {
            shell.remote_cwd
        } else {
            shell.cwd
        };
        let moved = block.remote_session != session || block.cwd.is_none() || block.cwd != now;
        Review {
            moved_from: moved.then(|| {
                let place = super::blocks::block_place(block, &self.history.homes)
                    .filter(|place| !place.is_empty())
                    .or_else(|| block.cwd.clone())
                    .unwrap_or_else(|| t("Unknown folder").to_owned());
                if block.remote_session == session {
                    place
                } else {
                    format!("{place} · {}", t("another connection"))
                }
            }),
            destructive: looks_destructive(&block.command),
        }
    }

    /// Run a block's command again where the shell is now, asking first when
    /// that place differs or the command may destroy something.
    pub(super) fn rerun(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(block) = self
            .history
            .blocks
            .iter()
            .find(|block| block.id == id)
            .cloned()
        else {
            return;
        };
        if !self.can_rerun(&block, cx) {
            return;
        }
        let Some(target) = self.broadcast_target() else {
            self.composer_error = Some("Wait for an idle shell prompt before rerunning.");
            cx.notify();
            return;
        };
        let review = self.review(&block, target.0);
        if !review.needed() {
            self.broadcast_once(&block.command, target, false, window, cx);
            return;
        }
        let mut detail = block.command.clone();
        if let Some(from) = &review.moved_from {
            detail.push_str("\n\n");
            detail.push_str(&tf("Ran in: {0}", &[from]));
        }
        detail.push('\n');
        detail.push_str(&tf("Will run in: {0}", &[&target.2]));
        if review.destructive {
            detail.push_str("\n\n");
            detail.push_str(t(
                "This command may delete or overwrite data. The check is not complete; read it before running.",
            ));
        }
        let answer = window.prompt(
            if review.destructive {
                PromptLevel::Critical
            } else {
                PromptLevel::Warning
            },
            t("Run this command again?"),
            Some(&detail),
            &[t("Cancel"), t("Run again")],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let _ = this.update_in(cx, |pane, window, cx| {
                // The shell may have moved on while the question was open.
                if !pane.broadcast_once(&block.command, target, false, window, cx) {
                    pane.composer_error =
                        Some("The shell changed, so the command was not run again.");
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::Pane;
    use crate::{pane::bind_composer, prefs::Prefs};
    use rakit_terminal::{Size, Terminal};
    use std::time::{Duration, Instant};

    /// Draw and wait until the shell has reported `blocks` finished commands.
    fn finished(
        pane: &gpui::Entity<Pane>,
        blocks: usize,
        cx: &mut gpui::VisualTestContext,
    ) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            pane.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            let done = pane.read_with(cx, |pane, _| {
                (pane.history.blocks.len() >= blocks && pane.broadcast_target().is_some()).then(
                    || {
                        pane.history
                            .blocks
                            .iter()
                            .map(|block| block.command.clone())
                            .collect::<Vec<_>>()
                    },
                )
            });
            if let Some(done) = done {
                return done;
            }
            assert!(Instant::now() < deadline, "no {blocks} blocks");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[gpui::test]
    fn rerun_keeps_the_draft_asks_when_moved_and_refuses_a_busy_shell(
        cx: &mut gpui::TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        std::fs::create_dir(folder.join("sub")).unwrap();
        let size = Size { cols: 80, rows: 24 };
        let (terminal, _changes, worker) =
            Terminal::start(size, Some(folder.clone()), || Ok(())).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while terminal.shell_context().prompt_revision == 0 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_composer(cx);
            cx.set_global(Prefs::new(Default::default()));
            cx.set_global(crate::history::History::default());
        });
        cx.executor().allow_parking();
        let (pane, cx) = cx.add_window_view(|window, cx| Pane::new(terminal, size, window, cx));
        let run = |command: &str, cx: &mut gpui::VisualTestContext| {
            pane.update_in(cx, |pane, window, cx| {
                assert!(pane.run_command(command, window, cx));
            });
        };
        run("echo again >> count.txt", cx);
        finished(&pane, 1, cx);
        let id = pane.read_with(cx, |pane, _| pane.history.blocks[0].id);
        let count = || {
            std::fs::read_to_string(folder.join("count.txt"))
                .unwrap_or_default()
                .lines()
                .count()
        };
        pane.update_in(cx, |pane, window, cx| {
            pane.set_draft("half typ", window, cx)
        });
        // Same folder and an append: no question, and the draft stays.
        pane.update_in(cx, |pane, window, cx| pane.rerun(id, window, cx));
        assert!(!cx.has_pending_prompt());
        let commands = finished(&pane, 2, cx);
        assert_eq!(commands, ["echo again >> count.txt"; 2]);
        assert_eq!(count(), 2);
        pane.read_with(cx, |pane, cx| {
            assert_eq!(pane.composer.read(cx).value(), "half typ");
        });

        // Elsewhere it asks, and Cancel runs nothing.
        run("cd sub", cx);
        finished(&pane, 3, cx);
        pane.update_in(cx, |pane, window, cx| pane.rerun(id, window, cx));
        assert!(cx.has_pending_prompt());
        let (_, detail) = cx.pending_prompt().unwrap();
        assert!(detail.contains("Ran in:") && detail.contains("Will run in:"));
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(!folder.join("sub/count.txt").exists());
        pane.update_in(cx, |pane, window, cx| pane.rerun(id, window, cx));
        cx.simulate_prompt_answer("Run again");
        finished(&pane, 4, cx);
        assert!(folder.join("sub/count.txt").exists());

        // A running program gets no input from Rerun.
        run("read answer", cx);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !pane.read_with(cx, |pane, _| pane.shell_context().busy) {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        pane.update_in(cx, |pane, window, cx| pane.rerun(id, window, cx));
        assert!(!cx.has_pending_prompt());
        pane.read_with(cx, |pane, _| {
            assert!(
                pane.composer_error
                    .is_some_and(|error| error.contains("idle shell"))
            );
        });
        worker.stop();
        worker.join();
    }

    #[gpui::test]
    fn agent_commands_and_unrecorded_output_cannot_be_rerun(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_composer(cx);
            cx.set_global(Prefs::new(Default::default()));
            cx.set_global(crate::history::History::default());
        });
        cx.executor().allow_parking();
        let size = Size { cols: 80, rows: 24 };
        let dir = tempfile::tempdir().unwrap();
        let (terminal, _changes, worker) =
            Terminal::start(size, Some(dir.path().to_owned()), || Ok(())).unwrap();
        let (pane, cx) = cx.add_window_view(|window, cx| Pane::new(terminal, size, window, cx));
        pane.read_with(cx, |pane, cx| {
            let block = |command: &str| rakit_terminal::Block {
                id: 1,
                command: command.into(),
                cwd: None,
                remote_session: 0,
                exit_status: Some(0),
                seconds: None,
                lines: Vec::new(),
            };
            assert!(pane.can_rerun(&block("make test"), cx));
            assert!(!pane.can_rerun(&block(""), cx));
            assert!(!pane.can_rerun(&block("claude 'fix the bug'"), cx));
            assert!(!pane.can_rerun(&block("env X=1 codex exec hi"), cx));
        });
        worker.stop();
        worker.join();
    }
}
