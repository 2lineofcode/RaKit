//! Images: selection, repositories with several tags, and per-image actions.

use super::{compose::*, render::*, resources::*, *};
use crate::{
    network::ui::{self, Col},
    prefs::ui_text,
    ui as controls,
};
use rakit_core::{docker::Image, theme::Theme};

const FILTER_LABELS: [&str; 3] = ["All", "In use", "Unused"];
const COLUMNS: [(&str, Col, bool); 6] = [
    ("Repository", Col::Flex(1.), false),
    ("Tag", Col::Fixed(88.), false),
    ("Used by", Col::Fixed(96.), false),
    ("Size", Col::Fixed(76.), true),
    ("Created", Col::Fixed(56.), true),
    ("Actions", Col::Fixed(100.), true),
];

#[derive(Clone)]
struct Item {
    image: Image,
    users: Vec<String>,
}

enum Row {
    Repository {
        name: String,
        count: usize,
        used: usize,
        bytes: f64,
        folded: bool,
    },
    Image {
        item: Item,
        /// Whether it closes its repository's branch; `None` when it stands alone.
        last: Option<bool>,
    },
}

/// The daemon's `13.1MB`, in bytes.
fn bytes(size: &str) -> f64 {
    let at = size
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(size.len());
    let unit = match &size[at..] {
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => 1.,
    };
    size[..at].parse::<f64>().map_or(0., |value| value * unit)
}

fn size(bytes: f64) -> String {
    ui::localized(if bytes >= 1e9 {
        format!("{:.2} GB", bytes / 1e9)
    } else {
        format!("{:.1} MB", bytes / 1e6)
    })
}

/// `22 hours ago` as `22h`, so the column stays narrow.
fn age(since: &str) -> String {
    let mut words = since.split_whitespace();
    let (first, second) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let (count, unit) = match first {
        "About" => ("1", words.next().unwrap_or("")),
        _ if first.parse::<u32>().is_ok() => (first, second),
        _ => return since.to_owned(),
    };
    let short = match unit.trim_end_matches('s') {
        "second" => "s",
        "minute" => "m",
        "hour" => "h",
        "day" => "d",
        "week" => "w",
        "month" => "mo",
        "year" => "y",
        _ => return since.to_owned(),
    };
    format!("{count}{short}")
}

fn name(image: &Image) -> String {
    if image.repository == "<none>" {
        t("Untagged").to_owned()
    } else {
        image.repository.clone()
    }
}

