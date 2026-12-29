//! Title bar, tab strip (horizontal or vertical), tab menu, app menu and rename.

use super::{
    CloseTab, OpenDocker, OpenSystemMonitor, Tab, Workspace,
    panes::{DragPane, PaneTarget},
};
use crate::motion::{Motion, timing};
use crate::prefs::ui_text;
use crate::ui;
use crate::{
    icons::{icon, icon_button, short_home, short_path},
    pane::Pane,
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Escape, InputEvent, InputState};
use rakit_core::i18n::t;
use rakit_core::theme::Theme;
use rakit_terminal::AgentStatus;
use std::{rc::Rc, time::Duration};

/// RaKit's accent colors for tabs: name, label, dark and light.
const COLORS: [(&str, &str, u32, u32); 6] = [
    ("blue", "Blue", 0x79a9ff, 0x315caa),
    ("purple", "Purple", 0xbd96ff, 0x7546ac),
    ("pink", "Pink", 0xff8cbd, 0xa83970),
    ("orange", "Orange", 0xffb066, 0x9b4f16),
    ("green", "Green", 0x78d99a, 0x456d30),
    ("teal", "Teal", 0x59d6cb, 0x21736d),
];

pub(super) const TITLE_HEIGHT: f32 = 40.;

#[derive(Clone)]
pub(super) struct DragTab {
    id: u32,
    pinned: bool,
}

/// The label that follows the pointer.
pub(super) struct Ghost(pub SharedString);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        div()
            .px_2()
            .py_1()
            .rounded(px(6.))
            .bg(rgb(theme.raised))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.text))
            .child(self.0.clone())
    }
}

struct TabGhost {
    size: Size<Pixels>,
    glyph: &'static str,
    label: Option<String>,
    monogram: Option<String>,
    color: u32,
}

impl Render for TabGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        div()
            .w(self.size.width)
            .h(self.size.height)
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.accent))
            .bg(Prefs::get(cx).surface_fill(theme.terminal.background))
            .text_color(rgb(self.color))
            .text_size(ui_text(11.))
            .font_weight(FontWeight::BOLD)
            .when(self.label.is_none(), |tab| tab.justify_center())
            .when_some(self.monogram.clone(), |tab, letters| tab.child(letters))
            .when(self.monogram.is_none(), |tab| {
                tab.child(icon(self.glyph, 15., self.color))
            })
            .children(
                self.label
                    .as_ref()
                    .map(|label| div().min_w_0().truncate().child(label.clone())),
            )
    }
}

pub(super) struct Rename {
    tab: u32,
    input: Entity<InputState>,
    _events: Subscription,
}

/// An open popup menu and its keyboard highlight.
pub(super) struct Menu {
    /// The tab the menu is for; the app menu has none.
    tab: Option<(u32, Point<Pixels>)>,
    highlight: usize,
    focus: FocusHandle,
}

type Run = Rc<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

struct Entry {
    label: SharedString,
    shortcut: SharedString,
    icon: Option<&'static str>,
    enabled: bool,
    separated: bool,
    /// A color swatch: its shade and whether it is the tab's color.
    swatch: Option<(u32, bool)>,
    run: Run,
}

fn entry(
    label: impl Into<SharedString>,
    run: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) -> Entry {
    Entry {
        label: label.into(),
        shortcut: "".into(),
        icon: None,
        enabled: true,
        separated: false,
        swatch: None,
        run: Rc::new(run),
    }
}

/// Default width of the expanded vertical tab rail.
pub(super) const RAIL_WIDTH: f32 = 200.;
const RAIL_RANGE: (f32, f32) = (150., 360.);
const RAIL_COLLAPSED: f32 = 44.;
/// A vertical tab has room for a name and where it is.
const RAIL_ROW_HEIGHT: f32 = 40.;

pub(super) fn rail_width(width: f32) -> f32 {
    width.clamp(RAIL_RANGE.0, RAIL_RANGE.1)
}

/// Dragged from the right edge of the tab rail.
struct RailResize;

impl Render for RailResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The folder's name and the path that leads to it.
fn split_path(path: &str) -> (&str, Option<&str>) {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some((parent, name)) => (name, Some(if parent.is_empty() { "/" } else { parent })),
        None => (path, None),
    }
}

fn tint(tab: &Tab, theme: Theme) -> Option<u32> {
    let name = tab.color.as_deref()?;
    COLORS
        .iter()
        .find(|(color, ..)| *color == name)
        .map(|&(_, _, dark, light)| if theme.dark { dark } else { light })
}

fn tooltip(text: SharedString) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| crate::ui::tooltip(text.clone()).build(window, cx)
}

/// Pinned tabs always lead; the sort keeps the order within each group.
fn lead_with_pinned<T>(tabs: &mut [T], pinned: impl Fn(&T) -> bool) {
    tabs.sort_by_key(|tab| !pinned(tab));
}

fn move_item<T>(items: &mut Vec<T>, from: usize, to: usize) {
    let item = items.remove(from);
    items.insert(to.min(items.len()), item);
}

/// The pane's folder as shown in titles; the server's one over SSH.
pub(super) fn folder_label(pane: &Pane) -> Option<String> {
    let shell = pane.shell_context();
    if pane.in_ssh() {
        shell
            .remote_cwd
            .map(|cwd| short_home(&cwd, &shell.remote_catalog.home))
    } else {
        shell.cwd.map(|cwd| short_path(&cwd))
    }
}

impl Workspace {
    fn cwd_label(&self, tab: &Tab, cx: &App) -> Option<String> {
        folder_label(self.views[&tab.active].pane.read(cx))
    }

