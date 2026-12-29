//! A project's services as a graph: what starts first is on the left, and a line
//! runs from each service to the ones that need it.

use super::{containers::*, render::*, *};
use crate::motion::timing;
use crate::{network::ui, ui as controls};
use gpui::{PathBuilder, canvas};
use rakit_core::theme::Theme;
use std::collections::HashMap;

const WIDTH: f32 = 204.;
const HEIGHT: f32 = 58.;
const ACROSS: f32 = 64.;
const DOWN: f32 = 10.;
/// Room above the first cards for the column headings.
const HEAD: f32 = 22.;

pub(super) struct Node {
    pub name: String,
    pub needs: Vec<String>,
    pub column: usize,
    pub x: f32,
    pub y: f32,
}

/// Places every service one column after the furthest one it needs.
pub(super) fn layout(mut services: Vec<(String, Vec<String>)>) -> Vec<Node> {
    services.sort();
    services.dedup_by(|a, b| a.0 == b.0);
    let names: HashSet<String> = services.iter().map(|s| s.0.clone()).collect();
    for (name, needs) in &mut services {
        needs.retain(|need| need != name && names.contains(need));
    }
    // Relaxing at most once per service also ends on a cycle.
    let mut columns: HashMap<String, usize> = HashMap::new();
    for _ in 0..services.len() {
        for (name, needs) in &services {
            let column = needs
                .iter()
                .map(|need| columns.get(need).copied().unwrap_or(0) + 1)
                .max()
                .unwrap_or(0)
                .min(services.len() - 1);
            columns.insert(name.clone(), column);
        }
    }
    let needed: HashSet<&String> = services.iter().flat_map(|s| &s.1).collect();
    let last = columns.values().copied().max().unwrap_or(0);
    let mut placed: Vec<Vec<(String, Vec<String>)>> = vec![Vec::new(); last + 1];
    for service in &services {
        placed[columns[&service.0]].push(service.clone());
    }
    let mut rows: HashMap<String, f32> = HashMap::new();
    for (index, column) in placed.iter_mut().enumerate() {
        column.sort_by(|a, b| {
            let weight = |(name, needs): &(String, Vec<String>)| {
                if index == 0 {
                    // Services nothing needs sit below the ones that start a chain.
                    f32::from(!needed.contains(name))
                } else {
                    needs.iter().filter_map(|need| rows.get(need)).sum::<f32>()
                        / needs.len().max(1) as f32
                }
            };
            weight(a).total_cmp(&weight(b)).then_with(|| a.0.cmp(&b.0))
        });
        for (row, (name, _)) in column.iter().enumerate() {
            rows.insert(name.clone(), row as f32);
        }
    }
    placed
        .into_iter()
        .enumerate()
        .flat_map(|(column, services)| {
            services
                .into_iter()
                .enumerate()
                .map(move |(row, (name, needs))| Node {
                    name,
                    needs,
                    column,
                    x: column as f32 * (WIDTH + ACROSS),
                    y: HEAD + row as f32 * (HEIGHT + DOWN),
                })
        })
        .collect()
}

