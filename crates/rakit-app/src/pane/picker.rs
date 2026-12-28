//! The folder and branch pickers behind the composer chips.

use super::Pane;
use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::{icons::icon, prefs::Prefs};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Escape, InputEvent, InputState, MoveDown, MoveUp};
use rakit_core::i18n::t;
use rakit_terminal::{completion, git};
use std::{
    path::Path,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

const RESULTS: usize = 80;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Folder,
    Branch,
}

struct Choice {
    glyph: &'static str,
    label: String,
    /// A folder path or a branch name.
    value: String,
}

pub(super) struct Picker {
    kind: Kind,
    cwd: String,
    remote: Option<rakit_terminal::RemoteTarget>,
    position: Point<Pixels>,
    query: Entity<InputState>,
    _query: Subscription,
    choices: Vec<Choice>,
    index: usize,
    loading: bool,
    error: Option<String>,
    scroll: ScrollHandle,
    lookup: Option<(Arc<AtomicBool>, Task<()>)>,
}

impl Drop for Picker {
    fn drop(&mut self) {
        if let Some((stopped, _)) = &self.lookup {
            stopped.store(true, std::sync::atomic::Ordering::Release);
        }
    }
}

impl Pane {
    pub(super) fn open_picker(
        &mut self,
        kind: Kind,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = self.terminal.shell_context();
        let remote = self.remote_tools();
        let Some(cwd) = remote
            .as_ref()
            .map(|target| target.cwd().to_owned())
            .or(shell.cwd)
            .filter(|_| !shell.busy)
        else {
            return;
        };
        let placeholder = match kind {
            Kind::Folder => t("Search directories…"),
            Kind::Branch => t("Search branches…"),
        };
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let events =
            cx.subscribe_in(
                &query,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.load_choices(cx),
                    InputEvent::PressEnter { .. } => {
                        if let Some(index) = this.picker.as_ref().map(|picker| picker.index) {
                            this.pick(index, window, cx);
                        }
                    }
                    _ => {}
                },
            );
        query.focus_handle(cx).focus(window, cx);
        self.picker = Some(Picker {
            kind,
            cwd,
            remote,
            position,
            query,
            _query: events,
            choices: Vec::new(),
            index: 0,
            loading: true,
            error: None,
            scroll: ScrollHandle::new(),
            lookup: None,
        });
        self.load_choices(cx);
    }

    fn load_choices(&mut self, cx: &mut Context<Self>) {
        let shell = self.terminal.shell_context();
        let Some(picker) = &mut self.picker else {
            return;
        };
        let (kind, cwd, remote) = (picker.kind, picker.cwd.clone(), picker.remote.clone());
        let query: String = picker
            .query
            .read(cx)
            .value()
            .chars()
            .filter(|c| !c.is_control() && (kind == Kind::Branch || *c != '/'))
            .take(256)
            .collect();
        if let Some((stopped, _)) = picker.lookup.take() {
            stopped.store(true, std::sync::atomic::Ordering::Release);
        }
        picker.loading = true;
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = stopped.clone();
        let wait = Duration::from_millis(if query.is_empty() { 0 } else { 150 });
        let task = cx.spawn(async move |pane, cx| {
            cx.background_executor().timer(wait).await;
            let found = cx
                .background_spawn(async move {
                    match kind {
                        Kind::Folder => {
                            let catalog = if remote.is_some() {
                                &shell.remote_catalog
                            } else {
                                &shell.catalog
                            };
                            folders(&cwd, &query, catalog, remote.as_ref(), &flag)
                        }
                        Kind::Branch => branches(
                            remote
                                .as_ref()
                                .map_or(git::Repository::Local(&cwd), git::Repository::Remote),
                            &query,
                            &flag,
                        ),
                    }
                })
                .await;
            let _ = pane.update(cx, |pane, cx| {
                let Some(picker) = &mut pane.picker else {
                    return;
                };
                picker.loading = false;
                picker.index = 0;
                picker.scroll.scroll_to_item(0);
                match found {
                    Ok(choices) => (picker.choices, picker.error) = (choices, None),
                    Err(error) => (picker.choices, picker.error) = (Vec::new(), Some(error)),
                }
                cx.notify();
            });
        });
        picker.lookup = Some((stopped, task));
        cx.notify();
    }

    fn step_picker(&mut self, forward: bool, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(picker) = &mut self.picker else {
            return;
        };
        let count = picker.choices.len();
        if count == 0 {
            return;
        }
        picker.index = (picker.index + if forward { 1 } else { count - 1 }) % count;
        picker.scroll.scroll_to_item(picker.index);
        cx.notify();
    }

    fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.take().is_some() {
            self.composer.focus_handle(cx).focus(window, cx);
            cx.notify();
        }
    }

    fn pick(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &self.picker else {
            return;
        };
        if picker.remote.is_some() && picker.remote != self.remote_tools() {
            self.close_picker(window, cx);
            return;
        }
        let Some(choice) = picker.choices.get(index) else {
            return;
        };
        let command = match picker.kind {
            Kind::Folder => Some(format!("builtin cd -- {}", quoted(&choice.value))),
            // The current branch is already checked out.
            Kind::Branch => (choice.glyph != "check").then(|| {
                format!(
                    "git switch --no-guess --no-recurse-submodules --no-overwrite-ignore -- {}",
                    quoted(&choice.value)
                )
            }),
        };
        self.close_picker(window, cx);
        if let Some(command) = command {
            self.run_command(&command, window, cx);
        }
    }

    /// `cd` there, as the folder picker does.
    pub fn change_directory(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer_ready() {
            self.run_command(&format!("builtin cd -- {}", quoted(path)), window, cx);
        } else if self.shell_mode && self.remote_tools().is_some_and(|remote| remote.idle()) {
            self.focus.focus(window, cx);
            self.input(format!("builtin cd -- {}\r", quoted(path)).as_bytes(), cx);
        }
    }

    pub(super) fn render_picker(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let picker = self.picker.as_ref()?;
        let theme = Prefs::get(cx).theme;
        let rows = picker
            .choices
            .iter()
            .enumerate()
            .map(|(index, choice)| {
                let chosen = index == picker.index;
                let parent = choice.glyph == "arrow-up";
                // The current branch keeps its branch icon and is ticked instead.
                let current = choice.glyph == "check";
                let glyph = if current { "git-branch" } else { choice.glyph };
                let row = crate::ui::list_row(("choice", index), chosen, theme)
                    .h(px(crate::ui::CONTROL_HEIGHT))
                    .gap(px(8.))
                    .px(px(8.))
                    .when(parent, |row| row.text_color(rgb(theme.secondary)))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if let Some(picker) = &mut this.picker
                            && picker.index != index
                        {
                            picker.index = index;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.pick(index, window, cx)))
                    .child(icon(
                        glyph,
                        14.,
                        if chosen { theme.accent } else { theme.muted },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(choice.label.clone()),
                    )
                    .children(current.then(|| icon("check", 14., theme.accent)));
                // A rule sets the way up apart from the folders.
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .px(px(4.))
                    .pb(px(1.))
                    .when(parent, |slot| {
                        slot.mb(px(3.))
                            .pb(px(4.))
                            .border_b_1()
                            .border_color(rgb(theme.line))
                    })
                    .child(row)
            })
            .collect::<Vec<_>>();
        let note = |text: String| {
            div()
                .flex_none()
                .mx(px(12.))
                .my(px(8.))
                .text_color(rgb(theme.muted))
                .child(text)
        };
        // The parent row does not count as a match.
        let found = picker.choices.len()
            - usize::from(picker.kind == Kind::Folder).min(picker.choices.len());
        let status = if picker.loading {
            Some(t("Searching…").to_owned())
        } else if let Some(error) = &picker.error {
            Some(error.clone())
        } else if found == 0 {
            Some(match picker.kind {
                Kind::Folder => t("No matching folders").to_owned(),
                Kind::Branch => t("No matching branches").to_owned(),
            })
        } else {
            None
        };
        let popup = div()
            .occlude()
            .flex()
            .flex_col()
            .w(px(300.))
            .max_h(px(320.))
            .overflow_hidden()
            .rounded(px(crate::ui::CARD_RADIUS))
            .border_1()
            .border_color(rgba((theme.heading << 8) | 0x18))
            .bg(rgb(theme.surface))
            .shadow_lg()
            .font_family(".SystemUIFont")
            .text_size(ui_text(12.))
            .line_height(ui_text(17.))
            .text_color(rgb(theme.text))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_picker(window, cx)))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step_picker(false, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step_picker(true, cx)))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.close_picker(window, cx);
            }))
            .child(div().flex_none().p(px(6.)).child(crate::ui::text_field(
                &picker.query,
                match picker.kind {
                    Kind::Folder => t("Search directories…"),
                    Kind::Branch => t("Search branches…"),
                },
                Some("search"),
                Vec::new(),
                window,
                cx,
                theme,
            )))
            .child(
                div()
                    .id("choices")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb(px(3.))
                    .track_scroll(&picker.scroll)
                    .children(rows),
            )
            .children(status.map(note))
            .children((found >= RESULTS).then(|| {
                note(t("80 results; refine your search.").to_owned()).text_size(ui_text(10.))
            }));
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .position(picker.position)
                    .snap_to_window_with_margin(px(4.))
                    .child(popup.menu_in("chip-picker")),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