impl DockerView {
    fn image_items(&self) -> Vec<Item> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        data.images
            .iter()
            .map(|image| Item {
                users: data
                    .containers
                    .iter()
                    .filter(|c| c.image_id == image.id)
                    .map(|c| c.name.clone())
                    .collect(),
                image: image.clone(),
            })
            .collect()
    }

    /// Removes the unused ones among `references`; the daemon keeps the rest anyway.
    fn remove_images(
        &mut self,
        references: &HashSet<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unused: Vec<String> = self
            .image_items()
            .into_iter()
            .filter(|item| item.users.is_empty())
            .map(|item| item.image.reference())
            .filter(|reference| references.contains(reference))
            .collect();
        let title = match unused.as_slice() {
            [] => return,
            [one] => tf("{0} {1}?", &[t("Remove"), one]),
            many => tf("Remove {0} images?", &[&many.len().to_string()]),
        };
        self.request(Action::RemoveImages(unused), title, "Remove", window, cx);
    }

    pub(super) fn images(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut toolbar = self
            .search_toolbar("Search images", theme, window, cx)
            .gap_x(px(8.));
        let query = self.query(cx);
        let items = self.image_items();
        let mut seen = HashSet::new();
        let total: f64 = items
            .iter()
            .filter(|item| seen.insert(item.image.id.as_str()))
            .map(|item| bytes(&item.image.size))
            .sum();
        let all = items.len();
        let in_use = items.iter().filter(|item| !item.users.is_empty()).count();
        let filter = self.image_filter;
        let items: Vec<Item> = items
            .into_iter()
            .filter(|item| match filter {
                1 => !item.users.is_empty(),
                2 => item.users.is_empty(),
                _ => true,
            })
            .filter(|item| {
                query.is_empty()
                    || [&item.image.repository, &item.image.tag, &item.image.id]
                        .iter()
                        .any(|field| field.to_lowercase().contains(&query))
            })
            .collect();
        let visible: Vec<String> = items.iter().map(|item| item.image.reference()).collect();
        let idle = !self.busy();
        let pulling = self.pull.is_some();

        toolbar = toolbar.child(detail(size(total), theme));
        // A selection takes the place of the filters, as its actions need the room.
        if self.picked.is_empty() {
            for (index, (count, color)) in [
                (all, theme.accent),
                (in_use, theme.success),
                (all - in_use, theme.muted),
            ]
            .into_iter()
            .enumerate()
            {
                toolbar = toolbar.child(
                    filter_pill(
                        ("image-state", index),
                        (FILTER_LABELS[index], count),
                        (index != 0).then_some(color),
                        filter == index,
                        theme,
                    )
                    .debug_selector(move || format!("docker-image-filter-{index}"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.image_filter = index;
                        cx.notify();
                    })),
                );
            }
        } else {
            let removable = self
                .image_items()
                .iter()
                .any(|i| i.users.is_empty() && self.picked.contains(&i.image.reference()));
            toolbar = self.selection_actions(
                toolbar,
                visible.clone(),
                removable,
                Self::remove_images,
                theme,
                cx,
            );
        }
        let toggle_pull = cx.listener(|view: &mut Self, _: &ClickEvent, _, cx| {
            view.pull_open = !view.pull_open;
            cx.notify();
        });
        toolbar = toolbar.child(if self.picked.is_empty() {
            controls::primary_button("images-pull", t("Pull image"), theme)
                .h(px(controls::CONTROL_HEIGHT))
                .flex_row_reverse()
                .gap(px(8.))
                .child(crate::icons::icon(
                    "cloud-download",
                    16.,
                    theme.accent_contrast,
                ))
                .on_click(toggle_pull)
        } else {
            controls::outlined(
                ui::text_button(
                    "images-pull",
                    Some("cloud-download"),
                    t("Pull"),
                    true,
                    theme,
                    toggle_pull,
                ),
                theme,
            )
        });

        // The reference field stays while a pull runs, to cancel it from.
        let form = (self.pull_open || pulling).then(|| {
            let reference = Self::input(
                &mut self.reference,
                "Image to pull, e.g. nginx:latest",
                window,
                cx,
            );
            ui::results_toolbar().child(
                ui::form()
                    .w_full()
                    .child(
                        ui::input_box(&reference, "Image reference", pulling, theme, window, cx)
                            .flex_1(),
                    )
                    .child(ui::text_button(
                        "docker-pull",
                        Some(if pulling {
                            "docker-stop"
                        } else {
                            "cloud-download"
                        }),
                        t(if pulling { "Cancel" } else { "Pull" }),
                        true,
                        theme,
                        cx.listener(|view, _, window, cx| view.pull(window, cx)),
                    )),
            )
        });
        let progress = self
            .pull
            .as_ref()
            .map(|(_, progress, _)| progress.lock().unwrap().clone())
            .or_else(|| self.pull_status.clone())
            .filter(|line| !line.is_empty());

        // Unused first: wholly unused repositories, then partly used ones, then
        // the rest. Single images come before repositories with several tags.
        let mut repositories: Vec<(String, Vec<Item>)> = Vec::new();
        for item in items {
            let key = item.image.repository.clone();
            match repositories
                .iter_mut()
                .find(|r| r.0 == key && key != "<none>")
            {
                Some(repository) => repository.1.push(item),
                None => repositories.push((key, vec![item])),
            }
        }
        for (_, items) in &mut repositories {
            items.sort_by_key(|item| !item.users.is_empty());
        }
        repositories.sort_by_key(|(_, items)| {
            let used = items.iter().filter(|i| !i.users.is_empty()).count();
            let rank = match used {
                0 => 0,
                used if used < items.len() => 1,
                _ => 2,
            };
            (rank, items.len() > 1)
        });
        let mut rows = Vec::new();
        for (repository, items) in repositories {
            let count = items.len();
            if count > 1 {
                let folded = query.is_empty() && self.folded_repositories.contains(&repository);
                let mut seen = HashSet::new();
                rows.push(Row::Repository {
                    name: repository,
                    count,
                    used: items.iter().map(|i| i.users.len()).max().unwrap_or(0),
                    bytes: items
                        .iter()
                        .filter(|i| seen.insert(i.image.id.clone()))
                        .map(|i| bytes(&i.image.size))
                        .sum(),
                    folded,
                });
                if folded {
                    continue;
                }
            }
            rows.extend(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| Row::Image {
                        item,
                        last: (count > 1).then_some(index + 1 == count),
                    }),
            );
        }

        let all_picked = !visible.is_empty() && visible.iter().all(|r| self.picked.contains(r));
        let weak = cx.entity().downgrade();
        let head = selectable_head(
            &COLUMNS,
            controls::select_box("images-head", t("Select all"), all_picked, theme)
                .on_click(cx.listener(move |view, _, _, cx| view.toggle_picked(&visible, cx))),
            theme,
        );

        let body = if rows.is_empty() {
            let content = if all == 0 && self.refresh.is_some() {
                ui::loading(t("Loading…"), theme)
            } else {
                ui::empty(
                    "docker-layers",
                    t(if all == 0 {
                        "No images yet"
                    } else {
                        "No matches"
                    }),
                    None,
                    theme,
                )
            };
            div().flex_1().min_h_0().child(content).into_any_element()
        } else {
            let picked = self.picked.clone();
            let count = rows.len();
            let (arriving, unfolding) = (self.arriving(), self.unfolding());
            let turn = self.entered.2;
            uniform_list("docker-images", count, move |range, _, _| {
                range
                    .map(|index| {
                        let opened = matches!(&rows[index], Row::Image { item, last: Some(_) }
                            if Some(&item.image.repository) == unfolding.as_ref());
                        let enter = arriving.or(opened.then_some(turn));
                        let row = match &rows[index] {
                            Row::Repository {
                                name,
                                count,
                                used,
                                bytes,
                                folded,
                            } => repository_row(
                                index,
                                name,
                                (*count, *used, *bytes, *folded),
                                weak.clone(),
                                theme,
                            ),
                            Row::Image { item, last } => image_row(
                                index,
                                item,
                                *last,
                                (picked.contains(&item.image.reference()), idle, pulling),
                                weak.clone(),
                                theme,
                            ),
                        };
                        arrive(row, enter, index)
                    })
                    .collect()
            })
            .size_full()
            .into_any_element()
        };
        ui::page(theme)
            .child(toolbar)
            .children(form)
            .child(
                ui::table(head, body, theme)
                    .bg(rgb(theme.surface))
                    .border_0()
                    .rounded_none(),
            )
            .children(progress.map(|line| ui::note(line, theme)))
    }
}

