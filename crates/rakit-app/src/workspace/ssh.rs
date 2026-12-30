//! The SSH workspace (Host, SFTP, Port Forwarding) and the OpenSSH terminal tab.
//!
//! The page is created on first use and then kept, so drafts, transfers and
//! tunnels survive closing it.

mod connection;
mod editor;
mod grid;
mod hosts;
mod navigation;
#[cfg(test)]
mod tests;

use super::sftp::SftpView;
use super::tunnels::TunnelsView;
use super::{MAX_PANES, Page, Workspace};
use crate::network::{HostTool, OpenHost};
use crate::prefs::ui_text;
use crate::ui::{
    CARD_RADIUS, CONTROL_RADIUS, Kind, dialog_button, dialog_field, page_tab, page_tabs,
    primary_button, text_field,
};
pub(super) use crate::ui::{
    dialog_close, dialog_footer as actions, dialog_header as dialog_heading, scrim as backdrop,
};
use crate::{
    icons::{icon, icon_button},
    motion::Motion,
    prefs::Prefs,
};
use crate::{pane::Pane, ssh_passwords::PasswordFiles};

type TypedPassword = std::rc::Rc<zeroize::Zeroizing<String>>;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    input::{Escape, InputEvent, InputState, MoveDown, MoveUp},
    menu::DropdownMenu,
};
use rakit_core::i18n::{t, tf};
use rakit_core::{
    DataDir,
    ssh::{self, Host},
    theme::Theme,
};
use std::collections::HashMap;

/// Sent by the SFTP and Port Forwarding views to open a host in a terminal tab.
pub(super) struct ConnectInTerminal(pub i64);

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Hosts,
    Sftp,
    Tunnels,
}

const TABS: [(Tab, &str); 3] = [
    (Tab::Hosts, "Host"),
    (Tab::Sftp, "SFTP"),
    (Tab::Tunnels, "Port Forwarding"),
];

// Indexes into a host's focus handles.
const GRIP: usize = 0;
const CONNECT: usize = 1;
const EDIT: usize = 2;
const REMOVE: usize = 3;
const TOOLS: usize = 4;

pub(super) struct Vault {
    workspace: WeakEntity<Workspace>,
    data: DataDir,
    tab: Tab,
    tab_focus: [FocusHandle; 3],
    sftp: Entity<SftpView>,
    pub(super) tunnels: Entity<TunnelsView>,
    hosts: Vec<Host>,
    ready: bool,
    status: Option<&'static str>,
    search: Entity<InputState>,
    /// The one host whose controls take part in Tab order.
    current: Option<i64>,
    handles: HashMap<i64, [FocusHandle; 5]>,
    writable: bool,
    pending: bool,
    editor: Option<Editor>,
    removing: Option<Host>,
    create_pending: bool,
    /// A host waiting for the list to load before its form opens.
    draft: Option<(Host, Option<TypedPassword>)>,
    /// An address from a network tool, waiting for the hosts to load.
    offered: Option<String>,
    add_focus: FocusHandle,
    cancel_focus: FocusHandle,
    /// Where the keyboard returns when a dialog closes.
    opener: Option<FocusHandle>,
    /// The page's own focus; holding it means "restore the last control".
    focus: FocusHandle,
    last_focus: Option<FocusHandle>,
    scroll: UniformListScrollHandle,
    _events: [Subscription; 4],
}

struct Editor {
    id: i64,
    fields: [Entity<InputState>; 4],
    password: Option<Entity<InputState>>,
    has_password: bool,
    clear_password: bool,
    _submit: Vec<Subscription>,
}

#[derive(Clone)]
struct DragHost {
    id: i64,
    label: SharedString,
}

impl Render for DragHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        div()
            .px(px(10.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(rgb(theme.raised))
            .text_color(rgb(theme.text))
            .text_size(ui_text(12.))
            .child(self.label.clone())
    }
}

impl Vault {
    pub(super) fn saved_sftp(&self, cx: &App) -> super::state::Sftp {
        self.sftp.read(cx).saved_view()
    }