    /// The logo of the agent in this tab, the active pane first, and the most urgent status.
    fn tab_agent(&self, tab: &Tab, cx: &App) -> (Option<&'static str>, Option<AgentStatus>) {
        let mut panes = tab.layout.panes();
        panes.sort_by_key(|pane| *pane != tab.active);
        let agents: Vec<_> = panes
            .iter()
            .filter_map(|pane| self.views[pane].pane.read(cx).tab_agent())
            .collect();
        let urgency = |status: &AgentStatus| match status {
            AgentStatus::Blocked => 0,
            AgentStatus::Working => 1,
            AgentStatus::Failed => 2,
            AgentStatus::Done => 3,
            AgentStatus::Cancelled => 4,
        };
        (
            // Agents without a logo keep the usual icon.
            agents
                .iter()
                .map(|(logo, _)| *logo)
                .find(|logo| *logo != "terminal"),
            agents
                .iter()
                .filter_map(|(_, status)| *status)
                .min_by_key(urgency),
        )
    }

    pub(super) fn title(&self, tab: &Tab, cx: &App) -> String {
        tab.name
            .clone()
            .or_else(|| self.cwd_label(tab, cx))
            .or_else(|| {
                self.views[&tab.active]
                    .ssh
                    .as_ref()
                    .filter(|host| !host.label.is_empty())
                    .map(|host| host.label.clone())
            })
            .unwrap_or_else(|| "~".into())
    }

    pub(super) fn index_of(&self, tab: u32) -> Option<usize> {
        self.tabs.iter().position(|item| item.id == tab)
    }

    /// Keep the active tab selected while `change` reorders the list.
    fn reorder(&mut self, change: impl FnOnce(&mut Vec<Tab>)) {
        let active = self.tabs.get(self.active_tab).map(|tab| tab.id);
        change(&mut self.tabs);
        lead_with_pinned(&mut self.tabs, |tab| tab.pinned);
        if let Some(index) = active.and_then(|id| self.index_of(id)) {
            self.active_tab = index;
        }
    }

    fn move_tab(&mut self, from: u32, to: u32, cx: &mut Context<Self>) {
        let (Some(from), Some(to)) = (self.index_of(from), self.index_of(to)) else {
            return;
        };
        if self.tabs[from].pinned != self.tabs[to].pinned {
            return;
        }
        self.reorder(|tabs| move_item(tabs, from, to));
        cx.notify();
    }