fn quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// The parent, then what `cd` would complete to.
fn folders(
    cwd: &str,
    query: &str,
    catalog: &completion::ShellCatalog,
    remote: Option<&rakit_terminal::RemoteTarget>,
    stopped: &AtomicBool,
) -> Result<Vec<Choice>, String> {
    let mut choices = Vec::new();
    if let Some(parent) = Path::new(cwd).parent() {
        let name = parent.to_string_lossy().into_owned();
        choices.push(Choice {
            glyph: "arrow-up",
            label: t("Parent folder").into(),
            value: name,
        });
    }
    let draft = format!("cd {}", quoted(query));
    // Inside the quotes, so the word ends where the query does.
    let cursor = if query.is_empty() { 3 } else { draft.len() - 1 };
    let draft = if query.is_empty() {
        "cd ".into()
    } else {
        draft
    };
    let found = match remote {
        Some(remote) => completion::complete_remote_on(&draft, cursor, catalog, remote, stopped),
        None => completion::complete(&draft, cursor, catalog, stopped, &Vec::new),
    }?;
    choices.extend(
        found
            .items
            .into_iter()
            .filter(|item| item.is_dir)
            .take(RESULTS)
            .map(|item| Choice {
                glyph: "folder",
                label: item.value.trim_end_matches('/').to_owned(),
                value: Path::new(cwd)
                    .join(&item.value)
                    .to_string_lossy()
                    .into_owned(),
            }),
    );
    Ok(choices)
}

/// Local branches, the current one ticked.
fn branches(
    repo: git::Repository<'_>,
    query: &str,
    stopped: &AtomicBool,
) -> Result<Vec<Choice>, String> {
    let query = query.to_lowercase();
    Ok(git::branches::list(repo, stopped)?
        .into_iter()
        .filter(|branch| !branch.remote && branch.name.to_lowercase().contains(&query))
        .take(RESULTS)
        .map(|branch| Choice {
            glyph: if branch.current {
                "check"
            } else {
                "git-branch"
            },
            label: branch.name.clone(),
            value: branch.name,
        })
        .collect())
}
