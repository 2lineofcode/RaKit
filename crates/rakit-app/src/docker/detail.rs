//! One Compose project and one container, each with its own tabs.

mod container;
mod overview;
mod project;

use super::{compose::*, containers::*, render::*, *};
use crate::motion::Motion as _;
use crate::{
    git::date,
    network::ui,
    prefs::{Prefs, ui_text},
    ui as controls,
};
use gpui_kit::component::input::EditorState;
use rakit_core::{docker::Detail, theme::Theme};

/// The services a compose file declares, each with its line.
pub(super) type Outline = Vec<(SharedString, u32)>;

/// What the tabs of the open page have read.
#[derive(Default)]
pub(super) struct Page {
    /// The project page's name; a container page may be open on top of it.
    pub project: Option<String>,
    /// The tab other than Logs, which is the log overlay itself.
    pub section: usize,
    /// Environment and command of the open container, never kept past its page.
    pub detail: Option<(String, Result<Detail, String>)>,
    pub revealed: HashSet<usize>,
    pub reveal_all: bool,
    /// Which compose file, and its text.
    pub file: Option<(usize, Result<SharedString, String>)>,
    /// The editor showing that text, with the services it declares.
    pub editor: Option<(Entity<EditorState>, Outline)>,
    /// Services tab filter: all, running or stopped.
    pub show: usize,
    /// Structure tab: its search field and the card under the pointer.
    pub find: Option<(Entity<InputState>, Subscription)>,
    pub hover: Option<String>,
    pub job: Option<ScanJob<()>>,
}

/// The tabs of a page, with what acts on the open tab at their right.
fn tab_bar(
    (id, labels): (&'static str, &[&'static str]),
    active: usize,
    trailing: Option<Div>,
    slide: &mut controls::Slide,
    theme: Theme,
    cx: &mut Context<DockerView>,
    pick: fn(&mut DockerView, usize, &mut Window, &mut Context<DockerView>),
) -> Div {
    let tabs = labels
        .iter()
        .enumerate()
        .map(|(index, &label)| {
            div()
                .id((id, index))
                .debug_selector(move || format!("{id}-{index}"))
                .tab_index(0)
                .px(px(10.))
                .py(px(8.))
                .cursor_pointer()
                // The sliding bar draws the selection under this space.
                .border_b_2()
                .border_color(transparent_black())
                .text_color(rgb(if index == active {
                    theme.heading
                } else {
                    theme.secondary
                }))
                .when(index == active, |tab| tab.font_weight(FontWeight::SEMIBOLD))
                .hover(move |tab| tab.text_color(rgb(theme.heading)))
                .child(t(label))
                .on_click(cx.listener(move |view, _, window, cx| pick(view, index, window, cx)))
        })
        .collect();
    div()
        .flex_none()
        .mx(px(ui::PAGE))
        .flex()
        .flex_wrap()
        .items_end()
        .gap(px(4.))
        .border_b_1()
        .border_color(rgb(theme.line))
        .relative()
        .children(controls::sliding_underline(slide, active, tabs, theme))
        .children(trailing.map(|trailing| trailing.ml_auto().pb(px(5.))))
}

/// The home directory written short, so the end of a path stays in view.
fn short_path(path: &str) -> String {
    std::env::var("HOME")
        .ok()
        .filter(|home| !home.is_empty())
        .and_then(|home| {
            let rest = path.strip_prefix(&home)?;
            rest.starts_with('/').then(|| format!("~{rest}"))
        })
        .unwrap_or_else(|| path.to_owned())
}

impl DockerView {
    /// Drops what a page read, secrets included.
    pub(super) fn leave_page(&mut self) {
        self.page = Page::default();
        self.selected = None;
        self.clear_overlay();
    }

    /// The path back, such as Compose › shop › web-1, while a page is open.
    pub(super) fn crumbs(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let (project, leaf) = match (self.opened(), self.opened_project()) {
            (Some(c), _) => (c.project.as_ref().map(|p| p.name.clone()), c.name.clone()),
            (None, Some((project, _))) => (None, project.name),
            (None, None) => return None,
        };
        let title = |text: String| {
            div()
                .text_size(ui_text(18.))
                .line_height(ui_text(24.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let link = |id: &'static str, text: String| {
            title(text)
                .id(id)
                .debug_selector(move || id.into())
                .tab_index(0)
                .flex_none()
                .cursor_pointer()
                .text_color(rgb(theme.accent))
                .hover(|link| link.underline())
        };
        let separator = || crate::icons::icon("chevron-right", 14., theme.muted);
        let mut bar = div().flex().items_center().min_w_0().gap(px(8.)).child(
            link("crumb-root", t(TABS[self.tab as usize].2).into()).on_click(cx.listener(
                |view, _, window, cx| {
                    view.leave_page();
                    view.focus.focus(window, cx);
                    cx.notify();
                },
            )),
        );
        if let Some(name) = project {
            bar = bar
                .child(separator())
                .child(link("crumb-project", name.clone()).on_click(cx.listener(
                    move |view, _, window, cx| view.open_project(name.clone(), window, cx),
                )));
        }
        Some(
            bar.child(separator()).child(
                title(leaf)
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(theme.heading)),
            ),
        )
    }
}