    pub(super) fn saved_view(&self) -> (usize, Option<i64>) {
        (
            TABS.iter()
                .position(|(tab, _)| *tab == self.tab)
                .unwrap_or_default(),
            self.current,
        )
    }

    pub(super) fn shutdown(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let sftp = self.sftp.update(cx, SftpView::shutdown);
        let tunnels = self.tunnels.update(cx, TunnelsView::shutdown);
        cx.spawn(async move |_, _| {
            futures_lite::future::zip(sftp, tunnels).await;
        })
    }

    fn new(
        workspace: WeakEntity<Workspace>,
        data: DataDir,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("Find a host…")));
        let searched =
            cx.subscribe_in(
                &search,
                window,
                move |vault, _, event, window, cx| match event {
                    InputEvent::Change => {
                        cx.stop_active_drag(window);
                        vault.current = None;
                        vault.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                        cx.notify();
                    }
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } if !super::key_is_repeating() => {
                        if let Some(id) = vault.current_host(cx) {
                            vault.connect(id, window, cx);
                        }
                    }
                    _ => {}
                },
            );
        let sftp = cx.new(|cx| SftpView::new(data.clone(), window, cx));
        let tunnels = cx.new(|cx| TunnelsView::new(data.clone(), window, cx));
        let from_sftp = cx.subscribe_in(&sftp, window, |vault, _, event, window, cx| {
            let ConnectInTerminal(id) = event;
            vault.connect(*id, window, cx);
        });
        let from_tunnels = cx.subscribe_in(&tunnels, window, |vault, _, event, window, cx| {
            let ConnectInTerminal(id) = event;
            vault.connect(*id, window, cx);
        });
        let visibility = cx.observe_window_visibility(window, |vault, visibility, window, cx| {
            if !visibility.is_visible() && vault.focus.is_rendered(window) {
                cx.stop_active_drag(window);
            }
        });
        let mut vault = Self {
            workspace,
            data,
            tab: Tab::Hosts,
            tab_focus: std::array::from_fn(|_| cx.focus_handle()),
            sftp,
            tunnels,
            hosts: Vec::new(),
            ready: false,
            status: None,
            search,
            current: None,
            handles: HashMap::new(),
            writable: false,
            pending: false,
            editor: None,
            removing: None,
            create_pending: false,
            draft: None,
            offered: None,
            add_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
            opener: None,
            focus,
            last_focus: None,
            scroll: UniformListScrollHandle::new(),
            _events: [searched, from_sftp, from_tunnels, visibility],
        };
        vault.load(cx);
        vault
    }

    pub(super) fn dialog_open(&self, cx: &App) -> bool {
        match self.tab {
            Tab::Hosts => self.editor.is_some() || self.removing.is_some(),
            Tab::Sftp => self.sftp.read(cx).dialog_open(),
            Tab::Tunnels => self.tunnels.read(cx).dialog_open(),
        }
    }

    fn render_tabs(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let tabs = TABS.iter().enumerate().map(|(index, &(tab, label))| {
            let selected = tab == self.tab;
            let glyph = match tab {
                Tab::Hosts => "server",
                Tab::Sftp => "files",
                Tab::Tunnels => "plug",
            };
            page_tab(("ssh-tab", index), glyph, t(label), selected, theme)
                .track_focus(&self.tab_focus[index].clone().tab_stop(selected))
                .on_click(
                    cx.listener(move |vault, _, window, cx| vault.select_tab(index, window, cx)),
                )
                .on_key_down(cx.listener(move |vault, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    let count = TABS.len();
                    let next = match event.keystroke.key.as_str() {
                        "left" => (index + count - 1) % count,
                        "right" => (index + 1) % count,
                        "home" => 0,
                        "end" => count - 1,
                        _ => return,
                    };
                    cx.stop_propagation();
                    vault.select_tab(next, window, cx);
                }))
        });
        page_tabs(tabs, theme)
    }
}