impl DockerView {
    pub(super) fn structure(
        &mut self,
        members: &[Container],
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let search = Self::input(&mut self.page.find, "Find a service…", window, cx);
        let query = search.read(cx).value().trim().to_lowercase();
        let nodes = layout(
            members
                .iter()
                .map(|c| (c.service.clone(), c.depends_on.clone()))
                .collect(),
        );
        let count = nodes.len();
        let width = nodes.iter().map(|n| n.x + WIDTH).fold(0., f32::max);
        let height = nodes.iter().map(|n| n.y + HEIGHT).fold(0., f32::max);
        let hovered = self.page.hover.clone();
        // What a card under the pointer is connected to.
        let related: Option<HashSet<String>> = hovered.as_ref().map(|hovered| {
            nodes
                .iter()
                .filter(|node| &node.name == hovered || node.needs.contains(hovered))
                .map(|node| node.name.clone())
                .chain(
                    nodes
                        .iter()
                        .filter(|node| &node.name == hovered)
                        .flat_map(|node| node.needs.clone()),
                )
                .collect()
        });
        let edges: Vec<(Point<Pixels>, Point<Pixels>, bool)> = nodes
            .iter()
            .flat_map(|node| {
                node.needs.iter().filter_map(|need| {
                    let from = nodes.iter().find(|n| &n.name == need)?;
                    let lit = hovered
                        .as_ref()
                        .is_some_and(|h| h == need || h == &node.name);
                    Some((
                        point(px(from.x + WIDTH), px(from.y + HEIGHT / 2.)),
                        point(px(node.x), px(node.y + HEIGHT / 2.)),
                        lit,
                    ))
                })
            })
            .collect();
        let connected = !edges.is_empty();
        let lines = canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                // Lit lines are painted last, over the others.
                for lit in [false, true] {
                    let color = rgb(if lit {
                        theme.accent
                    } else {
                        theme.control_border
                    });
                    for &(from, to, _) in edges.iter().filter(|edge| edge.2 == lit) {
                        let (from, to) = (bounds.origin + from, bounds.origin + to);
                        let bend = point(px(ACROSS / 2.), px(0.));
                        let mut line = PathBuilder::stroke(px(if lit { 2. } else { 1.5 }));
                        line.move_to(from);
                        line.cubic_bezier_to(to, from + bend, to - bend);
                        if let Ok(path) = line.build() {
                            window.paint_path(path, color);
                        }
                        let mut head = PathBuilder::fill();
                        head.move_to(to);
                        head.line_to(to + point(px(-7.), px(-4.)));
                        head.line_to(to + point(px(-7.), px(4.)));
                        head.close();
                        if let Ok(path) = head.build() {
                            window.paint_path(path, color);
                        }
                    }
                }
            },
        )
        .absolute()
        .size_full();

        let mut graph = div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .child(lines);
        if connected {
            let columns = nodes.iter().map(|n| n.column).max().unwrap_or(0);
            for column in 0..=columns {
                let label = match column {
                    0 => t("Starts first"),
                    _ => t("Then"),
                };
                graph = graph.child(
                    detail(label.into(), theme)
                        .absolute()
                        .left(px(column as f32 * (WIDTH + ACROSS)))
                        .top_0(),
                );
            }
        }
        for (ordinal, node) in nodes.iter().enumerate() {
            let Some(c) = members.iter().find(|c| c.service == node.name) else {
                continue;
            };
            let replicas = members.iter().filter(|c| c.service == node.name).count();
            let (label, _, color) = state_label(c, theme);
            let found = query.is_empty() || node.name.to_lowercase().contains(&query);
            let dimmed = !found
                || related
                    .as_ref()
                    .is_some_and(|related| !related.contains(&node.name));
            let marked = (!query.is_empty() && found) || hovered.as_ref() == Some(&node.name);
            let (id, name) = (c.id.clone(), node.name.clone());
            let ports = published(c)
                .into_iter()
                .filter_map(|port| port.host.as_ref().map(|(_, host)| format!(":{host}")))
                .collect::<Vec<_>>()
                .join(" ");
            let card = div()
                .id(("structure", ordinal))
                .debug_selector(move || format!("docker-node-{ordinal}"))
                .absolute()
                .left(px(node.x))
                .top(px(node.y))
                .w(px(WIDTH))
                .h(px(HEIGHT))
                .px(px(10.))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(2.))
                .rounded(px(controls::CARD_RADIUS))
                .border_1()
                .border_color(rgb(if marked { theme.accent } else { theme.line }))
                .bg(rgb(theme.panel))
                .when(dimmed, |card| card.opacity(0.4))
                .tab_index(0)
                .cursor_pointer()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(dot(color))
                        .child(primary(node.name.clone(), theme).flex_1().min_w_0())
                        .when(replicas > 1, |row| {
                            row.child(detail(format!("×{replicas}"), theme))
                        })
                        .child(detail(t(label).into(), theme).flex_none()),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(
                            detail(image_name(&c.image).to_owned(), theme)
                                .flex_1()
                                .min_w_0(),
                        )
                        .child(detail(ports, theme).flex_none()),
                )
                .on_hover(cx.listener(move |view, over: &bool, _, cx| {
                    let next = over.then(|| name.clone());
                    // Leaving one card must not clear the next one's highlight.
                    if *over || view.page.hover.as_ref() == Some(&name) {
                        view.page.hover = next;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |view, _, window, cx| {
                    // The pointer is not over the card when the diagram returns.
                    view.page.hover = None;
                    view.open_container(id.clone(), window, cx)
                }));
            let top = node.y;
            graph = graph.child(match self.arriving() {
                // Cards are placed absolutely, so their own entrance moves `top`.
                Some(turn) => {
                    let shown = if dimmed { 0.4 } else { 1. };
                    card.with_animation(
                        ("docker-card", turn * 10_000 + ordinal),
                        timing(220 + 30 * ordinal.min(8) as u64),
                        move |card, delta| {
                            card.top(px(top + 10. * (1. - delta)))
                                .opacity(shown * delta)
                        },
                    )
                    .into_any_element()
                }
                None => card.into_any_element(),
            });
        }

        let mut networks: Vec<&str> = members
            .iter()
            .flat_map(|c| c.networks.iter().map(String::as_str))
            .collect();
        networks.sort_unstable();
        networks.dedup();

        ui::page(theme)
            .gap(px(8.))
            .child(
                ui::results_toolbar()
                    .child(
                        ui::search_box(&search, "Find a service", theme, window, cx)
                            .w(px(220.))
                            .flex_none(),
                    )
                    .child(detail(tf("{0} services", &[&count.to_string()]), theme)),
            )
            .child(
                surface_card(theme)
                    .flex_1()
                    .min_h_0()
                    .mx(px(ui::PAGE))
                    .p(px(0.))
                    .child(
                        div()
                            .id("docker-structure")
                            .size_full()
                            .overflow_scroll()
                            .flex()
                            .items_start()
                            .child(div().flex_none().p(px(14.)).child(graph)),
                    ),
            )
            .child(
                ui::results_toolbar()
                    .pb(px(4.))
                    .child(
                        detail(tf("Networks: {0}", &[&networks.join(", ")]), theme)
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(detail(
                        t(if connected {
                            "Lines point at the service that needs the other."
                        } else {
                            "No service depends on another."
                        })
                        .into(),
                        theme,
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    // Named: gpui's own `test` macro must not shadow the built-in one.
    use super::layout;

    #[test]
    fn places_services_after_what_they_need() {
        let service = |name: &str, needs: &[&str]| {
            (
                name.to_owned(),
                needs.iter().map(|n| (*n).to_owned()).collect(),
            )
        };
        let nodes = layout(vec![
            service("api", &["migrate", "gone"]),
            service("web", &[]),
            service("db", &[]),
            service("migrate", &["db"]),
            service("a", &["b"]),
            service("b", &["a"]),
        ]);
        let column = |name: &str| nodes.iter().find(|n| n.name == name).unwrap().column;
        assert_eq!(
            (
                column("db"),
                column("migrate"),
                column("api"),
                column("web")
            ),
            (0, 1, 2, 0)
        );
        // A cycle ends, and a chain's start sits above a service on its own.
        let y = |name: &str| nodes.iter().find(|n| n.name == name).unwrap().y;
        assert!(y("db") < y("web"));
        assert_eq!(nodes.len(), 6);
    }
}
