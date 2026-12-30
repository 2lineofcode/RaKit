mod menu;
mod process;
use crate::{motion::Motion, ui::Kind};

use super::{
    metrics::{memory, number},
    table::Menu,
    tree::COLUMNS,
    *,
};
use rakit_network::system_monitor::{Action, process_details, reveal_process, stop_process};

pub(super) struct StopRequest {
    process: Process,
    action: Action,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    pending: bool,
    error: Option<String>,
}

impl Monitor {
    pub(super) fn open_details(
        &mut self,
        process: Process,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        self.kpi_detail = None;
        let id = process.identity.clone();
        let focus = cx.focus_handle().tab_stop(true);
        let previous = window.focused(cx);
        focus.focus(window, cx);
        self.dialog = Some(ProcessDialog {
            process,
            details: None,
            focus,
            previous,
            busy: false,
            message: None,
        });
        let request = cx.background_spawn({
            let id = id.clone();
            async move { process_details(&id) }
        });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(dialog) = this.dialog.as_mut().filter(|d| d.process.identity == id) {
                    dialog.details = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn finder(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        if dialog.busy {
            return;
        }
        dialog.busy = true;
        let id = dialog.process.identity.clone();
        let job = cx.background_spawn({
            let id = id.clone();
            async move { reveal_process(&id) }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(dialog) = this.dialog.as_mut().filter(|d| d.process.identity == id) {
                    dialog.busy = false;
                    dialog.message = result.err();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm(
        &mut self,
        process: Process,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.stop.is_some()
            || !self
                .processes
                .iter()
                .any(|p| p.identity == process.identity && p.can_signal)
        {
            return;
        }
        let previous = self.menu_return_focus.take().or_else(|| window.focused(cx));
        let focus = cx.focus_handle().tab_stop(true);
        focus.focus(window, cx);
        self.menu = None;
        self.stop = Some(StopRequest {
            process,
            action,
            focus,
            previous,
            pending: false,
            error: None,
        });
        cx.notify();
    }

    pub(super) fn cancel_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stop.as_ref().is_some_and(|stop| stop.pending) {
            return;
        }
        if let Some(previous) = self.stop.take().and_then(|stop| stop.previous) {
            if previous.is_rendered(window) {
                previous.focus(window, cx);
            } else {
                self.focus(window, cx);
            }
        }
        cx.notify();
    }

    fn submit_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stop) = self.stop.as_mut().filter(|stop| !stop.pending) else {
            return;
        };
        stop.pending = true;
        stop.error = None;
        let id = stop.process.identity.clone();
        let action = stop.action;
        let job = cx.background_spawn({
            let id = id.clone();
            async move { stop_process(&id, action) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(stop) = this
                    .stop
                    .as_mut()
                    .filter(|stop| stop.process.identity == id)
                {
                    stop.pending = false;
                    match result {
                        Ok(()) => {
                            this.notice = Some(rakit_core::i18n::tf(
                                "Signal sent to {0}.",
                                &[&stop.process.name],
                            ));
                            this.cancel_stop(window, cx);
                        }
                        Err(error) => stop.error = Some(error),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn stop_dialog(
        &self,
        stop: &StopRequest,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let viewport = window.viewport_size();
        let label = action_label(stop.action);
        let description = match stop.action {
            Action::Terminate => "This asks the process to exit. Unsaved work may be lost.",
            Action::ForceQuit => "This stops the process immediately. Unsaved work may be lost.",
        };
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("monitor-stop-backdrop")
                    .w(viewport.width)
                    .h(viewport.height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .occlude()
                    .bg(rgba(0x00000080))
                    .text_color(rgb(theme.text))
                    .text_size(ui_text(12.))
                    .on_click(cx.listener(|this, _, window, cx| this.cancel_stop(window, cx)))
                    .child(
                        crate::ui::dialog(theme)
                            .id("monitor-stop-dialog")
                            .role(Role::AlertDialog)
                            .aria_label(t(label))
                            .w(px(400.).min(viewport.width - px(32.)))
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(crate::ui::dialog_header("debug-stop", t(label), theme))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                                        "{} (PID {})",
                                        stop.process.name, stop.process.pid
                                    )))
                                    .child(
                                        div()
                                            .text_color(rgb(theme.secondary))
                                            .child(t(description)),
                                    ),
                            )
                            .children(stop.error.as_ref().map(|error| {
                                div()
                                    .text_color(rgb(theme.error))
                                    .child(rakit_core::i18n::translate(error))
                            }))
                            .child(
                                crate::ui::dialog_footer(theme)
                                    .child(
                                        crate::ui::dialog_button(
                                            "monitor-stop-cancel",
                                            t("Cancel"),
                                            crate::ui::Kind::Plain,
                                            !stop.pending,
                                            theme,
                                        )
                                        .track_focus(&stop.focus)
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.cancel_stop(window, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        crate::ui::dialog_button(
                                            "monitor-stop-submit",
                                            t(if stop.pending { "Processing…" } else { label }),
                                            crate::ui::Kind::Danger,
                                            !stop.pending,
                                            theme,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.submit_stop(window, cx)
                                            }),
                                        ),
                                    ),
                            ),
                    ),
            ),
        )
        .with_priority(5)
    }

    fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.menu = None;
        if let Some(dialog) = &mut self.dialog {
            dialog.message = Some("Copied to clipboard.".into());
        } else {
            self.notice = Some("Copied to clipboard.".into());
        }
        cx.notify();
    }
}

fn action_label(action: Action) -> &'static str {
    match action {
        Action::Terminate => "Terminate",
        Action::ForceQuit => "Force Quit",
    }
}
