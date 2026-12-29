//! The offer to save the host, or its password, that a typed `ssh` command
//! just logged in with.

use super::Pane;
use crate::prefs::ui_text;
use gpui::prelude::*;
use gpui::*;
use rakit_core::{DataDir, i18n::t, i18n::tf, ssh, theme::Theme};
use rakit_terminal::ShellContext;
use std::rc::Rc;
use zeroize::Zeroizing;

/// The offer was accepted; the workspace opens the host form, filled with the
/// password typed into the login dialog if there was one.
pub struct SaveHost(pub ssh::Host, pub Option<Rc<Zeroizing<String>>>);

impl EventEmitter<SaveHost> for Pane {}

#[derive(Default)]
pub(super) struct SshOffer {
    /// The connection already looked at, so each is offered once.
    session: u64,
    found: Option<Found>,
}

struct Found {
    target: ssh::Target,
    /// A new host, or a saved one that lacks its password.
    host: ssh::Host,
    password: Option<Rc<Zeroizing<String>>>,
}

impl Pane {
    /// Once the server's shell is up, so the login worked, look the target up.
    pub(super) fn update_ssh_offer(&mut self, shell: &ShellContext, cx: &mut Context<Self>) {
        if self.floating {
            return;
        }
        if self.ssh_offer.session != shell.remote_session {
            self.ssh_offer.found = None;
        }
        if !shell.remote || shell.remote_history_host.is_none() {
            return;
        }
        let session = shell.remote_session;
        if self.ssh_offer.session == session {
            return;
        }
        self.ssh_offer.session = session;
        // Taken for every connection, so one that offers nothing drops it too.
        let password = self.terminal.take_ssh_password().map(Rc::new);
        let Some(target) = shell.ssh_target.clone() else {
            return;
        };
        let has_password = password.is_some();
        let task = cx.background_spawn(async move {
            DataDir::from_env()
                .ok()
                .and_then(|data| ssh::offer(&data, &target, has_password))
                .map(|host| (target, host))
        });
        cx.spawn(async move |pane, cx| {
            let found = task.await;
            let _ = pane.update(cx, |pane, cx| {
                if pane.ssh_offer.session == session {
                    pane.ssh_offer.found = found.map(|(target, host)| Found {
                        target,
                        host,
                        password,
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn render_ssh_offer(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let found = self.ssh_offer.found.as_ref()?;
        let target = found.target.clone();
        let question = match (found.host.id, &found.password) {
            (0, None) => "Save {0} to SSH hosts?",
            (0, Some(_)) => "Save {0} and its password to SSH hosts?",
            _ => "Save the password for {0}?",
        };
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .px(px(14.))
                .py(px(6.))
                .text_size(ui_text(12.))
                .text_color(rgb(theme.secondary))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(160.))
                        .child(tf(question, &[&target.name()])),
                )
                .child(
                    crate::ui::primary_button("ssh-offer-save", t("Save"), theme).on_click(
                        cx.listener(move |pane, _, _, cx| {
                            if let Some(found) = pane.ssh_offer.found.take() {
                                cx.emit(SaveHost(found.host, found.password));
                            }
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    crate::ui::button("ssh-offer-later", t("Not now"), theme).on_click(
                        cx.listener(|pane, _, _, cx| {
                            pane.ssh_offer.found = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    crate::ui::button("ssh-offer-never", t("Don't ask for this host"), theme)
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.ssh_offer.found = None;
                            let target = target.clone();
                            cx.background_spawn(async move {
                                if let Ok(data) = DataDir::from_env()
                                    && let Err(error) = ssh::ignore(&data, &target)
                                {
                                    eprintln!("{error}");
                                }
                            })
                            .detach();
                            cx.notify();
                        })),
                ),
        )
    }
}