/// A focusable text button; Enter and Space click it.
pub(super) fn button(
    id: &'static str,
    label: &'static str,
    primary: bool,
    theme: Theme,
) -> Stateful<Div> {
    let kind = if primary { Kind::Primary } else { Kind::Plain };
    dialog_button(id, label, kind, true, theme)
}

/// The toolbar above a list: search, a count, and the add button on the right.
pub(super) fn toolbar() -> Div {
    div()
        .flex_none()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(16.))
        .py(px(12.))
}

pub(super) fn search_box(
    input: &Entity<InputState>,
    label: &'static str,
    window: &Window,
    cx: &App,
    theme: Theme,
) -> Div {
    div().flex_1().max_w(px(340.)).child(text_field(
        input,
        label,
        Some("search"),
        Vec::new(),
        window,
        cx,
        theme,
    ))
}

pub(super) fn add_button(id: &'static str, label: &'static str, theme: Theme) -> Stateful<Div> {
    primary_button(id, label, theme)
        .tab_index(0)
        .flex_row_reverse()
        .gap(px(6.))
        .child(icon("plus", 14., theme.accent_contrast))
}

pub(super) fn count_badge(text: String, theme: Theme) -> Div {
    crate::ui::badge(text, None, theme).text_size(ui_text(11.))
}

/// A dialog panel to put inside [`scrim`].
pub(super) fn dialog(window: &Window, theme: Theme) -> Div {
    crate::ui::dialog(theme).w(px(420.).min(window.viewport_size().width - px(32.)))
}

pub(super) fn note(text: &'static str, theme: Theme) -> Div {
    div()
        .text_size(ui_text(11.))
        .text_color(rgb(theme.muted))
        .child(text)
}

/// A labelled input inside a dialog.
pub(super) fn field(
    label: &'static str,
    input: &Entity<InputState>,
    window: &Window,
    cx: &App,
    theme: Theme,
) -> Div {
    let control = text_field(input, label, None, Vec::new(), window, cx, theme).h(px(32.));
    dialog_field(label, control, theme)
}

