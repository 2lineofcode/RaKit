//! The main workspace owns tracking even when the inbox is closed.
use super::{
    notifications::{AgentSeen, notify_agent},
    *,
};
use rakit_terminal::agent::external::{Id, Listener, Session};

#[derive(Default)]
pub(super) struct Tracking {
    stop: Option<async_channel::Sender<()>>,
    task: Option<Task<()>>,
}

impl Tracking {
    pub(super) fn stop(&mut self) -> Task<()> {
        self.stop.take();
        self.task.take().unwrap_or_else(|| Task::ready(()))
    }
}

impl Workspace {
    pub(super) fn sync_external(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let enabled =
            !self.sessions.borrow().shutting_down && Prefs::get(cx).settings.external_agents;
        if enabled == self.external.stop.is_some() {
            return;
        }
        if !enabled {
            self.external.stop.take();
            self.set_external_sessions(Vec::new(), cx);
            return;
        }

        let (stop, stopped) = async_channel::bounded::<()>(1);
        self.external.stop = Some(stop);
        let data = self.data_dir.clone();
        let previous = self.external.task.take();
        self.external.task = Some(cx.spawn_in(window, async move |this, cx| {
            // A rapid off/on must wait for the old socket to be removed.
            if let Some(previous) = previous {
                previous.await;
            }
            if stopped.is_closed() {
                return;
            }
            if let Ok(listener) = cx.background_spawn(async move { Listener::start(&data) }).await {
                let mut seen = HashMap::<Id, AgentSeen>::new();
                while let Some(sessions) = futures_lite::future::or(
                    async {
                        let _ = stopped.recv().await;
                        None
                    },
                    async { listener.updates.recv().await.ok() },
                )
                .await
                {
                    if stopped.is_closed() {
                        break;
                    }
                    let updated = this.update_in(cx, |ws, window, cx| {
                        seen.retain(|id, _| sessions.iter().any(|s| s.id == *id));
                        let enabled = Prefs::get(cx).settings.notify_external_agents;
                        for s in &sessions {
                            notify_agent(
                                seen.entry(s.id).or_default(),
                                &s.state,
                                Some(s.name),
                                true,
                                enabled,
                                window,
                                cx,
                            );
                        }
                        ws.set_external_sessions(sessions, cx);
                    });
                    if updated.is_err() {
                        break;
                    }
                }
                cx.background_spawn(async move { listener.stop() }).await;
            }
            if !stopped.is_closed() {
                let _ = this.update_in(cx, |ws, window, cx| {
                    ws.set_external_sessions(Vec::new(), cx);
                    ui::Toast::error(t(
                        "External agent tracking is unavailable. Turn tracking off and on to retry.",
                    ))
                    .show(window, cx);
                });
            }
        }));
    }

    pub(super) fn set_external_sessions(&mut self, sessions: Vec<Session>, cx: &mut Context<Self>) {
        self.external_sessions = sessions;
        self.refresh_agents(cx);
        cx.notify();
    }

    pub(super) fn focus_external(&self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.external_sessions.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        let focused = cx.background_spawn(async move { session.focus() });
        cx.spawn_in(window, async move |this, cx| {
            if !focused.await {
                let _ = this.update_in(cx, |_, window, cx| {
                    ui::Toast::warn(t("Could not focus the source application.")).show(window, cx);
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::Prefs;
    use crate::workspace::test_support::{open, wait};
    use gpui::TestAppContext;
    use std::{
        fs,
        path::Path,
        process::{Command, Stdio},
    };

    #[gpui::test]
    fn dev_agents_use_only_the_isolated_listener(cx: &mut TestAppContext) {
        let (harness, view, cx) = open(cx);
        let dir = harness.root.path().join("agents");
        let socket = dir.join("agent.sock");
        assert!(!socket.exists());
        cx.update(|_, cx| cx.global_mut::<Prefs>().settings.external_agents = true);
        wait(cx, |_| dir.join("codex.json").exists());
        assert!(socket.exists());
        if Path::new("/usr/bin/nc").exists() {
            let bin = harness.root.path().join("test tools");
            fs::create_dir(&bin).unwrap();
            for (name, variable, file) in [
                ("claude", "CLAUDE_CONFIG_DIR", "settings.json"),
                ("codex", "CODEX_HOME", "hooks.json"),
            ] {
                fs::copy("/bin/sh", bin.join(name)).unwrap();
                let mut child = Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/dev-agent"))
                    .current_dir(&bin)
                    .env_clear()
                    .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
                    .env("RAKIT_DATA_DIR", harness.root.path())
                    .env("RAKIT_AGENT_TOKEN", "inherited")
                    .args([name, "-c", r#"
                        set -eu
                        test "$1" = 'two words'
                        test -z "${RAKIT_AGENT_TOKEN+x}"
                        hook=$(python3 -c 'import json,os,sys; print(json.load(open(os.path.join(os.environ[sys.argv[1]],sys.argv[2])))["hooks"]["SessionStart"][0]["hooks"][0]["command"])' "$2" "$3")
                        /bin/sh -c "$hook" </dev/null
                        read line || exit 23
                    "#, name, "two words", variable, file])
                    .stdin(Stdio::piped())
                    .spawn().unwrap();
                wait(cx, |cx| {
                    assert!(child.try_wait().unwrap().is_none());
                    view.read_with(cx, |ws, _| {
                        ws.external_sessions
                            .iter()
                            .any(|s| s.id.agent == name && s.cwd.as_deref() == bin.to_str())
                    })
                });
                assert_eq!(child.wait().unwrap().code(), Some(23));
                assert!(
                    !fs::read_dir(&dir)
                        .unwrap()
                        .any(|f| f.unwrap().path().is_dir())
                );
            }
        }
        cx.update(|_, cx| cx.global_mut::<Prefs>().settings.external_agents = false);
        wait(cx, |cx| {
            !socket.exists() && view.read_with(cx, |ws, _| ws.external_sessions.is_empty())
        });
        harness.close(cx);
    }
}
