//! Volumes and Networks, and the selection they share with Images.

use super::{compose::*, render::*, *};
use crate::{
    network::ui::{self, Col},
    prefs::{Prefs, ui_text},
    ui as controls,
};
use rakit_core::theme::Theme;

pub(super) const CHECK: f32 = 28.;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Volume,
    Network,
}

#[derive(Clone)]
struct Item {
    /// What selecting and removing name it by.
    key: String,
    name: String,
    driver: String,
    users: Vec<String>,
    /// Size of a volume, subnet of a network.
    measure: String,
    created: Option<i64>,
    /// Part of Docker itself, so never selected or removed.
    builtin: bool,
    project: String,
}

/// An anonymous volume is named by 64 hex digits; 12 tell them apart.
fn short_name(name: &str) -> String {
    if name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
        name[..12].to_owned()
    } else {
        name.to_owned()
    }
}

/// How many containers use something, and which.
pub(super) fn used_by(users: &[String], theme: Theme) -> Div {
    match users.len() {
        0 => detail(t("Unused").into(), theme),
        count => div()
            .child(div().truncate().child(if count == 1 {
                t("1 container").to_owned()
            } else {
                tf("{0} containers", &[&count.to_string()])
            }))
            .child(detail(users.join(", "), theme)),
    }
}