/// The square before a host's name: its initial, or an icon for the local side.
pub(super) fn host_tile(mark: impl IntoElement, theme: Theme) -> Div {
    div()
        .size(px(36.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(CARD_RADIUS))
        .bg(rgba((theme.accent << 8) | 0x1f))
        .text_size(ui_text(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.accent))
        .child(mark)
}

pub(super) fn host_initial(host: &Host) -> String {
    host.label
        .chars()
        .find(|character| character.is_alphanumeric())
        .map_or_else(|| "?".into(), |first| first.to_uppercase().collect())
}

pub(crate) fn endpoint(host: &Host) -> String {
    let mut title = String::new();
    if !host.username.is_empty() {
        title.push_str(&host.username);
        title.push('@');
    }
    title.push_str(&host.address);
    if let Some(port) = host.port.filter(|port| *port != 22) {
        title.push_str(&format!(":{port}"));
    }
    title
}

impl Render for Vault {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        if self.ready
            && !self.pending
            && self.editor.is_none()
            && self.removing.is_none()
            && let Some(address) = self.offered.take()
        {
            cx.defer_in(window, |vault, window, cx| {
                let saved = vault
                    .hosts
                    .iter()
                    .any(|host| host.address.eq_ignore_ascii_case(&address));
                if saved {
                    vault
                        .search
                        .update(cx, |search, cx| search.set_value(address, window, cx));
                    vault.search.focus_handle(cx).focus(window, cx);
                } else {
                    let host = Host {
                        label: address.clone(),
                        address,
                        ..Host::default()
                    };
                    vault.start_edit(Some(&host), window, cx);
                }
            });
        }
        if self.draft.is_some()
            && self.ready
            && !self.pending
            && self.editor.is_none()
            && self.removing.is_none()
            && let Some((host, password)) = self.draft.take()
        {
            cx.defer_in(window, move |vault, window, cx| {
                vault.start_edit(Some(&host), window, cx);
                // Still masked, and saved only if the form is.
                if let Some(password) = password
                    && let Some(field) = vault
                        .editor
                        .as_ref()
                        .and_then(|editor| editor.password.clone())
                {
                    field.update(cx, |field, cx| {
                        field.set_value(password.to_string(), window, cx);
                    });
                }
            });
        }
        if self.create_pending
            && self.ready
            && !self.pending
            && self.editor.is_none()
            && self.removing.is_none()
        {
            self.create_pending = false;
            cx.defer_in(window, |vault, window, cx| {
                vault.start_edit(None, window, cx);
            });
        }
        if self.focus.is_focused(window) {
            // Just opened, or returning from an overlay: restore the last control.
            let restore = self.last_focus.clone();
            cx.defer_in(window, move |vault, window, cx| {
                if !vault.focus.is_focused(window) {
                    return;
                }
                match restore.filter(|handle| vault.focus.contains(handle, window)) {
                    Some(handle) => handle.focus(window, cx),
                    None if vault.tab == Tab::Hosts && vault.editor.is_some() => {
                        if let Some(editor) = &vault.editor {
                            editor.fields[0].focus_handle(cx).focus(window, cx);
                        }
                    }
                    None if vault.tab == Tab::Hosts && vault.removing.is_some() => {
                        vault.cancel_focus.focus(window, cx);
                    }
                    None if vault.tab == Tab::Tunnels && vault.tunnels.read(cx).dialog_open() => {
                        vault.tunnels.read(cx).dialog_focus(cx).focus(window, cx);
                    }
                    None if vault.tab == Tab::Hosts => vault.focus_home(window, cx),
                    None => {
                        let index = TABS.iter().position(|(tab, _)| *tab == vault.tab);
                        vault.tab_focus[index.unwrap_or(0)].focus(window, cx);
                    }
                }
            });
        } else if self.focus.contains_focused(window, cx) {
            self.last_focus = window.focused(cx);
        }
        let body = match self.tab {
            Tab::Hosts => self.render_hosts(theme, window, cx),
            Tab::Sftp => vec![self.sftp.clone().into_any_element()],
            Tab::Tunnels => vec![self.tunnels.clone().into_any_element()],
        };
        let dialog = (self.tab == Tab::Hosts)
            .then(|| self.render_dialog(theme, window, cx))
            .flatten();
        // Load errors have their own empty state; dialogs show their own status.
        let status = self.status.filter(|_| self.ready && dialog.is_none());
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(rgb(theme.terminal.background))
            .text_color(rgb(theme.text))
            .text_size(ui_text(12.))
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|vault, _: &super::ClosePane, window, cx| vault.close_page(window, cx)),
            )
            .on_action(
                cx.listener(|vault, _: &super::CloseTab, window, cx| vault.close_page(window, cx)),
            )
            .on_key_down(cx.listener(|vault, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    cx.stop_propagation();
                    if !event.is_held {
                        vault.dismiss(window, cx);
                    }
                }
            }))
            .on_action(cx.listener(|vault, _: &Escape, window, cx| {
                cx.stop_propagation();
                if !super::key_is_repeating() {
                    vault.dismiss(window, cx);
                }
            }))
            // Only Search moves into the list; other inputs keep their arrows.
            .capture_action(cx.listener(|vault, _: &MoveUp, window, cx| {
                if vault.search.focus_handle(cx).is_focused(window) {
                    cx.stop_propagation();
                    let last = vault.visible(cx).count().saturating_sub(1);
                    vault.focus_row(last, window, cx);
                }
            }))
            .capture_action(cx.listener(|vault, _: &MoveDown, window, cx| {
                if vault.search.focus_handle(cx).is_focused(window) {
                    cx.stop_propagation();
                    vault.focus_row(0, window, cx);
                }
            }))
            .child(self.render_tabs(theme, cx))
            .children(status.map(|status| {
                div()
                    .flex_none()
                    .px(px(12.))
                    .py(px(4.))
                    .text_color(rgb(theme.warning))
                    .child(t(status))
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .children(body)
                    .drop_in((
                        "ssh-page",
                        TABS.iter()
                            .position(|(tab, _)| *tab == self.tab)
                            .unwrap_or(0),
                    )),
            )
            .children(dialog)
    }
}
