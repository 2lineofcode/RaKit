//! Tab strip and pane headers: rename, pin, color, reorder, and moving panes.

use super::{Axis, Layout, MAX_PER_TAB, Tab, Workspace};
use crate::{
    icons::{icon, icon_button, short_path},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    ResizableState,
    input::{Escape, Input, InputEvent, InputState},
};
use rakit_core::theme::Theme;

/// The colors RaKit stores by name.
/// RaKit's accent colors for tabs: name, label, dark and light.
const COLORS: [(&str, &str, u32, u32); 6] = [
    ("blue", "Blue", 0x79a9ff, 0x315caa),
    ("purple", "Purple", 0xbd96ff, 0x7546ac),
    ("pink", "Pink", 0xff8cbd, 0xa83970),
    ("orange", "Orange", 0xffb066, 0x9b4f16),
    ("green", "Green", 0x78d99a, 0x456d30),
    ("teal", "Teal", 0x59d6cb, 0x21736d),
];

#[derive(Clone)]
pub(super) struct DragTab(u32);

#[derive(Clone)]
pub(super) struct DragPane(pub EntityId);

/// The label that follows the pointer.
struct Ghost(SharedString);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        div()
            .px_2()
            .py_1()
            .rounded(px(6.))
            .bg(rgb(theme.raised))
            .text_sm()
            .text_color(rgb(theme.text))
            .child(self.0.clone())
    }
}

#[derive(Clone, Copy)]
pub(super) enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

pub(super) struct Rename {
    tab: u32,
    input: Entity<InputState>,
    _events: Subscription,
}

fn tint(tab: &Tab, theme: Theme) -> Option<u32> {
    let name = tab.color.as_deref()?;
    COLORS
        .iter()
        .find(|(color, ..)| *color == name)
        .map(|&(_, _, dark, light)| if theme.dark { dark } else { light })
}

fn button(id: impl Into<ElementId>, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .rounded(px(6.))
        .px(px(8.))
        .py(px(4.))
        .text_size(px(13.))
        .text_color(rgb(theme.text))
        .hover(move |item| item.bg(rgb(theme.raised)))
}

impl Workspace {
    pub(super) fn title(&self, tab: &Tab, cx: &App) -> String {
        tab.name.clone().unwrap_or_else(|| {
            self.views[&tab.active]
                .pane
                .read(cx)
                .shell_context()
                .cwd
                // The parent folder tells same-named projects apart.
                .map(|cwd| {
                    let short = short_path(&cwd);
                    let inside = short.strip_prefix("~/").unwrap_or(&short);
                    let mut parts: Vec<_> = inside.rsplit('/').take(2).collect();
                    parts.reverse();
                    parts.join("/")
                })
                .unwrap_or_else(|| "Terminal".into())
        })
    }

    fn index_of(&self, tab: u32) -> Option<usize> {
        self.tabs.iter().position(|item| item.id == tab)
    }

    /// Keep the active tab selected while `change` reorders the list.
    fn reorder(&mut self, change: impl FnOnce(&mut Vec<Tab>)) {
        let active = self.tabs.get(self.active_tab).map(|tab| tab.id);
        change(&mut self.tabs);
        // Pinned tabs always lead; the sort keeps the order within each group.
        self.tabs.sort_by_key(|tab| !tab.pinned);
        if let Some(index) = active.and_then(|id| self.index_of(id)) {
            self.active_tab = index;
        }
    }

    fn move_tab(&mut self, from: u32, to: u32, cx: &mut Context<Self>) {
        let (Some(from), Some(to)) = (self.index_of(from), self.index_of(to)) else {
            return;
        };
        self.reorder(|tabs| {
            let tab = tabs.remove(from);
            tabs.insert(to.min(tabs.len()), tab);
        });
        cx.notify();
    }

