use gpui::{prelude::*, *};
use gpui_kit::component::input::{Textarea, TextareaState};
use rakit_terminal::explorer::{self, Directory, Preview};
use std::path::Path;

enum Load {
    Folder(String),
    File(String),
}

enum Loaded {
    Folder(Directory),
    File(Preview),
}

pub struct Explorer {
    root: Option<String>,
    folder: Option<String>,
    directory: Option<Directory>,
    preview: Entity<TextareaState>,
    preview_name: Option<String>,
    preview_truncated: bool,
    running: bool,
    queued: Option<Load>,
    error: Option<String>,
}

impl Explorer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            root: None,
            folder: None,
            directory: None,
            preview: cx.new(|cx| TextareaState::new(window, cx)),
            preview_name: None,
            preview_truncated: false,
            running: false,
            queued: None,
            error: None,
        }
    }

    pub fn set_root(&mut self, root: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.root == root {
            return;
        }
        self.root = root.clone();
        self.folder = root.clone();
        self.directory = None;
        self.preview_name = None;
        self.error = None;
        self.queued = None;
        self.preview
            .update(cx, |editor, cx| editor.set_value("", window, cx));
        if let Some(path) = root {
            self.load(Load::Folder(path), window, cx);
        }
        cx.notify();
    }

    fn load(&mut self, request: Load, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.running {
            self.queued = Some(request);
            return;
        }
        self.running = true;
        self.error = None;
        let job_root = root.clone();
        let path = match &request {
            Load::Folder(path) | Load::File(path) => path.clone(),
        };
        let job = cx.background_spawn(async move {
            match request {
                Load::Folder(path) => explorer::list(&job_root, &path).map(Loaded::Folder),
                Load::File(path) => explorer::preview(&job_root, &path).map(Loaded::File),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |explorer, window, cx| {
                explorer.running = false;
                if let Some(next) = explorer.queued.take() {
                    explorer.load(next, window, cx);
                } else if explorer.root.as_deref() == Some(&root) {
                    match result {
                        Ok(Loaded::Folder(directory)) => {
                            explorer.folder = Some(path);
                            explorer.directory = Some(directory);
                            explorer.preview_name = None;
                            explorer
                                .preview
                                .update(cx, |editor, cx| editor.set_value("", window, cx));
                        }
                        Ok(Loaded::File(preview)) => {
                            explorer.preview_name = Path::new(&path)
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned());
                            explorer.preview_truncated = preview.truncated;
                            explorer.preview.update(cx, |editor, cx| {
                                editor.set_value(preview.text, window, cx)
                            });
                        }
                        Err(error) => explorer.error = Some(error),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Explorer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let parent = self.folder.as_deref().and_then(|folder| {
            let folder = Path::new(folder);
            let root = Path::new(self.root.as_deref()?);
            (folder != root)
                .then(|| folder.parent())
                .flatten()
                .filter(|parent| parent.starts_with(root))
                .and_then(Path::to_str)
                .map(str::to_owned)
        });
        let rows = self
            .directory
            .iter()
            .flat_map(|directory| directory.entries.iter())
            .enumerate()
            .filter(|(_, entry)| !entry.name.starts_with('.'))
            .map(|(index, entry)| {
                let entry = entry.clone();
                div()
                    .id(("entry", index))
                    .px(px(7.))
                    .h(px(25.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(5.))
                    .text_size(px(12.))
                    .when(!entry.symlink, |row| {
                        row.cursor_pointer().hover(|row| row.bg(rgb(0x303d50)))
                    })
                    .child(if entry.symlink {
                        "↗"
                    } else if entry.is_dir {
                        "▸"
                    } else {
                        "·"
                    })
                    .child(div().min_w_0().truncate().child(entry.name))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !entry.symlink {
                            let request = if entry.is_dir {
                                Load::Folder(entry.path.clone())
                            } else {
                                Load::File(entry.path.clone())
                            };
                            this.load(request, window, cx);
                        }
                    }))
            });
        let status = self.error.as_deref().or_else(|| {
            if self.running {
                Some("Loading…")
            } else if self.root.is_none() {
                Some("Waiting for the shell directory.")
            } else if self
                .directory
                .as_ref()
                .is_some_and(|directory| directory.limited)
            {
                Some("Showing a partial folder listing.")
            } else {
                None
            }
        });
        div()
            .w(px(244.))
            .flex_none()
            .min_h_0()
            .p(px(3.))
            .text_color(rgb(0xdce2ea))
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .p(px(7.))
                    .rounded(px(10.))
                    .bg(rgb(0x171b23))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .flex_1()
                                    .truncate()
                                    .child("Explorer"),
                            )
                            .children(parent.map(|path| {
                                div()
                                    .id("parent-folder")
                                    .cursor_pointer()
                                    .px(px(4.))
                                    .child("Up")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.load(Load::Folder(path.clone()), window, cx)
                                    }))
                            })),
                    )
                    .children(self.folder.clone().map(|path| {
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(rgb(0xb4bdcb))
                            .child(path)
                    }))
                    .child(
                        div()
                            .id("folder-entries")
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .overflow_y_scroll()
                            .children(rows),
                    )
                    .children(self.preview_name.clone().map(|name| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .flex_none()
                            .child(div().text_size(px(12.)).truncate().child(name))
                            .child(
                                Textarea::new(&self.preview)
                                    .readonly(true)
                                    .h(px(146.))
                                    .aria_label("File preview"),
                            )
                            .when(self.preview_truncated, |preview| {
                                preview.child(div().text_xs().child("Preview truncated."))
                            })
                    }))
                    .children(status.map(|status| {
                        div()
                            .text_xs()
                            .text_color(rgb(0xb4bdcb))
                            .child(status.to_owned())
                    })),
            )
    }
}