    fn start_rename(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        let name = self.tabs[index].name.clone().unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("Use automatic title"))
                .default_value(name)
        });
        let events = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.finish_rename(true, window, cx);
            }
        });
        input.focus_handle(cx).focus(window, cx);
        input.update(cx, |input, cx| input.select_all(window, cx));
        self.menu = None;
        self.rename = Some(Rename {
            tab: id,
            input,
            _events: events,
        });
        cx.notify();
    }

    fn finish_rename(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        if save && let Some(index) = self.index_of(rename.tab) {
            let name: String = rename
                .input
                .read(cx)
                .value()
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim()
                .chars()
                .take(80)
                .collect();
            // An empty name goes back to following the folder.
            self.tabs[index].name = (!name.is_empty()).then_some(name);
        }
        self.focus_active(window, cx);
    }

    pub(super) fn rename_dialog(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rename = self.rename.as_ref()?;
        let theme = Prefs::get(cx).theme;
        let dialog = crate::ui::dialog(theme)
            .w(px(400.))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.finish_rename(false, window, cx);
            }))
            // Workspace shortcuts wait until the dialog is gone.
            .capture_action(|_: &CloseTab, _, cx| cx.stop_propagation())
            .capture_action(|_: &super::ClosePane, _, cx| cx.stop_propagation())
            .on_mouse_down_out(
                cx.listener(|this, _, window, cx| this.finish_rename(false, window, cx)),
            )
            .child(
                crate::ui::dialog_header("pencil", t("Rename tab"), theme).child(
                    crate::ui::dialog_close("rename-dismiss", theme).on_click(
                        cx.listener(|this, _, window, cx| this.finish_rename(false, window, cx)),
                    ),
                ),
            )
            .child(crate::ui::dialog_field(
                t("Tab name"),
                crate::ui::text_field(
                    &rename.input,
                    t("Tab name"),
                    None,
                    Vec::new(),
                    window,
                    cx,
                    theme,
                )
                .h(px(32.)),
                theme,
            ))
            .child(
                crate::ui::dialog_footer(theme)
                    .child(
                        crate::ui::dialog_button(
                            "rename-cancel",
                            t("Cancel"),
                            crate::ui::Kind::Plain,
                            true,
                            theme,
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| {
                                this.finish_rename(false, window, cx)
                            }),
                        ),
                    )
                    .child(
                        crate::ui::dialog_button(
                            "rename-save",
                            t("Save"),
                            crate::ui::Kind::Primary,
                            true,
                            theme,
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.finish_rename(true, window, cx)),
                        ),
                    ),
            );
        Some(
            crate::ui::scrim()
                .child(dialog.dialog_in("rename-dialog"))
                .into_any_element(),
        )
    }

    fn close_button(&self, id: u32, group: SharedString, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Prefs::get(cx).theme;
        icon_button(
            ("tab-close", id as usize),
            "x",
            t("Close tab and stop its sessions"),
            theme,
        )
        .w(px(22.))
        .h(px(22.))
        .rounded(px(5.))
        .invisible()
        .group_hover(group, |close| close.visible())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.request_close_in(id, None, window, cx);
        }))
    }

    fn tab_item(
        &self,
        index: usize,
        vertical: bool,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Prefs::get(cx).theme;
        let tab = &self.tabs[index];
        let id = tab.id;
        let pinned = tab.pinned;
        let color = tint(tab, theme);
        let full = self.title(tab, cx);
        let folder = tab.name.is_none() && self.cwd_label(tab, cx).is_some() && full != "~";
        let active = &self.views[&tab.active];
        let glyph = if active.ssh.is_some() || active.pane.read(cx).in_ssh() {
            "server"
        } else if folder {
            "folder"
        } else {
            "terminal"
        };
        // Horizontal tabs show the folder and its parent; that tells projects apart.
        let title = if folder && !vertical {
            let inside = full.strip_prefix("~/").unwrap_or(&full);
            let mut parts: Vec<_> = inside.rsplit('/').filter(|p| !p.is_empty()).collect();
            parts.truncate(2);
            parts.reverse();
            parts.join("/")
        } else if folder && vertical {
            split_path(&full).0.to_owned()
        } else {
            full.clone()
        };
        // Under a vertical tab: the path to the folder, or the folder of a renamed tab.
        let detail = if !vertical || collapsed {
            None
        } else if folder {
            split_path(&full).1.map(str::to_owned)
        } else {
            self.cwd_label(tab, cx).filter(|cwd| *cwd != title)
        };
        // The agent's logo and state replace the folder icon and the busy dot.
        let (logo, status) = self.tab_agent(tab, cx);
        let glyph = logo.unwrap_or(glyph);
        let mark = status.map(|status| match status {
            AgentStatus::Working => theme.accent,
            AgentStatus::Blocked => theme.warning,
            AgentStatus::Done => theme.success,
            AgentStatus::Failed => theme.error,
            AgentStatus::Cancelled => theme.muted,
        });
        let busy = tab
            .layout
            .panes()
            .iter()
            .any(|pane| self.views[pane].pane.read(cx).shell_context().busy);
        let drag = self.pane_drag.as_ref();
        let preview = drag.and_then(|drag| drag.preview);
        let shown = preview.map_or(index == self.active_tab, |shown| shown == id);
        let merge = drag.is_some_and(|drag| drag.target == PaneTarget::Tab(id));
        let insert = drag.is_some_and(|drag| drag.target == PaneTarget::Insert(index));
        let group = SharedString::from(format!("tab-{id}"));
        let text = if shown {
            theme.heading
        } else {
            theme.secondary
        };
        // A pinned horizontal tab has room for two letters only.
        let monogram = (pinned && !vertical).then(|| {
            let last = tab.name.as_deref().unwrap_or_else(|| {
                full.rsplit('/')
                    .find(|part| !part.is_empty())
                    .unwrap_or(&full)
            });
            if last == "~" {
                (index + 1).to_string()
            } else {
                last.chars().take(2).collect::<String>().to_uppercase()
            }
        });
        let ghost_label = (!collapsed && monogram.is_none()).then(|| title.clone());
        let ghost_monogram = monogram.clone();
        let scroll = self.tab_scroll.clone();
        let workspace = cx.entity().downgrade();
        let dot = |size: f32, color: u32| {
            div()
                .flex_none()
                .size(px(size))
                .rounded_full()
                .bg(rgb(color))
        };
        let label = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .map(|label| {
                if folder {
                    label.text_ellipsis_start()
                } else {
                    label.text_ellipsis()
                }
            })
            .child(title.clone());
        let mut item = div()
            .id(("tab", id as usize))
            .group(group.clone())
            .relative()
            .when(self.tab_drag == Some(id), |item| item.opacity(0.))
            .flex()
            .items_center()
            .cursor_pointer()
            .text_size(ui_text(11.))
            .font_weight(if shown {
                FontWeight::BOLD
            } else {
                FontWeight(550.)
            })
            .text_color(rgb(text));
        // The card shows at once; the pointer is already asking.
        let card = cx.entity().downgrade();
        item = item
            .tooltip_show_delay(Duration::ZERO)
            .tooltip(move |_, cx| {
                let data = card
                    .upgrade()
                    .and_then(|workspace| workspace.read(cx).tab_card(id, cx));
                match data {
                    Some(data) => cx.new(|_| data).into(),
                    None => cx.new(|_| Empty).into(),
                }
            });
        let item = item
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() > 1 {
                    this.start_rename(id, window, cx);
                } else if let Some(index) = this.index_of(id) {
                    this.select_tab(index, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(Some((id, event.position)), window, cx);
                    // The tab strip is focusable and would take the keyboard from the menu.
                    window.prevent_default();
                }),
            )
            // Pressing a tab must not start a window drag from the title bar.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_drag(DragTab { id, pinned }, move |_, _, _, cx| {
                let size = scroll
                    .bounds_for_item(index)
                    .map_or_else(|| gpui::size(px(160.), px(35.)), |bounds| bounds.size);
                let _ = workspace.update(cx, |this, cx| {
                    this.tab_drag = Some(id);
                    cx.notify();
                });
                cx.new(|_| TabGhost {
                    size,
                    glyph,
                    label: ghost_label.clone(),
                    monogram: ghost_monogram.clone(),
                    color: color.unwrap_or(text),
                })
            })
            .drag_over::<DragTab>(move |item, drag, _, _| {
                if drag.pinned == pinned && drag.id != id {
                    item.border_1().border_color(rgb(theme.accent))
                } else {
                    item
                }
            })
            .on_drop(
                cx.listener(move |this, drag: &DragTab, _, cx| this.move_tab(drag.id, id, cx)),
            );
        // Where a dragged pane would open, or the tab it would join.
        let marks = [
            insert.then(|| {
                let bar = div().absolute().bg(rgb(theme.accent));
                if vertical {
                    bar.top(px(-2.)).left_0().right_0().h(px(2.))
                } else {
                    bar.left(px(-3.)).top_0().bottom_0().w(px(2.))
                }
            }),
            merge.then(|| {
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(ui::CONTROL_RADIUS))
                    .border_1()
                    .border_color(rgb(theme.accent))
            }),
        ];
        let born = !pinned
            && self
                .born_tab
                .is_some_and(|(tab, at)| tab == id && at.elapsed().as_millis() < 220);
        if vertical {
            let name = (!collapsed).then(|| {
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .min_w_0()
                    .child(label.flex_none())
                    .children(detail.map(|detail| {
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .text_size(ui_text(10.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(theme.muted))
                            .child(detail)
                    }))
            });
            // Only a running command or an agent earns a dot.
            let state = mark.or(busy.then_some(theme.success));
            return item
                .w_full()
                .h(px(RAIL_ROW_HEIGHT))
                .flex_none()
                .rounded(px(ui::CONTROL_RADIUS))
                .when(shown, |item| item.bg(rgb(theme.raised)))
                .when(!shown, |item| {
                    item.hover(move |item| item.bg(rgba((theme.heading << 8) | 0x0c)))
                })
                .gap(px(8.))
                .map(|item| {
                    if collapsed {
                        item.justify_center()
                    } else {
                        item.pl(px(8.)).pr(px(4.))
                    }
                })
                .children(color.map(|color| {
                    div()
                        .absolute()
                        .left_0()
                        .top(px(8.))
                        .bottom(px(8.))
                        .w(px(2.))
                        .rounded_full()
                        .bg(rgb(color))
                }))
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .child(icon(glyph, 16., color.unwrap_or(text)))
                        .children(
                            state
                                .map(|color| dot(6., color).absolute().top(px(-3.)).right(px(-3.))),
                        ),
                )
                .children(name)
                .children((!collapsed).then(|| self.close_button(id, group, cx)))
                .children(marks.into_iter().flatten())
                .map(|item| {
                    if !born {
                        return item.into_any_element();
                    }
                    // A new tab grows into its place.
                    item.overflow_hidden()
                        .with_animation(("tab-in", id as usize), timing(180), |item, delta| {
                            item.h(px(RAIL_ROW_HEIGHT * delta))
                        })
                        .into_any_element()
                });
        }
        let width = if folder { 176. } else { 160. };
        let item = item
            .h(px(ui::COMPACT_HEIGHT))
            .rounded(px(ui::CONTROL_RADIUS))
            .map(|item| {
                if pinned {
                    item.w(px(32.)).flex_none().justify_center()
                } else {
                    item.w(px(width)).min_w(px(96.)).flex_shrink(1.)
                }
            })
            .map(|item| {
                if shown {
                    item.bg(rgb(theme.surface))
                } else {
                    // A faint fill shows where each idle tab begins and ends.
                    item.bg(rgba((theme.heading << 8) | 0x0c))
                        .hover(move |item| item.bg(rgba((theme.heading << 8) | 0x18)))
                }
            });
        let line = color.map(|color| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(2.))
                .bg(rgb(color))
        });
        let item = item.children(line);
        match monogram {
            Some(letters) => item
                .child(
                    div()
                        .relative()
                        .text_size(ui_text(10.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(color.unwrap_or(text)))
                        .child(letters),
                )
                .children(
                    mark.or(busy.then_some(theme.success))
                        .map(|color| dot(5., color).absolute().top(px(3.)).right(px(4.))),
                ),
            None => item.child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(10.))
                    .child(
                        div()
                            .size(px(17.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .bg(if shown && folder {
                                rgb(theme.accent_soft)
                            } else {
                                rgb(theme.control)
                            })
                            .child(icon(
                                glyph,
                                14.,
                                if shown && folder { theme.accent } else { text },
                            )),
                    )
                    .children(
                        mark.or(busy.then_some(theme.success))
                            .map(|color| dot(5., color)),
                    )
                    .child(label)
                    .child(self.close_button(id, group, cx).mr(px(6.))),
            ),
        }
        .children(marks.into_iter().flatten())
        .map(|item| {
            if !born {
                return item.into_any_element();
            }
            // A new tab widens into its place.
            item.overflow_hidden()
                .with_animation(("tab-in", id as usize), timing(180), move |item, delta| {
                    item.w(px(width * delta)).min_w(px(0.))
                })
                .into_any_element()
        })
    }

    fn new_tab_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Prefs::get(cx).theme;
        let end = self.tabs.len();
        let target = self
            .pane_drag
            .as_ref()
            .is_some_and(|drag| drag.target == PaneTarget::Insert(end));
        let full = self.sessions.borrow().active.len() >= super::MAX_PANES;
        icon_button(
            "new-terminal",
            "plus",
            t(if cfg!(target_os = "linux") {
                "New terminal tab (Super+T)"
            } else {
                "New terminal tab (⌘T)"
            }),
            theme,
        )
        .border_1()
        .border_color(if target {
            rgb(theme.accent).into()
        } else {
            transparent_black()
        })
        .when(full, |plus| plus.opacity(0.35))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_drag_move(cx.listener(|this, event: &DragMoveEvent<DragPane>, _, cx| {
            if event.bounds.contains(&event.event.position) {
                this.pane_over_end();
                cx.notify();
            }
        }))
        .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx)))
    }

    fn tab_key(
        &mut self,
        event: &KeyDownEvent,
        vertical: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let modifiers = key.modifiers;
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        if modifiers.platform || modifiers.control {
            return;
        }
        let id = tab.id;
        let previous = if vertical { t("up") } else { "left" };
        let next = if vertical { t("down") } else { "right" };
        match key.key.as_str() {
            "f2" if !modifiers.alt => self.start_rename(id, window, cx),
            "menu" | "f10" if key.key == "menu" || modifiers.shift => {
                if let Some(bounds) = self.tab_scroll.bounds_for_item(self.active_tab) {
                    self.open_menu(
                        Some((
                            id,
                            point(bounds.left(), bounds.bottom()) + self.tab_scroll.offset(),
                        )),
                        window,
                        cx,
                    );
                }
            }
            "enter" | "space" if !modifiers.alt => self.focus_active(window, cx),
            arrow if arrow == previous || arrow == next => {
                let delta = if arrow == previous { -1 } else { 1 };
                if modifiers.alt {
                    if let Some(other) = self
                        .active_tab
                        .checked_add_signed(delta)
                        .and_then(|index| self.tabs.get(index))
                    {
                        self.move_tab(id, other.id, cx);
                    }
                } else {
                    self.cycle_tab(delta, window, cx);
                    self.tab_focus.focus(window, cx);
                }
            }
            "home" | "end" if !modifiers.alt => {
                let index = if key.key == "home" {
                    0
                } else {
                    self.tabs.len() - 1
                };
                self.select_tab(index, window, cx);
                self.tab_focus.focus(window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(super) fn pane_over_tab_strip(&mut self, mouse: Point<Pixels>, vertical: bool) {
        if self.zen.is_some() || !self.tab_scroll.bounds().contains(&mouse) {
            return;
        }
        let point = mouse - self.tab_scroll.offset();
        for (index, tab) in self.tabs.iter().enumerate() {
            if let Some(bounds) = self.tab_scroll.bounds_for_item(index)
                && bounds.contains(&point)
            {
                let offset = point - bounds.origin;
                let fraction = if vertical {
                    offset.y / bounds.size.height
                } else {
                    offset.x / bounds.size.width
                };
                self.pane_over_tab(tab.id, fraction);
                return;
            }
        }
        self.pane_over_end();
    }

    fn scroll_drag_tabs(&mut self, vertical: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_autoscroll.is_some() {
            return;
        }
        self.tab_autoscroll = Some(cx.spawn_in(window, async move |workspace, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let tick = workspace.update_in(cx, |this, window, cx| {
                    let bounds = this.tab_scroll.bounds();
                    let mouse = window.mouse_position();
                    if cx.has_active_drag() && bounds.contains(&mouse) {
                        let offset = this.tab_scroll.offset();
                        let max = this.tab_scroll.max_offset();
                        let (near, far, current, max) = if vertical {
                            (
                                mouse.y - bounds.top(),
                                bounds.bottom() - mouse.y,
                                offset.y,
                                max.y,
                            )
                        } else {
                            (
                                mouse.x - bounds.left(),
                                bounds.right() - mouse.x,
                                offset.x,
                                max.x,
                            )
                        };
                        let edge = px(24.);
                        let delta = ((edge - near).max(px(0.)) - (edge - far).max(px(0.))) * 0.45;
                        let next = (current + delta).clamp(-max, px(0.));
                        if next != current {
                            let offset = if vertical {
                                point(offset.x, next)
                            } else {
                                point(next, offset.y)
                            };
                            this.tab_scroll.set_offset(offset);
                            if this.pane_drag.is_some() {
                                this.pane_over_tab_strip(mouse, vertical);
                            }
                            cx.notify();
                            return true;
                        }
                    }
                    this.tab_autoscroll = None;
                    false
                });
                if !matches!(tick, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// The scrolling list of tabs.
    fn tab_list(&self, vertical: bool, collapsed: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let accent = Prefs::get(cx).theme.accent;
        let mut tabs: Vec<_> = (0..self.tabs.len())
            .map(|index| self.tab_item(index, vertical, collapsed, cx))
            .collect();
        // An empty pill narrows where a tab was, so its neighbours close in.
        if let Some((at, turn, since)) = self.closed_tab
            && since.elapsed().as_millis() < 200
        {
            let theme = Prefs::get(cx).theme;
            let ghost = div()
                .flex_none()
                .rounded(px(ui::CONTROL_RADIUS))
                .bg(rgba((theme.heading << 8) | 0x0c))
                .with_animation(("tab-out", turn), timing(160), move |ghost, delta| {
                    let left = 1. - delta;
                    if vertical {
                        ghost.h(px(RAIL_ROW_HEIGHT * left)).mb(px(-2. * delta))
                    } else {
                        ghost
                            .h(px(ui::COMPACT_HEIGHT))
                            .w(px(160. * left))
                            .mr(px(-4. * delta))
                    }
                })
                .into_any_element();
            tabs.insert(at.min(tabs.len()), ghost);
        }
        div()
            .id("terminal-tabs")
            .track_scroll(&self.tab_scroll)
            .track_focus(&self.tab_focus)
            .tab_stop(true)
            .focus_visible(move |list| list.border_1().border_color(rgb(accent)))
            .on_key_down(cx.listener(move |this, event, window, cx| {
                this.tab_key(event, vertical, window, cx);
            }))
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DragTab>, window, cx| {
                    if event.bounds.contains(&event.event.position) {
                        this.scroll_drag_tabs(vertical, window, cx);
                    }
                }),
            )
            .flex()
            .min_w_0()
            .min_h_0()
            .map(|list| {
                if vertical {
                    list.flex_col()
                        .flex_1()
                        .gap(px(2.))
                        .px(px(5.))
                        .py(px(3.))
                        .overflow_y_scroll()
                } else {
                    list.items_center()
                        .gap(px(4.))
                        .h_full()
                        .px(px(5.))
                        .overflow_x_scroll()
                }
            })
            // Past the last tab, a dragged pane opens a tab at the end.
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DragPane>, window, cx| {
                    if event.bounds.contains(&event.event.position) {
                        this.pane_over_tab_strip(event.event.position, vertical);
                        this.scroll_drag_tabs(vertical, window, cx);
                        cx.notify();
                    }
                }),
            )
            .children(tabs)
    }

    /// Vertical tabs: a rail left of the Explorer.
    pub(super) fn tab_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let prefs = Prefs::get(cx);
        let theme = prefs.theme;
        let collapsed = prefs.settings.vertical_tabs_collapsed;
        let toggle = icon_button(
            "toggle-tab-rail",
            if collapsed {
                "panel-left"
            } else {
                "panel-left-open"
            },
            if collapsed {
                t("Expand terminal tabs")
            } else {
                t("Collapse terminal tabs")
            },
            theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_rail(cx)));
        let rail = div()
            .flex_none()
            .flex()
            .flex_col()
            .min_h_0()
            .w(px(if collapsed {
                RAIL_COLLAPSED
            } else {
                self.rail_width
            }))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<RailResize>, _, cx| {
                    let width = f32::from(event.event.position.x - event.bounds.left());
                    this.rail_width = rail_width(width);
                    this.persist_ui(cx);
                    cx.notify();
                }),
            )
            .bg(Prefs::get(cx).surface_fill(theme.terminal.background))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(5.))
                    .py(px(4.))
                    .when(collapsed, |actions| actions.flex_col().gap(px(3.)))
                    .child(toggle)
                    .child(self.new_tab_button(cx)),
            )
            .child(self.tab_list(true, collapsed, cx));
        let Some((turn, _)) = self
            .rail_turn
            .filter(|(_, since)| since.elapsed().as_millis() < 180)
        else {
            return rail.into_any_element();
        };
        let (from, to) = if collapsed {
            (self.rail_width, RAIL_COLLAPSED)
        } else {
            (RAIL_COLLAPSED, self.rail_width)
        };
        rail.overflow_hidden()
            .with_animation(("tab-rail", turn), timing(180), move |rail, delta| {
                rail.w(px(from + (to - from) * delta))
            })
            .into_any_element()
    }

    /// The handle in the gap after the rail card.
    pub(super) fn rail_handle(&self, theme: Theme) -> Stateful<Div> {
        ui::between_cards(ui::resize_handle(
            "tab-rail-resize",
            Axis::Horizontal,
            ui::HandleLine::Gap,
            false,
            theme,
        ))
        .on_drag(RailResize, |_, _, _, cx| cx.new(|_| RailResize))
    }

    fn toggle_rail(&mut self, cx: &mut Context<Self>) {
        let settings = &mut cx.global_mut::<Prefs>().settings;
        settings.vertical_tabs_collapsed = !settings.vertical_tabs_collapsed;
        let collapsed = settings.vertical_tabs_collapsed;
        crate::prefs::remember("/terminal/verticalTabsCollapsed", collapsed.into(), cx);
        let turn = self.rail_turn.map_or(0, |(turn, _)| turn + 1);
        self.rail_turn = Some((turn, std::time::Instant::now()));
        cx.notify();
        cx.refresh_windows();
    }

    /// The window's title bar: Explorer toggle, tabs, "+" and the app menu.
    pub(super) fn title_bar(&self, vertical: bool, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = Prefs::get(cx).theme;
        let explorer = self.explorer_visible;
        let menu_open = self.menu.as_ref().is_some_and(|menu| menu.tab.is_none());
        // Network Tools and the SSH page replace the terminals, so their tabs leave
        // the title bar and the menu button leads back.
        let secondary = self.dashboard.is_some()
            || self.network_visible
            || self.notes_visible
            || self.database_visible
            || self.monitor_visible
            || self.docker_visible
            || self.ssh_page.is_some();
        let terminal = !secondary;
        let tabs = (terminal && !vertical).then(|| self.tab_list(false, false, cx));
        let plus = (terminal && !vertical).then(|| self.new_tab_button(cx).ml(px(2.)));
        div()
            .relative()
            .h(px(TITLE_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            // Full screen and Quake have no traffic lights to clear.
            .pl(px(
                if cfg!(target_os = "linux")
                    || window.is_fullscreen()
                    || crate::quake::is_presented(window)
                {
                    0.
                } else {
                    82.
                },
            ))
            .pr(px(8.))
            .children(terminal.then(|| {
                div()
                    .id("toggle-explorer")
                    .size(px(ui::CONTROL_HEIGHT))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .ml(px(ui::GAP))
                    .mr(px(8.))
                    .rounded(px(ui::CONTROL_RADIUS))
                    .cursor_pointer()
                    .when(explorer, |toggle| toggle.bg(rgb(theme.raised)))
                    .hover(move |toggle| toggle.bg(rgb(theme.raised)))
                    .child(icon(
                        if explorer {
                            "panel-left-open"
                        } else {
                            "panel-left"
                        },
                        16.,
                        theme.secondary,
                    ))
                    .tooltip(tooltip(
                        if cfg!(target_os = "linux") {
                            "Toggle Explorer (Super+B)"
                        } else {
                            "Toggle Explorer (⌘B)"
                        }
                        .into(),
                    ))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_explorer(window, cx)))
            }))
            .children(tabs)
            .children(plus)
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, |event, window, _| {
                        if event.click_count > 1 {
                            window.titlebar_double_click();
                        } else {
                            window.start_window_move();
                        }
                    }),
            )
            .children(secondary.then(|| {
                icon_button("back-to-terminal", "x", "Back to Terminal", theme)
                    .when_some(
                        self.monitor.as_ref().filter(|_| self.monitor_visible),
                        |button, (monitor, _)| button.track_focus(&monitor.read(cx).return_focus),
                    )
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.dashboard.is_some() {
                            this.close_dashboard(window, cx)
                        } else if this.docker_visible {
                            this.close_docker(window, cx)
                        } else if this.monitor_visible {
                            this.close_monitor(window, cx)
                        } else if this.database_visible {
                            this.close_database(window, cx)
                        } else if this.notes_visible {
                            this.close_notes(window, cx)
                        } else if this.network_visible {
                            this.close_network(window, cx)
                        } else {
                            this.close_ssh(window, cx)
                        }
                    }))
            }))
            .children(terminal.then(|| {
                icon_button(
                    "app-menu",
                    "apps",
                    if cfg!(target_os = "linux") {
                        "Workspace menu (Alt+`)"
                    } else {
                        "Workspace menu (⌥`)"
                    },
                    theme,
                )
                .when(menu_open, |trigger| trigger.bg(rgb(theme.accent_soft)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, window, cx| this.toggle_app_menu(window, cx)))
            }))
    }

    pub(super) fn toggle_app_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.as_ref().is_some_and(|menu| menu.tab.is_none()) {
            self.close_menu(window, cx);
        } else {
            self.open_menu(None, window, cx);
        }
    }

    fn open_menu(
        &mut self,
        tab: Option<(u32, Point<Pixels>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.menu = Some(Menu {
            tab,
            highlight: 0,
            focus,
        });
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            // Give the keyboard back, unless it has already moved elsewhere.
            if menu.focus.is_focused(window) {
                self.focus_active(window, cx);
            }
            cx.notify();
        }
    }

    fn entries(&self, window: &Window, cx: &App) -> Vec<Entry> {
        let Some(menu) = &self.menu else {
            return Vec::new();
        };
        let Some((id, _)) = menu.tab else {
            return vec![
                Entry {
                    shortcut: if cfg!(target_os = "linux") {
                        "Alt+1"
                    } else {
                        "⌥1"
                    }
                    .into(),
                    icon: Some("menu-network"),
                    ..entry(t("Network Tools"), |this, window, cx| {
                        this.open_network(window, cx)
                    })
                },
                Entry {
                    shortcut: if cfg!(target_os = "linux") {
                        "Alt+2"
                    } else {
                        "⌥2"
                    }
                    .into(),
                    icon: Some("file-text"),
                    ..entry(t("Notes"), |this, window, cx| this.open_notes(window, cx))
                },
                Entry {
                    shortcut: if cfg!(target_os = "linux") {
                        "Alt+3"
                    } else {
                        "⌥3"
                    }
                    .into(),
                    icon: Some("menu-ssh"),
                    ..entry(t("SSH workspace"), |this, window, cx| {
                        this.open_ssh(window, cx)
                    })
                },
                Entry {
                    shortcut: if cfg!(target_os = "linux") {
                        "Alt+4"
                    } else {
                        "⌥4"
                    }
                    .into(),
                    icon: Some("database"),
                    ..entry(t("Database workspace"), |this, window, cx| {
                        this.open_database(window, cx)
                    })
                },
                Entry {
                    shortcut: window
                        .highest_precedence_binding_for_action(&OpenSystemMonitor)
                        .map(crate::ui::shortcut)
                        .unwrap_or_default()
                        .into(),
                    icon: Some("pulse"),
                    ..entry(t("System Monitor"), |this, window, cx| {
                        this.open_monitor(window, cx)
                    })
                },
                Entry {
                    shortcut: window
                        .highest_precedence_binding_for_action(&OpenDocker)
                        .map(crate::ui::shortcut)
                        .unwrap_or_default()
                        .into(),
                    icon: Some("docker-container"),
                    separated: true,
                    ..entry(t("Docker"), |this, window, cx| this.open_docker(window, cx))
                },
                Entry {
                    icon: Some("terminal"),
                    ..entry(t("Agent Dashboard"), |this, window, cx| {
                        this.open_dashboard(window, cx)
                    })
                },
                Entry {
                    shortcut: if cfg!(target_os = "linux") {
                        "Super+P"
                    } else {
                        "⌘P"
                    }
                    .into(),
                    icon: Some("list-selection"),
                    separated: true,
                    ..entry(t("Command Palette"), |this, window, cx| {
                        this.open_palette("", window, cx)
                    })
                },
                Entry {
                    shortcut: if cfg!(target_os = "linux") {
                        "Super+,"
                    } else {
                        "⌘,"
                    }
                    .into(),
                    icon: Some("menu-settings"),
                    ..entry(t("Settings"), |this, window, cx| {
                        this.open_settings(window, cx)
                    })
                },
            ];
        };
        let Some(index) = self.index_of(id) else {
            return Vec::new();
        };
        let prefs = Prefs::get(cx);
        let theme = prefs.theme;
        let vertical = prefs.settings.vertical_tabs;
        let sticky = prefs.settings.sticky_headers;
        let tab = &self.tabs[index];
        let pinned = tab.pinned;
        let title = self.title(tab, cx);
        let neighbor = |at: Option<usize>| {
            at.and_then(|at| self.tabs.get(at))
                .filter(|other| other.pinned == pinned)
                .map(|other| other.id)
        };
        let before = neighbor(index.checked_sub(1));
        let after = neighbor(Some(index + 1));
        let move_to = move |other: Option<u32>| {
            move |this: &mut Workspace, _: &mut Window, cx: &mut Context<Workspace>| {
                if let Some(other) = other {
                    this.move_tab(id, other, cx);
                }
            }
        };
        let mut entries = vec![
            entry(
                if pinned { t("Unpin tab") } else { t("Pin tab") },
                move |this, _, _| {
                    this.reorder(|tabs| {
                        if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == id) {
                            tab.pinned = !tab.pinned;
                        }
                    });
                },
            ),
            Entry {
                separated: true,
                ..entry(t("Copy tab title"), move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(title.clone()))
                })
            },
            entry(t("Rename tab"), move |this, window, cx| {
                this.start_rename(id, window, cx)
            }),
            Entry {
                enabled: tab.name.is_some(),
                ..entry(t("Reset tab name"), move |this, _, _| {
                    if let Some(index) = this.index_of(id) {
                        this.tabs[index].name = None;
                    }
                })
            },
            Entry {
                separated: true,
                enabled: before.is_some(),
                ..entry(
                    if vertical {
                        t("Move tab up")
                    } else {
                        t("Move tab left")
                    },
                    move_to(before),
                )
            },
            Entry {
                enabled: after.is_some(),
                ..entry(
                    if vertical {
                        t("Move tab down")
                    } else {
                        t("Move tab right")
                    },
                    move_to(after),
                )
            },
            Entry {
                separated: true,
                ..entry(t("Close tab"), move |this, window, cx| {
                    this.request_close_in(id, None, window, cx)
                })
            },
            entry(
                if sticky {
                    t("Hide sticky command headers")
                } else {
                    t("Show sticky command headers")
                },
                |_, window, cx| window.dispatch_action(Box::new(super::StickyAll), cx),
            ),
        ];
        // The default color and RaKit's six accents.
        let current = tab.color.as_deref();
        for (number, color) in [None]
            .into_iter()
            .chain(COLORS.iter().map(Some))
            .enumerate()
        {
            let name = color.map(|(name, ..)| *name);
            let shade = color.map_or(
                theme.muted,
                |&(_, _, dark, light)| {
                    if theme.dark { dark } else { light }
                },
            );
            let label = color.map_or_else(
                || "Default tab color".to_owned(),
                |(_, label, ..)| format!("{label} tab color"),
            );
            entries.push(Entry {
                separated: number == 0,
                swatch: Some((shade, current == name)),
                ..entry(label, move |this, _, _| {
                    if let Some(index) = this.index_of(id) {
                        this.tabs[index].color = name.map(str::to_owned);
                    }
                })
            });
        }
        let pane = tab.active;
        if self.views[&pane].ssh.is_some() {
            entries.push(entry(t("Reconnect SSH"), move |this, window, cx| {
                this.reconnect_ssh(pane, window, cx);
            }));
        }
        entries
    }

    fn run_entry(&mut self, run: &Run, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
        run(self, window, cx);
        cx.notify();
    }

    fn menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.entries(window, cx);
        let enabled: Vec<_> = (0..entries.len())
            .filter(|index| entries[*index].enabled)
            .collect();
        let Some(menu) = &mut self.menu else {
            return;
        };
        let position = enabled
            .iter()
            .position(|index| *index == menu.highlight)
            .unwrap_or(0);
        let count = enabled.len().max(1);
        let step = |by: usize| enabled.get((position + by) % count).copied().unwrap_or(0);
        match event.keystroke.key.as_str() {
            "down" => menu.highlight = step(1),
            "up" => menu.highlight = step(count - 1),
            "home" => menu.highlight = enabled.first().copied().unwrap_or(0),
            "end" => menu.highlight = enabled.last().copied().unwrap_or(0),
            "enter" | "space" => {
                if let Some(entry) = entries.get(menu.highlight).filter(|entry| entry.enabled) {
                    let run = entry.run.clone();
                    self.run_entry(&run, window, cx);
                }
            }
            "escape" | "tab" => self.close_menu(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The tab's context menu at the pointer, or the app menu under its button.
    pub(super) fn popup_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let theme = Prefs::get(cx).theme;
        let position = menu.tab.map(|(_, position)| position);
        let wide = position.is_none();
        let highlight = menu.highlight;
        let mut rows = Vec::new();
        let mut swatches = Vec::new();
        for (number, item) in self.entries(window, cx).into_iter().enumerate() {
            let separator = div().h(px(1.)).mx(px(3.)).my(px(4.)).bg(rgb(theme.line));
            let run = item.run.clone();
            let row = div()
                .id(("menu-item", number))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| this.run_entry(&run, window, cx)));
            if let Some((shade, chosen)) = item.swatch {
                if item.separated {
                    rows.push(separator.into_any_element());
                }
                swatches.push(
                    row.size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .border_2()
                        .border_color(if chosen || number == highlight {
                            rgb(theme.accent).into()
                        } else {
                            transparent_black()
                        })
                        .tooltip(tooltip(item.label))
                        .child(div().size(px(14.)).rounded_full().bg(rgb(shade))),
                );
                continue;
            }
            if item.separated {
                rows.push(separator.into_any_element());
            }
            let enabled = item.enabled;
            rows.push(
                div()
                    .id(("menu-row", number))
                    .child(
                        row.flex()
                            .items_center()
                            .gap(px(9.))
                            .px(px(8.))
                            .py(px(5.))
                            .when(wide, |row| row.h(px(32.)))
                            .rounded(px(4.))
                            .when(number == highlight && enabled, |row| {
                                row.bg(rgb(theme.accent_soft))
                            })
                            .when(!enabled, |row| row.opacity(0.4).cursor_default())
                            // The pointer moves the one highlight, as focus does in RaKit.
                            .when(enabled, |row| {
                                row.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                    if *hovered && let Some(menu) = &mut this.menu {
                                        menu.highlight = number;
                                        cx.notify();
                                    }
                                }))
                            })
                            .children(item.icon.map(|name| icon(name, 18., theme.text)))
                            .child(div().flex_1().child(item.label))
                            .child(
                                div()
                                    .text_size(ui_text(10.))
                                    .text_color(rgb(theme.muted))
                                    .child(item.shortcut),
                            ),
                    )
                    // A disabled item swallows the click.
                    .when(!enabled, |row| {
                        row.capture_any_mouse_down(|_, _, cx| cx.stop_propagation())
                    })
                    .into_any_element(),
            );
        }
        let surface = div()
            .track_focus(&menu.focus)
            .on_key_down(cx.listener(Self::menu_key))
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(if wide { 210. } else { 170. }))
            .p(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .shadow_lg()
            .text_size(ui_text(12.))
            .line_height(ui_text(17.))
            .text_color(rgb(theme.text))
            .on_mouse_down_out(
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    // The app menu's own button closes it through its click.
                    let trigger = wide
                        && event.position.y < px(TITLE_HEIGHT)
                        && event.position.x > window.viewport_size().width - px(40.);
                    if !trigger {
                        this.close_menu(window, cx);
                    }
                }),
            )
            .children(rows)
            .when(!swatches.is_empty(), |menu| {
                menu.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .px(px(3.))
                        .py(px(5.))
                        .children(swatches),
                )
            });
        let surface = surface.menu_in("tab-menu");
        Some(match position {
            Some(position) => deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(4.))
                    .child(surface),
            )
            .with_priority(1)
            .into_any_element(),
            None => div()
                .absolute()
                .top(px(TITLE_HEIGHT - 1.))
                .right(px(8.))
                .child(surface)
                .into_any_element(),
        })
    }
}

#[cfg(test)]
mod reorder_tests {
    // Not `*`: GPUI's prelude has its own `test`.
    use super::{lead_with_pinned, move_item};

    #[test]
    fn moving_a_tab_keeps_the_others_in_order_and_pinned_tabs_first() {
        let mut tabs = vec!["a", "b", "c", "d"];
        move_item(&mut tabs, 0, 2);
        assert_eq!(tabs, ["b", "c", "a", "d"]);
        move_item(&mut tabs, 3, 0);
        assert_eq!(tabs, ["d", "b", "c", "a"]);
        lead_with_pinned(&mut tabs, |tab| matches!(*tab, "c" | "a"));
        assert_eq!(tabs, ["c", "a", "d", "b"]);
    }
}