    fn start_rename(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        let title = self.title(&self.tabs[index], cx);
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |input, cx| input.insert(title, window, cx));
        let events = cx.subscribe_in(&input, window, |this, input, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                let name: String = input
                    .read(cx)
                    .value()
                    .trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(80)
                    .collect();
                this.finish_rename(Some(name), window, cx);
            }
        });
        input.focus_handle(cx).focus(window, cx);
        self.menu = None;
        self.rename = Some(Rename {
            tab: id,
            input,
            _events: events,
        });
        cx.notify();
    }

    fn finish_rename(&mut self, name: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        if let (Some(name), Some(index)) = (name, self.index_of(rename.tab)) {
            // An empty name goes back to following the folder.
            self.tabs[index].name = (!name.is_empty()).then_some(name);
        }
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.focus(tab.active, window, cx);
        }
    }

    /// Detach a pane from its tab, dropping the tab when it was the last one.
    fn take_pane(&mut self, pane: EntityId) -> bool {
        let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.layout.panes().contains(&pane))
        else {
            return false;
        };
        let tab = &mut self.tabs[index];
        match tab.layout.remove(&[pane]) {
            Some(layout) => {
                if tab.active == pane {
                    tab.active = layout.panes()[0];
                }
                tab.layout = layout;
                tab.maximized = false;
            }
            None => {
                self.tabs.remove(index);
                if self.active_tab > index {
                    self.active_tab -= 1;
                }
                self.active_tab = self.active_tab.min(self.tabs.len().saturating_sub(1));
            }
        }
        true
    }

    /// Put `pane` on one side of `target`, which may live in another tab.
    pub(super) fn drop_pane(
        &mut self,
        pane: EntityId,
        target: EntityId,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(destination) = self
            .tabs
            .iter()
            .find(|tab| tab.layout.panes().contains(&target))
        else {
            return;
        };
        let panes = destination.layout.panes();
        if pane == target || (!panes.contains(&pane) && panes.len() >= MAX_PER_TAB) {
            return;
        }
        let destination = destination.id;
        if !self.take_pane(pane) {
            return;
        }
        let Some(index) = self.index_of(destination) else {
            return;
        };
        let node = self.id();
        let state = cx.new(|_| ResizableState::default());
        let axis = match side {
            Side::Left | Side::Right => Axis::Horizontal,
            Side::Top | Side::Bottom => Axis::Vertical,
        };
        let before = matches!(side, Side::Left | Side::Top);
        let tab = &mut self.tabs[index];
        tab.layout.place(target, pane, before, axis, node, &state);
        tab.active = pane;
        tab.maximized = false;
        self.active_tab = index;
        self.focus(pane, window, cx);
    }

    /// Dropping on a tab puts the pane at the left of that tab.
    fn drop_pane_on_tab(
        &mut self,
        pane: EntityId,
        tab: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.index_of(tab) else {
            return;
        };
        let panes = self.tabs[index].layout.panes();
        if panes.contains(&pane) || panes.len() >= MAX_PER_TAB || !self.take_pane(pane) {
            return;
        }
        let Some(index) = self.index_of(tab) else {
            return;
        };
        let node = self.id();
        let state = cx.new(|_| ResizableState::default());
        let tab = &mut self.tabs[index];
        tab.layout = Layout::Split(
            Axis::Horizontal,
            node,
            0.5,
            state,
            Box::new(Layout::Pane(pane)),
            Box::new(tab.layout.clone()),
        );
        tab.active = pane;
        tab.maximized = false;
        self.active_tab = index;
        self.focus(pane, window, cx);
    }

    fn drop_pane_on_new_tab(
        &mut self,
        pane: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let alone = self.tabs.iter().any(|tab| tab.layout.panes() == [pane]);
        if alone || self.tabs.len() >= 16 || !self.take_pane(pane) {
            return;
        }
        let id = self.id();
        self.tabs.push(Tab {
            id,
            name: None,
            pinned: false,
            color: None,
            layout: Layout::Pane(pane),
            active: pane,
            maximized: false,
        });
        self.active_tab = self.tabs.len() - 1;
        self.focus(pane, window, cx);
    }

    fn tab_item(&self, index: usize, vertical: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = Prefs::get(cx).theme;
        let tab = &self.tabs[index];
        let id = tab.id;
        let title = self.title(tab, cx);
        let color = tint(tab, theme);
        let renaming = self.rename.as_ref().filter(|rename| rename.tab == id);
        let busy = tab
            .layout
            .panes()
            .iter()
            .any(|pane| self.views[pane].pane.read(cx).session_busy());
        let ghost = SharedString::from(title.clone());
        let active = index == self.active_tab;
        let group = SharedString::from(format!("tab-{id}"));
        let text = if active {
            theme.heading
        } else {
            theme.secondary
        };
        // Folder tabs show a folder; the home shell shows a terminal, as RaKit does.
        let folder = tab.name.is_none() && title != "~" && title != "Terminal";
        // A pinned tab shows the start of its name.
        let monogram = tab.pinned.then(|| {
            let last = title
                .rsplit('/')
                .find(|part| !part.is_empty())
                .unwrap_or(&title);
            if last == "~" {
                (index + 1).to_string()
            } else {
                last.chars().take(2).collect()
            }
        });
        // The whole path, when the title only shows its end.
        let full = self.views[&tab.active]
            .pane
            .read(cx)
            .shell_context()
            .cwd
            .map(|cwd| short_path(&cwd))
            .filter(|full| tab.name.is_none() && *full != title);
        let glyph = if self.views[&tab.active].ssh.is_some() {
            "server"
        } else if folder {
            "folder"
        } else {
            "terminal"
        };
        let badge = if active && folder {
            (theme.accent_soft, theme.accent)
        } else {
            (theme.control, text)
        };
        let idle = rgba((theme.heading << 8) | 0x0f);
        let hover = rgba((theme.heading << 8) | 0x1c);
        let corner = |name: &'static str| {
            svg()
                .path(name)
                .absolute()
                .bottom_0()
                .size(px(5.))
                .text_color(rgb(theme.terminal.background))
        };
        div()
            .id(("tab", id as usize))
            .group(group.clone())
            .when_some(full, |tab, full| {
                let full = SharedString::from(full);
                tab.tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(window, cx)
                })
            })
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(10.))
            .pr(px(4.))
            .cursor_pointer()
            .relative()
            .text_size(px(11.))
            .text_color(rgb(text))
            .map(|item| {
                if vertical {
                    item.w_full().h(px(28.)).rounded(px(8.))
                } else if active {
                    // The active tab runs into the terminal below it.
                    item.w(px(176.))
                        .min_w(px(96.))
                        .h(px(35.))
                        .rounded_t(px(10.))
                        .bg(rgb(theme.terminal.background))
                        .child(corner("tab-corner-left").left(px(-5.)))
                        .child(corner("tab-corner-right").right(px(-5.)))
                } else {
                    item.w(px(172.))
                        .min_w(px(92.))
                        .h(px(27.))
                        .mb(px(5.))
                        .mx(px(2.))
                        .rounded(px(12.))
                        .bg(idle)
                        .hover(move |item| item.bg(hover))
                }
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() > 1 {
                    this.start_rename(id, window, cx);
                } else if let Some(index) = this.index_of(id) {
                    this.select_tab(index, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.menu = Some((id, event.position));
                    cx.notify();
                }),
            )
            // Pressing a tab must not start a window drag from the title bar.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_drag(DragTab(id), move |_, _, _, cx| {
                cx.new(|_| Ghost(ghost.clone()))
            })
            .drag_over::<DragTab>(move |item, _, _, _| item.bg(rgb(theme.accent_soft)))
            .drag_over::<DragPane>(move |item, _, _, _| item.bg(rgb(theme.accent_soft)))
            .on_drop(cx.listener(move |this, drag: &DragTab, _, cx| this.move_tab(drag.0, id, cx)))
            .on_drop(cx.listener(move |this, drag: &DragPane, window, cx| {
                this.drop_pane_on_tab(drag.0, id, window, cx)
            }))
            .child(
                div()
                    .size(px(17.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .bg(rgb(badge.0))
                    .map(|mark| match monogram {
                        Some(letters) => mark
                            .text_size(px(9.))
                            .text_color(rgb(color.unwrap_or(badge.1)))
                            .child(letters),
                        None => mark.child(icon(glyph, 14., color.unwrap_or(badge.1))),
                    }),
            )
            .children(busy.then(|| {
                div()
                    .flex_none()
                    .size(px(5.))
                    .rounded_full()
                    .bg(rgb(theme.success))
            }))
            .child(match renaming {
                Some(rename) => div()
                    .flex_1()
                    .min_w_0()
                    .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                        cx.stop_propagation();
                        this.finish_rename(None, window, cx);
                    }))
                    .child(Input::new(&rename.input).aria_label("Tab name"))
                    .into_any_element(),
                None => div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(if active {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .child(title)
                    .into_any_element(),
            })
            .child(
                icon_button(("tab-close", id as usize), "x", "Close tab", theme)
                    .size(px(22.))
                    .mr(px(2.))
                    .invisible()
                    .group_hover(group, |close| close.visible())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if let Some(index) = this.index_of(id) {
                            this.select_tab(index, window, cx);
                            this.request_close(true, window, cx);
                        }
                    })),
            )
            .into_any_element()
    }

    /// The tabs and the "+" button, which also accepts a dragged pane.
    pub(super) fn tab_strip(&self, vertical: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = Prefs::get(cx).theme;
        let mut items: Vec<_> = (0..self.tabs.len())
            .map(|index| self.tab_item(index, vertical, cx))
            .collect();
        items.push(
            icon_button("new-terminal", "plus", "New terminal tab", theme)
                .when(!vertical, |plus| plus.mb(px(4.)).ml(px(2.)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .drag_over::<DragPane>(move |item, _, _, _| item.bg(rgb(theme.accent_soft)))
                .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx)))
                .on_drop(cx.listener(|this, drag: &DragPane, window, cx| {
                    this.drop_pane_on_new_tab(drag.0, window, cx)
                }))
                .into_any_element(),
        );
        items
    }

    /// The window's title bar: Explorer toggle, tabs and the app menu.
    pub(super) fn title_bar(&self, tabs: Vec<AnyElement>, cx: &mut Context<Self>) -> Div {
        let theme = Prefs::get(cx).theme;
        div()
            .relative()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_end()
            .pl(px(82.))
            .pr(px(8.))
            .bg(rgb(theme.frame))
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count > 1 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(1.))
                    .bg(rgb(theme.line)),
            )
            .child(
                div()
                    .id("toggle-explorer")
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .mb(px(6.))
                    .mr(px(8.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .bg(if self.explorer_visible {
                        rgb(theme.accent_soft)
                    } else {
                        rgba((theme.heading << 8) | 0x0f)
                    })
                    .child(icon(
                        if self.explorer_visible {
                            "panel-left-open"
                        } else {
                            "panel-left"
                        },
                        16.,
                        if self.explorer_visible {
                            theme.accent
                        } else {
                            theme.secondary
                        },
                    ))
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("Explorer (⌘B)")
                            .build(window, cx)
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_explorer(window, cx))),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_end()
                    .px(px(5.))
                    .gap(px(4.))
                    .overflow_hidden()
                    .children(tabs),
            )
            .child(
                icon_button("app-menu", "ellipsis", "More", theme)
                    .mb(px(5.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.app_menu = !this.app_menu;
                        cx.notify();
                    })),
            )
    }

    pub(super) fn app_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.app_menu {
            return None;
        }
        let theme = Prefs::get(cx).theme;
        let item = |key: &'static str, label: &'static str, shortcut: &'static str| {
            button(key, theme)
                .flex()
                .items_center()
                .gap(px(16.))
                .child(div().flex_1().child(label))
                .child(div().text_color(rgb(theme.muted)).child(shortcut))
        };
        Some(
            div()
                .absolute()
                .top(px(40.))
                .right(px(8.))
                .occlude()
                .flex()
                .flex_col()
                .p_1()
                .min_w(px(210.))
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.panel))
                .shadow_md()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.app_menu = false;
                    cx.notify();
                }))
                .child(
                    item("menu-palette", "Command Palette", "⌘P").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.app_menu = false;
                            this.open_palette("", window, cx);
                        },
                    )),
                )
                .child(item("menu-ssh", "SSH", "⌥3").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.app_menu = false;
                        this.open_ssh(window, cx);
                    },
                )))
                .child(item("menu-git", "Git Changes", "⌘⇧+").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.app_menu = false;
                        this.toggle_git(window, cx);
                    },
                )))
                .child(
                    item("menu-settings", "Settings", "⌘,").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.app_menu = false;
                            this.open_settings(window, cx);
                        },
                    )),
                )
                .into_any_element(),
        )
    }

    pub(super) fn tab_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, position) = self.menu?;
        let index = self.index_of(id)?;
        let prefs = Prefs::get(cx);
        let theme = prefs.theme;
        let sticky = prefs.settings.sticky_headers;
        let tab = &self.tabs[index];
        let pinned = tab.pinned;
        let title = self.title(tab, cx);
        let same_group = |other: Option<&Tab>| other.is_some_and(|other| other.pinned == pinned);
        let before = index
            .checked_sub(1)
            .and_then(|at| self.tabs.get(at))
            .filter(|other| other.pinned == pinned)
            .map(|other| other.id);
        let after = self
            .tabs
            .get(index + 1)
            .filter(|_| same_group(self.tabs.get(index + 1)));
        let after = after.map(|other| other.id);
        let vertical = prefs.settings.vertical_tabs;

        type Run = Box<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;
        let mut items: Vec<(&'static str, bool, bool, Run)> = Vec::new();
        let mut item = |label, enabled, separated, run: Run| {
            items.push((label, enabled, separated, run));
        };
        item(
            if pinned { "Unpin tab" } else { "Pin tab" },
            true,
            false,
            Box::new(move |this, _, _| {
                this.reorder(|tabs| {
                    if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == id) {
                        tab.pinned = !tab.pinned;
                    }
                });
            }),
        );
        item(
            "Copy tab title",
            true,
            true,
            Box::new(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(title.clone()))
            }),
        );
        item(
            "Rename tab",
            true,
            false,
            Box::new(move |this, window, cx| this.start_rename(id, window, cx)),
        );
        item(
            "Reset tab name",
            tab.name.is_some(),
            false,
            Box::new(move |this, _, _| {
                if let Some(index) = this.index_of(id) {
                    this.tabs[index].name = None;
                }
            }),
        );
        item(
            if vertical {
                "Move tab up"
            } else {
                "Move tab left"
            },
            before.is_some(),
            true,
            Box::new(move |this, _, cx| {
                if let Some(before) = before {
                    this.move_tab(id, before, cx);
                }
            }),
        );
        item(
            if vertical {
                "Move tab down"
            } else {
                "Move tab right"
            },
            after.is_some(),
            false,
            Box::new(move |this, _, cx| {
                if let Some(after) = after {
                    this.move_tab(id, after, cx);
                }
            }),
        );
        item(
            "Close tab",
            true,
            true,
            Box::new(move |this, window, cx| {
                if let Some(index) = this.index_of(id) {
                    this.select_tab(index, window, cx);
                    this.request_close(true, window, cx);
                }
            }),
        );
        item(
            if sticky {
                "Hide sticky command headers"
            } else {
                "Show sticky command headers"
            },
            true,
            false,
            Box::new(|_, window, cx| {
                window.dispatch_action(Box::new(crate::workspace::StickyAll), cx)
            }),
        );
        let rows = items
            .into_iter()
            .enumerate()
            .map(|(number, (label, enabled, separated, run))| {
                div()
                    .flex()
                    .flex_col()
                    .when(separated, |group| {
                        group.child(div().h(px(1.)).mx(px(3.)).my(px(4.)).bg(rgb(theme.line)))
                    })
                    .child(
                        div()
                            .id(("tab-menu", number))
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(4.))
                            .when(!enabled, |row| row.opacity(0.4))
                            .when(enabled, |row| {
                                row.cursor_pointer()
                                    .hover(move |row| row.bg(rgb(theme.accent_soft)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.menu = None;
                                        run(this, window, cx);
                                        cx.notify();
                                    }))
                            })
                            .child(label),
                    )
            })
            .collect::<Vec<_>>();
        // The default color and RaKit's six accents, the current one ringed.
        let current = tab.color.clone();
        let swatches = [None]
            .into_iter()
            .chain(COLORS.iter().map(Some))
            .enumerate()
            .map(|(number, color)| {
                let chosen = current.as_deref() == color.map(|(name, ..)| *name);
                let shade = color.map_or(
                    theme.muted,
                    |&(_, _, dark, light)| {
                        if theme.dark { dark } else { light }
                    },
                );
                let label = color.map_or_else(
                    || "Default tab color".to_owned(),
                    |(_, name, ..)| format!("{name} tab color"),
                );
                div()
                    .id(("tab-color", number))
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_2()
                    .border_color(rgba(if chosen {
                        (theme.accent << 8) | 0xff
                    } else {
                        0
                    }))
                    .cursor_pointer()
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
                    })
                    .child(div().size(px(14.)).rounded_full().bg(rgb(shade)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        if let Some(index) = this.index_of(id) {
                            this.tabs[index].color = color.map(|(name, ..)| (*name).to_owned());
                        }
                        cx.notify();
                    }))
            })
            .collect::<Vec<_>>();
        let menu = div()
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(170.))
            .p(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .shadow_lg()
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(rgb(theme.text))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .children(rows)
            .child(div().h(px(1.)).mx(px(3.)).my(px(4.)).bg(rgb(theme.line)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(2.))
                    .px(px(3.))
                    .children(swatches),
            );
        Some(
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(4.))
                    .child(menu),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// A pane in a split, with a drag handle and drop zones on each side.
    pub(super) fn pane_frame(&self, pane: EntityId, cx: &mut Context<Self>) -> AnyElement {
        let theme = Prefs::get(cx).theme;
        let view = &self.views[&pane];
        let split = self
            .tabs
            .get(self.active_tab)
            .is_some_and(|tab| tab.layout.panes().len() > 1 && !tab.maximized);
        let title = view
            .pane
            .read(cx)
            .shell_context()
            .cwd
            .unwrap_or_else(|| "Terminal".into());
        let ghost = SharedString::from(title.clone());
        let dragging = cx.has_active_drag();
        let zone = |side: Side, cx: &mut Context<Self>| {
            let base = div()
                .id(("drop-zone", side as usize))
                .absolute()
                .drag_over::<DragPane>(move |zone, _, _, _| {
                    zone.bg(rgba((theme.accent << 8) | 0x40))
                })
                .on_drop(cx.listener(move |this, drag: &DragPane, window, cx| {
                    this.drop_pane(drag.0, pane, side, window, cx)
                }));
            let quarter = relative(0.25);
            match side {
                Side::Left => base.left_0().top_0().bottom_0().w(quarter),
                Side::Right => base.right_0().top_0().bottom_0().w(quarter),
                Side::Top => base.top_0().left(quarter).right(quarter).h(relative(0.5)),
                Side::Bottom => base
                    .bottom_0()
                    .left(quarter)
                    .right(quarter)
                    .h(relative(0.5)),
            }
        };
        let zones = dragging
            .then(|| [Side::Left, Side::Right, Side::Top, Side::Bottom].map(|side| zone(side, cx)));
        div()
            .id(("pane", pane))
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when(split, |frame| {
                frame.child(
                    div()
                        .id(("pane-header", pane))
                        .flex_none()
                        .px_2()
                        .h(px(18.))
                        .truncate()
                        .cursor_grab()
                        .text_size(px(11.))
                        .text_color(rgb(theme.muted))
                        .on_drag(DragPane(pane), move |_, _, _, cx| {
                            cx.new(|_| Ghost(ghost.clone()))
                        })
                        .child(format!("⠿ {title}")),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(view.pane.clone()),
            )
            .children(zones.into_iter().flatten())
            .into_any_element()
    }
}
