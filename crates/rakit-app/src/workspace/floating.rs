//! The floating terminal: one shell in a window of its own. The workspace owns
//! its session like any pane, but it is in no tab, so it is not saved with the
//! layout. Closing the window ends the shell.

use super::{
    Blocks, ClearTerminal, ClosePane, CloseTab, FindTerminal, FocusComposer, FontDecrease,
    FontIncrease, OpenAiSettings, SaveBlockCommand, SaveRunbook, TERMINAL_CONTEXT, ToggleFloating,
    Workspace,
};
use crate::{pane::Pane, prefs, prefs::Prefs, ui, window_frame};
use gpui::{prelude::*, *};
use rakit_core::{DataDir, i18n::t};
use serde::{Deserialize, Serialize};
use std::{io::Write, path::PathBuf};

const FILE: &str = "floating-window-frame.json";
const HEADER: f32 = 36.;
/// How far into a border-less window its edges can be dragged.
const EDGE: f32 = 5.;

fn minimum_size() -> Size<Pixels> {
    size(px(420.), px(260.))
}

/// Where the window was, and whether it stayed on top.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    frame: Option<window_frame::Frame>,
    #[serde(default)]
    on_top: bool,
}

fn load(data: &DataDir) -> Saved {
    data.read_small(FILE, 1024)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save(data: &DataDir, saved: Saved) {
    if !data.is_writable() {
        return;
    }
    let data = data.clone();
    // One queued write holds the newest frame.
    let _ = crate::settings_writer::submit(Some("floating-window"), move || {
        let write = || -> std::io::Result<()> {
            let mut file = tempfile::NamedTempFile::new_in(data.root())?;
            file.write_all(&serde_json::to_vec(&saved)?)?;
            file.persist(data.root().join(FILE))?;
            Ok(())
        };
        if let Err(error) = write() {
            eprintln!("Unable to save the floating window frame: {error}");
        }
    });
}

/// Present while the window is open.
struct Open;

impl Global for Open {}

/// Whether a floating terminal is open, for code that would hide the app.
#[cfg(target_os = "macos")]
pub(super) fn is_open(cx: &App) -> bool {
    cx.has_global::<Open>()
}

#[derive(Default)]
pub(super) enum Floating {
    #[default]
    Closed,
    Opening,
    Open {
        pane: EntityId,
        window: AnyWindowHandle,
        _closed: Subscription,
    },
}

impl Workspace {
    /// The pane of the floating terminal, which belongs to no tab.
    pub(super) fn floating_pane(&self) -> Option<EntityId> {
        match self.floating {
            Floating::Open { pane, .. } => Some(pane),
            _ => None,
        }
    }

    /// Open it, bring it forward, or minimize it when it is already in front.
    /// Minimizing keeps the shell running.
    pub(super) fn toggle_floating(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.floating {
            Floating::Opening => {}
            Floating::Open { window, .. } => {
                let handle = *window;
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| {
                        if window.is_window_active() {
                            window.minimize_window();
                        } else {
                            window.activate_window();
                        }
                    });
                });
            }
            Floating::Closed => self.open_floating(window, cx),
        }
    }

    fn open_floating(&mut self, main: &mut Window, cx: &mut Context<Self>) {
        self.floating = Floating::Opening;
        let cwd = self.inherited_cwd(cx);
        let display = main.display(cx).map(|display| display.id());
        let data = self.data_dir.clone();
        let reader = data.clone();
        let saved = cx.background_spawn(async move { load(&reader) });
        cx.spawn(async move |workspace, cx| {
            let saved = saved.await;
            let workspace_in_window = workspace.clone();
            let opening = cx.update(|cx| {
                let workspace = workspace_in_window;
                let (display, bounds) = saved
                    .frame
                    .clone()
                    .and_then(|frame| window_frame::fit_with(frame, minimum_size(), cx))
                    .unwrap_or_else(|| {
                        let bounds = Bounds::centered(display, size(px(720.), px(440.)), cx);
                        (display, bounds)
                    });
                let options = WindowOptions {
                    #[cfg(target_os = "linux")]
                    app_id: Some("dev.rakit.native.dev".into()),
                    #[cfg(target_os = "linux")]
                    icon: image::load_from_memory(include_bytes!("../../assets/app-icon.png"))
                        .ok()
                        .map(|icon| icon.into_rgba8().into()),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(minimum_size()),
                    display_id: display,
                    titlebar: Some(TitlebarOptions {
                        title: Some("RaKit".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(12.5), px(11.))),
                    }),
                    app_owns_titlebar_drag: true,
                    ..Default::default()
                };
                cx.open_window(options, move |window, cx| {
                    let pane = workspace
                        .update(cx, |workspace, cx| {
                            workspace.spawn_floating(cwd, window, cx)
                        })
                        .ok()
                        .flatten();
                    let root = cx.new(|cx| {
                        Terminal::new(workspace.clone(), pane, data, saved.on_top, window, cx)
                    });
                    cx.new(|cx| {
                        Styled::bg(
                            gpui_kit::base::Root::new(root, window, cx),
                            transparent_black(),
                        )
                    })
                })
            });
            let opened = opening.await.ok().map(Into::into);
            let _ = workspace.update(cx, |workspace, cx| workspace.floating_opened(opened, cx));
        })
        .detach();
    }

    /// The shell of the window being opened.
    fn spawn_floating(
        &mut self,
        cwd: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Pane>> {
        let id = self.spawn_pane(cwd, window, cx)?;
        let pane = self.views[&id].pane.clone();
        pane.update(cx, |pane, _| {
            pane.floating = true;
            pane.alone = true;
        });
        self.pending_floating = Some(id);
        Some(pane)
    }

    fn floating_opened(&mut self, window: Option<AnyWindowHandle>, cx: &mut Context<Self>) {
        let pane = self.pending_floating.take();
        let (Some(pane), Some(window)) = (pane, window) else {
            // No shell or no window: nothing is left behind.
            if let Some(pane) = pane {
                self.retire_panes(&[pane], cx);
            }
            if let Some(window) = window {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
            self.floating = Floating::Closed;
            cx.notify();
            return;
        };
        let id = window.window_id();
        let this = cx.entity().downgrade();
        let closed = cx.on_window_closed(move |cx, closed| {
            if closed == id {
                let _ = this.update(cx, |this, cx| this.floating_closed(cx));
            }
        });
        self.floating = Floating::Open {
            pane,
            window,
            _closed: closed,
        };
        cx.set_global(Open);
        cx.notify();
    }

    /// The window is gone, however it closed.
    fn floating_closed(&mut self, cx: &mut Context<Self>) {
        if let Some(pane) = self.floating_pane() {
            self.retire_panes(&[pane], cx);
        }
        self.floating = Floating::Closed;
        if cx.has_global::<Open>() {
            cx.remove_global::<Open>();
        }
        cx.notify();
    }
}

/// The window's view.
pub(super) struct Terminal {
    workspace: WeakEntity<Workspace>,
    pane: Option<Entity<Pane>>,
    on_top: bool,
    /// Asking before a running command is stopped.
    closing: bool,
    /// The window title last given to the desktop.
    title: String,
    data: DataDir,
    /// The screen the window is on, for placing it there again.
    display: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Terminal {
    fn new(
        workspace: WeakEntity<Workspace>,
        pane: Option<Entity<Pane>>,
        data: DataDir,
        on_top: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions = vec![cx.observe_window_bounds(window, |this, window, cx| {
            this.display = window
                .display(cx)
                .and_then(|display| display.uuid().ok())
                .map(|uuid| uuid.to_string());
            this.remember(window);
        })];
        if let Some(pane) = &pane {
            // The title follows the folder.
            subscriptions.push(cx.observe(pane, |_, _, cx| cx.notify()));
            pane.read(cx).composer_focus(cx).focus(window, cx);
        }
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| this.request_close(window, cx))
                .is_err()
        });
        let display = window
            .display(cx)
            .and_then(|display| display.uuid().ok())
            .map(|uuid| uuid.to_string());
        let on_top = on_top && crate::quake::can_stay_on_top(window, cx);
        if on_top {
            crate::quake::stay_on_top(window, true, cx);
        }
        Self {
            workspace,
            pane,
            on_top,
            closing: false,
            title: String::new(),
            data,
            display,
            _subscriptions: subscriptions,
        }
    }

    fn remember(&self, window: &Window) {
        if let WindowBounds::Windowed(bounds) = window.window_bounds() {
            let uuid = self.display.clone();
            let frame = [
                bounds.origin.x.into(),
                bounds.origin.y.into(),
                bounds.size.width.into(),
                bounds.size.height.into(),
            ];
            save(
                &self.data,
                Saved {
                    frame: Some((uuid, frame)),
                    on_top: self.on_top,
                },
            );
        }
    }

    fn toggle_on_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_top = !self.on_top;
        crate::quake::stay_on_top(window, self.on_top, cx);
        self.remember(window);
        cx.notify();
    }

    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let busy = self
            .pane
            .as_ref()
            .is_some_and(|pane| pane.read(cx).session_busy());
        if !busy {
            return window.remove_window();
        }
        self.closing = true;
        let answer = window.prompt(
            PromptLevel::Warning,
            t("Close running terminal session?"),
            Some(t("Stops the running command or SSH connection.")),
            &[t("Cancel"), t("Stop processes and close session")],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let confirmed = answer.await == Ok(1);
            let _ = this.update_in(cx, |this, window, _| {
                this.closing = false;
                if confirmed {
                    window.remove_window();
                }
            });
        })
        .detach();
    }

    /// Carry out something that lives in the main window there.
    fn forward(&self, action: Box<dyn Action>, cx: &mut Context<Self>) {
        let Some(main) = self
            .workspace
            .upgrade()
            .and_then(|workspace| workspace.read(cx).main_window)
        else {
            return;
        };
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| {
                window.activate_window();
                window.dispatch_action(action, cx);
            });
        });
    }

    fn with_pane(&self, cx: &mut Context<Self>, run: impl FnOnce(&mut Pane, &mut Context<Pane>)) {
        if let Some(pane) = &self.pane {
            pane.update(cx, run);
        }
    }

    /// Window edges to drag where the desktop draws none.
    fn edges(&self) -> Vec<Div> {
        [
            (ResizeEdge::Left, 0),
            (ResizeEdge::Right, 1),
            (ResizeEdge::Bottom, 2),
            (ResizeEdge::BottomLeft, 3),
            (ResizeEdge::BottomRight, 4),
        ]
        .map(|(edge, place)| {
            let handle = div()
                .absolute()
                .occlude()
                .on_mouse_down(MouseButton::Left, move |_, window, _| {
                    window.start_window_resize(edge)
                });
            match place {
                0 => handle
                    .left_0()
                    .top(px(HEADER))
                    .bottom(px(EDGE * 2.))
                    .w(px(EDGE))
                    .cursor_ew_resize(),
                1 => handle
                    .right_0()
                    .top(px(HEADER))
                    .bottom(px(EDGE * 2.))
                    .w(px(EDGE))
                    .cursor_ew_resize(),
                2 => handle
                    .bottom_0()
                    .left(px(EDGE * 2.))
                    .right(px(EDGE * 2.))
                    .h(px(EDGE))
                    .cursor_ns_resize(),
                3 => handle
                    .left_0()
                    .bottom_0()
                    .size(px(EDGE * 2.))
                    .cursor_nesw_resize(),
                _ => handle
                    .right_0()
                    .bottom_0()
                    .size(px(EDGE * 2.))
                    .cursor_nwse_resize(),
            }
        })
        .into()
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let folder = self
            .pane
            .as_ref()
            .and_then(|pane| super::tabs::folder_label(pane.read(cx)));
        let title = folder.unwrap_or_else(|| t("Floating Terminal").to_owned());
        if self.title != title {
            window.set_window_title(&title);
            self.title.clone_from(&title);
        }
        let supported = crate::quake::can_stay_on_top(window, cx);
        let pin_hint = t(if !supported {
            "This desktop does not let an application keep its window on top."
        } else if self.on_top {
            "Stop keeping on top"
        } else {
            "Keep on top"
        });
        let header = div()
            .h(px(HEADER))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(ui::GAP))
            .pl(px(
                if cfg!(target_os = "macos") && !window.is_fullscreen() {
                    82.
                } else {
                    12.
                },
            ))
            .pr(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .text_color(rgb(theme.secondary))
                    .text_size(prefs::ui_text(12.))
                    .child(div().truncate().child(title))
                    .on_mouse_down(MouseButton::Left, |event, window, _| {
                        if event.click_count > 1 {
                            window.titlebar_double_click();
                        } else {
                            window.start_window_move();
                        }
                    }),
            )
            .child(
                ui::icon_button("floating-on-top", "pin", pin_hint, theme)
                    .debug_selector(|| "floating-on-top".into())
                    .tab_index(0)
                    .when(self.on_top, |button| button.bg(rgb(theme.accent_soft)))
                    .when(!supported, |button| button.opacity(0.4))
                    .when(supported, |button| {
                        button.on_click(
                            cx.listener(|this, _, window, cx| this.toggle_on_top(window, cx)),
                        )
                    }),
            )
            .child(
                ui::icon_button("floating-close", "x", t("Close"), theme)
                    .debug_selector(|| "floating-close".into())
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, window, cx| this.request_close(window, cx))),
            );
        let edges = matches!(window.window_decorations(), Decorations::Client { .. });
        div()
            .key_context(TERMINAL_CONTEXT)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(Prefs::get(cx).frame_fill(theme.frame))
            // Already in front, so put it away.
            .on_action(|_: &ToggleFloating, window, _| window.minimize_window())
            .on_action(
                cx.listener(|this, _: &ClosePane, window, cx| this.request_close(window, cx)),
            )
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| this.request_close(window, cx)))
            .on_action(cx.listener(|this, _: &ClearTerminal, _, cx| {
                this.with_pane(cx, |pane, cx| pane.clear(cx))
            }))
            .on_action(cx.listener(|this, action: &Blocks, window, cx| {
                this.with_pane(cx, |pane, cx| pane.block_command(action.0, window, cx))
            }))
            .on_action(cx.listener(|this, _: &FindTerminal, window, cx| {
                this.with_pane(cx, |pane, cx| pane.toggle_find(window, cx))
            }))
            .on_action(cx.listener(|this, _: &FocusComposer, window, cx| {
                if let Some(pane) = &this.pane {
                    pane.read(cx).composer_focus(cx).focus(window, cx);
                }
            }))
            .on_action(cx.listener(|_, _: &FontIncrease, _, cx| prefs::step_font_size(1, cx)))
            .on_action(cx.listener(|_, _: &FontDecrease, _, cx| prefs::step_font_size(-1, cx)))
            .on_action(cx.listener(|this, action: &SaveBlockCommand, _, cx| {
                this.forward(Box::new(action.clone()), cx)
            }))
            .on_action(cx.listener(|this, action: &OpenAiSettings, _, cx| {
                this.forward(Box::new(action.clone()), cx)
            }))
            .on_action(cx.listener(|this, action: &SaveRunbook, _, cx| {
                this.forward(Box::new(action.clone()), cx)
            }))
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .px(px(ui::GAP))
                    .pb(px(ui::GAP))
                    .child(match &self.pane {
                        Some(pane) => {
                            ui::card(pane.clone(), Prefs::get(cx).frame_fill(theme.frame))
                                .flex_1()
                                .into_any_element()
                        }
                        None => div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(theme.muted))
                            .child(t("No tab available."))
                            .into_any_element(),
                    }),
            )
            .children(if edges { self.edges() } else { Vec::new() })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CloseTab, ToggleFloating, Workspace, test_support};
    use gpui::{AnyWindowHandle, AppContext as _, Entity, VisualTestContext};

    fn floating(
        view: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Option<(gpui::EntityId, AnyWindowHandle)> {
        view.read_with(cx, |ws, _| match &ws.floating {
            super::Floating::Open { pane, window, .. } => Some((*pane, *window)),
            _ => None,
        })
    }

    #[gpui::test]
    fn one_floating_shell_opens_outside_the_tabs_and_is_cleaned_up_when_closed(
        cx: &mut gpui::TestAppContext,
    ) {
        let (harness, view, cx) = test_support::open(cx);
        test_support::idle(&view, cx);
        let sessions = || harness.sessions.borrow().active.len();
        assert_eq!(sessions(), 1);
        cx.dispatch_action(ToggleFloating);
        test_support::wait(cx, |cx| floating(&view, cx).is_some());
        let (pane, window) = floating(&view, cx).unwrap();
        assert_eq!(sessions(), 2);
        assert_eq!(cx.update(|_, cx| cx.windows().len()), 2);
        view.read_with(cx, |ws, cx| {
            assert_eq!(ws.tabs.len(), 1);
            assert!(!ws.tabs[0].layout.panes().contains(&pane));
            assert!(ws.views[&pane].pane.read(cx).floating);
        });
        // Asking again does not make a second one.
        cx.dispatch_action(ToggleFloating);
        cx.run_until_parked();
        assert_eq!((cx.update(|_, cx| cx.windows().len()), sessions()), (2, 2));

        // Its shell runs commands like any other.
        let target = |cx: &mut VisualTestContext| {
            view.read_with(cx, |ws, cx| {
                ws.views[&pane].pane.read(cx).broadcast_target()
            })
        };
        test_support::wait(cx, |cx| target(cx).is_some());
        let shell = view.read_with(cx, |ws, _| ws.views[&pane].pane.clone());
        let ready = target(cx).unwrap();
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                assert!(shell.broadcast_once("sleep 30", ready, false, window, cx));
            })
        })
        .unwrap();
        test_support::wait(cx, |cx| {
            shell.read_with(cx, |shell, _| shell.session_busy())
        });

        // Closing a busy one asks first.
        cx.update_window(window, |_, window, cx| {
            window.dispatch_action(Box::new(CloseTab), cx)
        })
        .unwrap();
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(floating(&view, cx).is_some());
        cx.update_window(window, |_, window, cx| {
            window.dispatch_action(Box::new(CloseTab), cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.simulate_prompt_answer("Stop processes and close session");
        test_support::wait(cx, |cx| floating(&view, cx).is_none());
        assert_eq!(cx.update(|_, cx| cx.windows().len()), 1);
        assert_eq!(sessions(), 1);
        view.read_with(cx, |ws, _| {
            assert!(!ws.views.contains_key(&pane));
            assert_eq!(ws.tabs.len(), 1);
        });

        // It can be opened again after closing.
        cx.dispatch_action(ToggleFloating);
        test_support::wait(cx, |cx| floating(&view, cx).is_some());
        assert_eq!(sessions(), 2);
        harness.close(cx);
    }
}