/// A table head with a box that selects every row on screen.
pub(super) fn selectable_head(
    columns: &[(&'static str, Col, bool)],
    select_all: impl IntoElement,
    theme: Theme,
) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .border_b_1()
        .border_color(rgb(theme.line))
        .child(div().flex_none().w(px(CHECK)).pl(px(12.)).child(select_all))
        .child(
            ui::table_head(columns, theme)
                .flex_1()
                .min_w_0()
                .pl(px(8.))
                .pr(px(16.))
                .border_b_0(),
        )
}

impl DockerView {
    /// The count, Select all and Delete, shown while something is selected.
    pub(super) fn selection_actions(
        &self,
        mut toolbar: Div,
        visible: Vec<String>,
        removable: bool,
        remove: fn(&mut DockerView, &HashSet<String>, &mut Window, &mut Context<DockerView>),
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let idle = !self.busy();
        let every = visible.iter().all(|key| self.picked.contains(key));
        let count = visible.len().to_string();
        toolbar = toolbar
            .child(
                controls::chip(
                    "docker-picked",
                    format!(
                        "{}  ×",
                        tf("{0} selected", &[&self.picked.len().to_string()])
                    ),
                    true,
                    true,
                    theme,
                )
                .h(px(controls::CONTROL_HEIGHT))
                .on_click(cx.listener(|view, _, _, cx| {
                    view.picked.clear();
                    cx.notify();
                })),
            )
            .child(ui::text_button(
                "docker-select-all",
                None,
                tf("Select all {0}", &[&count]),
                !every,
                theme,
                cx.listener(move |view, _, _, cx| {
                    view.picked.extend(visible.iter().cloned());
                    cx.notify();
                }),
            ));
        toolbar.child(controls::outlined(
            ui::text_button(
                "docker-delete",
                Some("trash"),
                t("Delete"),
                idle && removable,
                Theme {
                    secondary: theme.error,
                    ..theme
                },
                cx.listener(move |view, _, window, cx| {
                    let picked = view.picked.clone();
                    remove(view, &picked, window, cx);
                }),
            ),
            theme,
        ))
    }

    pub(super) fn toggle_picked(&mut self, keys: &[String], cx: &mut Context<Self>) {
        if keys.iter().all(|key| self.picked.contains(key)) {
            for key in keys {
                self.picked.remove(key);
            }
        } else {
            self.picked.extend(keys.iter().cloned());
        }
        cx.notify();
    }

    fn items(&self, kind: Kind) -> Vec<Item> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let users = |uses: &dyn Fn(&Container) -> bool| {
            data.containers
                .iter()
                .filter(|c| uses(c))
                .map(|c| c.name.clone())
                .collect()
        };
        match kind {
            Kind::Volume => data
                .volumes
                .iter()
                .map(|volume| Item {
                    key: volume.name.clone(),
                    name: short_name(&volume.name),
                    driver: volume.driver.clone(),
                    users: users(&|c| c.mounts.iter().any(|m| m.volume && m.source == volume.name)),
                    measure: data
                        .volume_sizes
                        .get(&volume.name)
                        .cloned()
                        .unwrap_or_default(),
                    created: volume.created,
                    builtin: false,
                    project: volume.project.clone(),
                })
                .collect(),
            Kind::Network => data
                .networks
                .iter()
                .map(|network| Item {
                    key: network.id.clone(),
                    name: network.name.clone(),
                    driver: network.driver.clone(),
                    users: users(&|c| c.networks.contains(&network.name)),
                    measure: network.subnet.clone(),
                    created: network.created,
                    builtin: network.builtin(),
                    project: network.project.clone(),
                })
                .collect(),
        }
    }

    /// Removes the unused ones among `keys`.
    fn remove_resources(
        &mut self,
        kind: Kind,
        keys: &HashSet<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unused: Vec<Item> = self
            .items(kind)
            .into_iter()
            .filter(|item| !item.builtin && item.users.is_empty() && keys.contains(&item.key))
            .collect();
        let title = match (unused.as_slice(), kind) {
            ([], _) => return,
            ([one], _) => tf("{0} {1}?", &[t("Remove"), &one.name]),
            (many, Kind::Volume) => tf("Remove {0} volumes?", &[&many.len().to_string()]),
            (many, Kind::Network) => tf("Remove {0} networks?", &[&many.len().to_string()]),
        };
        let keys = unused.into_iter().map(|item| item.key).collect();
        let action = match kind {
            Kind::Volume => Action::RemoveVolumes(keys),
            Kind::Network => Action::RemoveNetworks(keys),
        };
        self.request(action, title, "Remove", window, cx);
    }

    pub(super) fn resources(
        &mut self,
        kind: Kind,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (search, glyph, empty, list): (_, _, _, &'static str) = match kind {
            Kind::Volume => (
                "Search volumes",
                "docker-volume",
                "No volumes yet",
                "docker-volumes",
            ),
            Kind::Network => (
                "Search networks",
                "docker-network",
                "No networks",
                "docker-networks",
            ),
        };
        let columns: [(&'static str, Col, bool); 6] = [
            ("Name", Col::Flex(1.), false),
            ("Driver", Col::Fixed(64.), false),
            ("Used by", Col::Fixed(96.), false),
            match kind {
                Kind::Volume => ("Size", Col::Fixed(76.), true),
                Kind::Network => ("Subnet", Col::Fixed(116.), false),
            },
            ("Created", Col::Fixed(56.), true),
            ("Actions", Col::Fixed(52.), true),
        ];
        let toolbar = self.search_toolbar(search, theme, window, cx).gap_x(px(8.));
        let query = self.query(cx);
        let items = self.items(kind);
        let all = items.len();
        let mut items: Vec<Item> = items
            .into_iter()
            .filter(|item| {
                query.is_empty()
                    || [&item.name, &item.key, &item.project, &item.measure]
                        .iter()
                        .any(|field| field.to_lowercase().contains(&query))
            })
            .collect();
        // Unused first, with Docker's own networks after the removable ones.
        items.sort_by_key(|item| (!item.users.is_empty(), item.builtin));
        let visible: Vec<String> = items
            .iter()
            .filter(|item| !item.builtin)
            .map(|item| item.key.clone())
            .collect();
        let toolbar = if self.picked.is_empty() {
            toolbar.child(filter_pill("resource-all", ("All", all), None, true, theme))
        } else {
            let removable = self.items(kind).iter().any(|item| {
                !item.builtin && item.users.is_empty() && self.picked.contains(&item.key)
            });
            let remove = match kind {
                Kind::Volume => |view: &mut DockerView,
                                 keys: &HashSet<String>,
                                 window: &mut Window,
                                 cx: &mut Context<DockerView>| {
                    view.remove_resources(Kind::Volume, keys, window, cx)
                },
                Kind::Network => |view: &mut DockerView,
                                  keys: &HashSet<String>,
                                  window: &mut Window,
                                  cx: &mut Context<DockerView>| {
                    view.remove_resources(Kind::Network, keys, window, cx)
                },
            };
            self.selection_actions(toolbar, visible.clone(), removable, remove, theme, cx)
        };

        let all_picked = !visible.is_empty() && visible.iter().all(|k| self.picked.contains(k));
        let head = selectable_head(
            &columns,
            controls::select_box("resource-head", t("Select all"), all_picked, theme)
                .on_click(cx.listener(move |view, _, _, cx| view.toggle_picked(&visible, cx))),
            theme,
        );
        let body = if items.is_empty() {
            let content = if all == 0 && self.refresh.is_some() {
                ui::loading(t("Loading…"), theme)
            } else {
                ui::empty(
                    glyph,
                    t(if all == 0 { empty } else { "No matches" }),
                    None,
                    theme,
                )
            };
            div().flex_1().min_h_0().child(content).into_any_element()
        } else {
            let weak = cx.entity().downgrade();
            let picked = self.picked.clone();
            let idle = !self.busy();
            let now = docker::now();
            let font: SharedString = Prefs::get(cx).terminal_font(cx).into();
            let arriving = self.arriving();
            uniform_list(list, items.len(), move |range, _, _| {
                range
                    .map(|index| {
                        let item = &items[index];
                        let row = resource_row(
                            index,
                            item,
                            (kind, glyph, &columns),
                            (picked.contains(&item.key), idle, now),
                            font.clone(),
                            weak.clone(),
                            theme,
                        );
                        arrive(row, arriving, index)
                    })
                    .collect()
            })
            .size_full()
            .into_any_element()
        };
        ui::page(theme).child(toolbar).child(
            ui::table(head, body, theme)
                .bg(rgb(theme.surface))
                .border_0()
                .rounded_none(),
        )
    }
}

fn resource_row(
    index: usize,
    item: &Item,
    (kind, glyph, columns): (Kind, &'static str, &[(&'static str, Col, bool); 6]),
    (picked, idle, now): (bool, bool, i64),
    font: SharedString,
    weak: WeakEntity<DockerView>,
    theme: Theme,
) -> Stateful<Div> {
    let removable = item.users.is_empty();
    let (check, toggle, remove) = (weak.clone(), weak.clone(), weak);
    let (check_key, toggle_key, remove_key) =
        (item.key.clone(), item.key.clone(), item.key.clone());
    let builtin = item.builtin;
    let age = item.created.map_or_else(String::new, |created| {
        let full = duration((now - created).max(0));
        full.split(' ').next().unwrap_or_default().to_owned()
    });
    let measure = if item.measure.is_empty() {
        "—".to_owned()
    } else {
        item.measure.clone()
    };
    ui::resource_row(("resource", index), theme)
        .debug_selector(move || format!("docker-resource-{index}"))
        .h(px(52.))
        .px(px(0.))
        .when(picked, |row| row.bg(rgb(theme.accent_soft)))
        .child(
            div()
                .id(("resource-check-area", index))
                .flex_none()
                .w(px(CHECK + 8.))
                .pl(px(12.))
                // The row also toggles, so the click must stop here.
                .on_click(|_, _, cx| cx.stop_propagation())
                .when(!builtin, |area| {
                    area.child(
                        controls::select_box(
                            ("resource-check", index),
                            item.name.clone(),
                            picked,
                            theme,
                        )
                        .on_click(move |_, _, cx| {
                            let _ = check.update(cx, |view, cx| {
                                view.toggle_picked(std::slice::from_ref(&check_key), cx)
                            });
                        }),
                    )
                }),
        )
        .child(
            ui::cell(columns[0].1)
                .flex()
                .items_center()
                .gap(px(10.))
                .child(tile(glyph, theme.secondary, theme))
                .child(primary(item.name.clone(), theme).flex_1().min_w_0()),
        )
        .child(ui::cell(columns[1].1).child(item.driver.clone()))
        .child(ui::cell(columns[2].1).child(used_by(&item.users, theme)))
        .child(
            ui::cell(columns[3].1)
                .when(columns[3].2, |cell| cell.text_right())
                .when(kind == Kind::Network, |cell| {
                    cell.font_family(font).text_size(ui_text(11.))
                })
                .child(measure),
        )
        .child(
            ui::cell(columns[4].1)
                .text_right()
                .text_size(ui_text(11.))
                .child(age),
        )
        .child(
            ui::cell(columns[5].1)
                .pr(px(0.))
                .flex()
                .justify_end()
                .when(!builtin, |cell| {
                    cell.child(controls::outlined(
                        ui::icon_button(
                            ("resource-remove", index),
                            "trash",
                            t(if removable {
                                "Remove"
                            } else {
                                "In use or built in"
                            }),
                            idle && removable,
                            Theme {
                                secondary: theme.error,
                                ..theme
                            },
                            move |_, window, cx| {
                                cx.stop_propagation();
                                let _ = remove.update(cx, |view, cx| {
                                    let one = HashSet::from([remove_key.clone()]);
                                    view.remove_resources(kind, &one, window, cx)
                                });
                            },
                        ),
                        theme,
                    ))
                }),
        )
        .when(!builtin, |row| {
            row.cursor_pointer().on_click(move |_, _, cx| {
                let _ = toggle.update(cx, |view, cx| {
                    view.toggle_picked(std::slice::from_ref(&toggle_key), cx)
                });
            })
        })
}