fn repository_row(
    index: usize,
    name: &str,
    (count, used, total, folded): (usize, usize, f64, bool),
    weak: WeakEntity<DockerView>,
    theme: Theme,
) -> Stateful<Div> {
    let key = name.to_owned();
    ui::resource_row(("image-repository", index), theme)
        .h(px(58.))
        .px(px(0.))
        .tab_index(0)
        .cursor_pointer()
        .child(
            div()
                .flex_none()
                .w(px(CHECK + 8.))
                .pl(px(12.))
                .child(crate::icons::icon(
                    if folded {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    },
                    14.,
                    theme.secondary,
                )),
        )
        .child(
            ui::cell(COLUMNS[0].1)
                .flex()
                .items_center()
                .gap(px(10.))
                .child(tile("docker-layers", theme.secondary, theme))
                .child(primary(name.to_owned(), theme)),
        )
        .child(ui::cell(COLUMNS[1].1).child(detail(tf("{0} images", &[&count.to_string()]), theme)))
        .child(ui::cell(COLUMNS[2].1).child(detail(
            t(if used == 0 { "Unused" } else { "In use" }).into(),
            theme,
        )))
        .child(ui::cell(COLUMNS[3].1).text_right().child(size(total)))
        .child(ui::cell(COLUMNS[4].1))
        .child(ui::cell(COLUMNS[5].1))
        .on_click(move |_, _, cx| {
            let _ = weak.update(cx, |view, cx| {
                if view.folded_repositories.remove(&key) {
                    view.unfolded = Some((key.clone(), std::time::Instant::now()));
                } else {
                    view.folded_repositories.insert(key.clone());
                }
                cx.notify();
            });
        })
}

