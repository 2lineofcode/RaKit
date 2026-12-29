//! The Compose file tab: a read-only editor beside the list of its services.

use super::{containers::*, render::*, *};
use crate::{
    network::ui,
    prefs::{Prefs, ui_text},
    preview::language,
    ui as controls,
};
use gpui_kit::component::{
    ActiveTheme,
    input::{Editor, EditorState, Position},
};
use rakit_core::theme::Theme;

/// The services a compose file declares, each with its line, counted from zero.
fn outline(text: &str) -> Vec<(SharedString, u32)> {
    let mut found = Vec::new();
    let (mut inside, mut depth) = (false, None);
    for (line, text) in (0..).zip(text.lines()) {
        let trimmed = text.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = text.len() - trimmed.len();
        if indent == 0 {
            inside = trimmed.trim_end() == "services:";
            continue;
        }
        if inside
            && indent == *depth.get_or_insert(indent)
            && let Some((name, _)) = trimmed.split_once(':')
        {
            let name = name.trim_matches(['"', '\'']);
            found.push((SharedString::from(name.to_owned()), line));
        }
    }
    found
}

impl DockerView {
    pub(super) fn read_file(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(path) = self
            .opened_project()
            .and_then(|(project, _)| project.files.get(at).cloned())
        else {
            return;
        };
        self.page.editor = None;
        // The paths are the daemon's; on a remote one they are not this computer's.
        if self.remote() {
            self.page.file = Some((at, Err(t("The files are on the remote machine.").into())));
            return;
        }
        let (job, finished) = ScanJob::new(());
        let cancel = job.cancel.clone();
        self.page.job = Some(job);
        let task = cx.background_spawn(async move {
            let _finished = finished;
            docker::read_compose_file(&path)
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                view.page.job = None;
                let text = result.map(SharedString::from);
                view.page.file = Some((at, text.map_err(|error| describe(&error))));
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn file_tab(
        &mut self,
        project: &Project,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let at = self.page.file.as_ref().map_or(0, |(at, _)| *at);
        // One chip per file, only when there is a choice.
        let picker = (project.files.len() > 1).then(|| {
            let chip = |(index, path): (usize, &String)| {
                let name = path.rsplit('/').next().unwrap_or(path).to_owned();
                controls::chip(("compose-file", index), name, index == at, true, theme).on_click(
                    cx.listener(move |view, _, _, cx| {
                        view.read_file(index, cx);
                        cx.notify();
                    }),
                )
            };
            project
                .files
                .iter()
                .enumerate()
                .map(chip)
                .collect::<Vec<_>>()
        });
        let path = project.files.get(at).cloned().unwrap_or_default();
        let text = match &self.page.file {
            Some((_, Ok(text))) => Some(text.clone()),
            _ => None,
        };
        if let Some(text) = &text
            && self.page.editor.is_none()
        {
            let services = outline(text);
            let language = language(&path);
            let editor = cx.new(|cx| {
                EditorState::new(window, cx)
                    .language(language)
                    .line_number(true)
                    .folding(true)
                    .searchable(true)
                    .soft_wrap(false)
            });
            editor.update(cx, |editor, cx| editor.set_value(text.clone(), window, cx));
            self.page.editor = Some((editor, services));
        }
        let body = match (&self.page.file, &self.page.editor) {
            (Some((_, Err(error))), _) => ui::empty(
                "warning",
                t("Unable to read the file"),
                Some(error.clone().into()),
                theme,
            )
            .into_any_element(),
            (_, Some((editor, services))) => {
                let outline = (!services.is_empty()).then(|| {
                    surface_card(theme)
                        .id("compose-outline")
                        .flex_none()
                        .w(px(168.))
                        .p(px(6.))
                        .gap(px(1.))
                        .overflow_y_scroll()
                        .child(
                            detail(tf("{0} services", &[&services.len().to_string()]), theme)
                                .px(px(8.))
                                .py(px(4.)),
                        )
                        .children(services.iter().enumerate().map(|(index, (name, line))| {
                            let (editor, line) = (editor.clone(), *line);
                            controls::list_row(("compose-service-line", index), false, theme)
                                .debug_selector(move || format!("docker-outline-{index}"))
                                .tab_index(0)
                                .flex_none()
                                .h(px(28.))
                                .px(px(8.))
                                .gap(px(6.))
                                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                                .child(detail((line + 1).to_string(), theme))
                                .on_click(move |_, window, cx| {
                                    editor.update(cx, |editor, cx| {
                                        editor.set_cursor_position(
                                            Position::new(line, 0),
                                            window,
                                            cx,
                                        )
                                    });
                                })
                        }))
                });
                div()
                    .size_full()
                    .flex()
                    .gap(px(8.))
                    .children(outline)
                    .child(
                        surface_card(theme)
                            .flex_1()
                            .min_w_0()
                            .p(px(4.))
                            // The editor's gutter paints its own background.
                            .bg(cx.theme().background)
                            .font_family(Prefs::get(cx).terminal_font(cx))
                            .text_size(ui_text(11.))
                            .child(
                                Editor::new(editor)
                                    .appearance(false)
                                    .bordered(false)
                                    .readonly(true)
                                    .h(relative(1.))
                                    .aria_label(t("Compose file")),
                            ),
                    )
                    .into_any_element()
            }
            _ => ui::loading(t("Loading…"), theme).into_any_element(),
        };
        let copy = path;
        let chips = picker.into_iter().flatten();
        ui::page(theme)
            .gap(px(8.))
            .child(
                ui::results_toolbar()
                    .gap_x(px(6.))
                    .children(chips)
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("compose-read-only")
                            .aria_label(t("Read only"))
                            .child(crate::icons::icon("lock", 14., theme.secondary))
                            .tooltip(|window, cx| {
                                controls::tooltip(t("Read only")).build(window, cx)
                            }),
                    )
                    .child(ui::icon_button(
                        "compose-path",
                        "copy",
                        t("Copy path"),
                        true,
                        theme,
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                        },
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(px(ui::PAGE))
                    .pb(px(8.))
                    .child(body),
            )
    }
}

#[cfg(test)]
mod tests {
    // Named: gpui's own `test` macro must not shadow the built-in one.
    use super::outline;

    #[test]
    fn finds_the_services_of_a_compose_file() {
        let text = "x-a: &a\n  b: 1\nservices:\n  # db\n  postgres:\n    image: x\n\n  \"api\":\n    <<: *a\nnetworks:\n  database: {}\n";
        assert_eq!(outline(text), [("postgres".into(), 4), ("api".into(), 7)]);
    }
}