fn image_row(
    index: usize,
    item: &Item,
    last: Option<bool>,
    (picked, idle, pulling): (bool, bool, bool),
    weak: WeakEntity<DockerView>,
    theme: Theme,
) -> Stateful<Div> {
    let image = &item.image;
    let reference = image.reference();
    let short: String = image
        .id
        .trim_start_matches("sha256:")
        .chars()
        .take(12)
        .collect();
    let used = item.users.len();
    let tagged = image.repository != "<none>" && image.tag != "<none>";
    let (run, pull, remove, toggle, check) =
        (weak.clone(), weak.clone(), weak.clone(), weak.clone(), weak);
    let (run_ref, pull_ref, remove_ref, toggle_ref, check_ref) = (
        reference.clone(),
        reference.clone(),
        reference.clone(),
        reference.clone(),
        reference.clone(),
    );
    ui::resource_row(("image", index), theme)
        .debug_selector(move || format!("docker-image-{index}"))
        .h(px(58.))
        .px(px(0.))
        .tab_index(0)
        .cursor_pointer()
        .when(picked, |row| row.bg(rgb(theme.accent_soft)))
        .child(
            div()
                .id(("image-check-area", index))
                .flex_none()
                .w(px(CHECK + 8.))
                .pl(px(12.))
                // The row also toggles, so the click must stop here.
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    controls::select_box(("image-check", index), reference, picked, theme)
                        .on_click(move |_, _, cx| {
                            let _ = check.update(cx, |view, cx| {
                                view.toggle_picked(std::slice::from_ref(&check_ref), cx)
                            });
                        }),
                ),
        )
        .child(
            ui::cell(COLUMNS[0].1)
                .flex()
                .items_center()
                .gap(px(10.))
                .children(last.map(|last| branch(last, theme)))
                .child(tile("docker-layers", theme.secondary, theme))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(primary(
                            if last.is_some() {
                                short.clone()
                            } else {
                                name(image)
                            },
                            theme,
                        ))
                        .when(last.is_none(), |cell| cell.child(detail(short, theme))),
                ),
        )
        .child(
            ui::cell(COLUMNS[1].1).child(div().flex().child(ui::badge(
                image.tag.clone(),
                ui::Tone::Neutral,
                theme,
            ))),
        )
        .child(ui::cell(COLUMNS[2].1).child(used_by(&item.users, theme)))
        .child(
            ui::cell(COLUMNS[3].1)
                .text_right()
                .child(size(bytes(&image.size))),
        )
        .child(
            ui::cell(COLUMNS[4].1)
                .text_right()
                .text_size(ui_text(11.))
                .child(age(&image.created)),
        )
        .child(
            ui::cell(COLUMNS[5].1)
                .pr(px(0.))
                .flex()
                .justify_end()
                .gap(px(4.))
                .child(controls::outlined(
                    ui::icon_button(
                        ("image-run", index),
                        "docker-start",
                        t("Run"),
                        idle,
                        Theme {
                            secondary: theme.success,
                            ..theme
                        },
                        move |_, window, cx| {
                            cx.stop_propagation();
                            let _ = run.update(cx, |view, cx| {
                                view.request(
                                    Action::RunImage(run_ref.clone()),
                                    tf("{0} {1}?", &[t("Run"), &run_ref]),
                                    "Run",
                                    window,
                                    cx,
                                )
                            });
                        },
                    ),
                    theme,
                ))
                .child(controls::outlined(
                    ui::icon_button(
                        ("image-pull", index),
                        "cloud-download",
                        t("Pull"),
                        tagged && !pulling,
                        theme,
                        move |_, window, cx| {
                            cx.stop_propagation();
                            let _ = pull.update(cx, |view, cx| {
                                view.request_pull(pull_ref.clone(), window, cx)
                            });
                        },
                    ),
                    theme,
                ))
                .child(controls::outlined(
                    ui::icon_button(
                        ("image-remove", index),
                        "trash",
                        t(if used == 0 {
                            "Remove"
                        } else {
                            "In use or built in"
                        }),
                        idle && used == 0,
                        Theme {
                            secondary: theme.error,
                            ..theme
                        },
                        move |_, window, cx| {
                            cx.stop_propagation();
                            let _ = remove.update(cx, |view, cx| {
                                let one = HashSet::from([remove_ref.clone()]);
                                view.remove_images(&one, window, cx)
                            });
                        },
                    ),
                    theme,
                )),
        )
        .on_click(move |_, _, cx| {
            let _ = toggle.update(cx, |view, cx| {
                view.toggle_picked(std::slice::from_ref(&toggle_ref), cx)
            });
        })
}
