//! Card ordering and connectors from RaKit's diagramLayout.ts.

use rakit_core::database::sqlite::diagram::{Column, Diagram};
use std::collections::{HashMap, HashSet};

pub const WIDTH: f32 = 210.;
pub const HEADER: f32 = 30.;
pub const ROW: f32 = 20.;
pub const PADDING: f32 = 48.;
const GAP_X: f32 = 92.;
const GAP_Y: f32 = 52.;

pub type XY = (f32, f32);

pub fn clamp((x, y): XY) -> XY {
    let clamp = |v: f32| v.round().clamp(PADDING, 12000.);
    (clamp(x), clamp(y))
}

pub struct Card<'a> {
    pub name: &'a str,
    pub available: bool,
    pub columns: Vec<Label<'a>>,
    pub hidden: usize,
    pub expanded: bool,
    pub position: XY,
    pub height: f32,
}

pub struct Label<'a> {
    pub name: &'a str,
    pub column: Option<&'a Column>,
    pub foreign_key: bool,
}

pub enum Route {
    Lines(Vec<XY>),
    Curve(XY, XY, XY, XY),
}

pub struct Link<'a> {
    pub from: &'a str,
    pub to: &'a str,
    pub route: Route,
}

pub struct Layout<'a> {
    pub cards: Vec<Card<'a>>,
    pub links: Vec<Link<'a>>,
    pub size: XY,
}

pub fn build<'a>(
    data: &'a Diagram,
    focus: Option<&str>,
    expanded: Option<&str>,
    positions: &HashMap<String, XY>,
) -> Layout<'a> {
    let mut neighbors = HashMap::<&str, Vec<&str>>::new();
    let mut ports = HashMap::<&str, Vec<(&str, bool)>>::new();
    let mut add_port = |table, name, foreign| {
        let labels = ports.entry(table).or_default();
        if let Some((_, is_foreign)) = labels.iter_mut().find(|(label, _)| *label == name) {
            *is_foreign |= foreign;
        } else {
            labels.push((name, foreign));
        }
    };
    for key in &data.keys {
        let (from, to) = (key.from.name.as_str(), key.to.name.as_str());
        if from != to {
            for (name, neighbor) in [(from, to), (to, from)] {
                let connected = neighbors.entry(name).or_default();
                if !connected.contains(&neighbor) {
                    connected.push(neighbor);
                }
            }
        }
        for (source, target) in &key.columns {
            add_port(from, source, true);
            if let Some(target) = target {
                add_port(to, target, false);
            }
        }
    }
    let mut roots = data
        .tables
        .iter()
        .map(|table| table.id.name.as_str())
        .collect::<Vec<_>>();
    roots.sort_by_key(|name| {
        (
            Some(*name) != focus,
            std::cmp::Reverse(neighbors.get(name).map_or(0, Vec::len)),
        )
    });
    let tables = data
        .tables
        .iter()
        .map(|table| (table.id.name.as_str(), table))
        .collect::<HashMap<_, _>>();
    let mut visited = HashSet::new();
    let mut cards = Vec::with_capacity(roots.len());
    for root in roots {
        if !visited.insert(root) {
            continue;
        }
        let mut queue = std::collections::VecDeque::from([root]);
        while let Some(name) = queue.pop_front() {
            let table = tables[name];
            let ports = ports.get(name).map(Vec::as_slice).unwrap_or_default();
            let mut seen = HashSet::new();
            let mut columns = table
                .columns
                .iter()
                .filter(|column| column.primary_key)
                .map(|column| column.name.as_str())
                .chain(ports.iter().map(|&(name, _)| name))
                .chain(table.columns.iter().map(|column| column.name.as_str()))
                .filter(|name| seen.insert(*name))
                .map(|name| Label {
                    name,
                    column: table.columns.iter().find(|column| column.name == name),
                    foreign_key: ports.contains(&(name, true)),
                })
                .collect::<Vec<_>>();
            let expanded = Some(name) == expanded;
            let hidden = columns.len().saturating_sub(if expanded { 32 } else { 8 });
            columns.truncate(if expanded { 32 } else { 8 });
            cards.push(Card {
                name,
                available: table.available,
                height: HEADER + ROW * (columns.len() + usize::from(expanded || hidden > 0)) as f32,
                columns,
                hidden,
                expanded,
                position: (0., 0.),
            });
            for &neighbor in neighbors.get(name).into_iter().flatten() {
                if visited.insert(neighbor) {
                    queue.push_back(neighbor);
                }
            }
        }
    }
    let count = ((cards.len() as f32).sqrt().ceil() as usize).clamp(3, 10);
    let mut y = PADDING;
    let mut width = 2. * PADDING + cards.len().clamp(1, count) as f32 * (WIDTH + GAP_X) - GAP_X;
    for row in cards.chunks_mut(count) {
        for (index, card) in row.iter_mut().enumerate() {
            card.position = (PADDING + index as f32 * (WIDTH + GAP_X), y);
        }
        y += row.iter().map(|card| card.height).fold(0., f32::max) + GAP_Y;
    }
    let mut height = (y - GAP_Y + PADDING).max(120.);
    for card in &mut cards {
        if let Some(&(x, y)) = positions.get(card.name) {
            card.position = (x, y);
            width = width.max(x + WIDTH + PADDING);
            height = height.max(y + card.height + PADDING);
        }
    }
    let by_name = cards
        .iter()
        .map(|card| (card.name, card))
        .collect::<HashMap<_, _>>();
    let mut links = Vec::new();
    for (id, key) in data.keys.iter().enumerate() {
        let from = by_name[key.from.name.as_str()];
        let to = by_name[key.to.name.as_str()];
        for (source, target) in &key.columns {
            let sy = port(from, Some(source));
            let ty = port(to, target.as_deref());
            let (fx, fy) = from.position;
            let (tx, ty_card) = to.position;
            let offset = (id % 5) as f32;
            let right = tx >= fx;
            let (start, end, sign) = if right {
                (fx + WIDTH, tx - 3., 1.)
            } else {
                (fx, tx + WIDTH + 3., -1.)
            };
            let dx = (fx - tx).abs();
            let moved = positions.contains_key(from.name) || positions.contains_key(to.name);
            let curve = |start, middle, end| {
                Route::Curve((start, sy), (middle, sy), (middle, ty), (end, ty))
            };
            let route = if from.name == to.name {
                let edge = fx + WIDTH;
                let outer = edge + 22. + offset * 5.;
                let return_y = if sy == ty { ty - 9. } else { ty };
                Route::Lines(vec![
                    (edge, sy),
                    (outer, sy),
                    (outer, return_y),
                    (edge + 3., return_y),
                ])
            } else if moved && dx - WIDTH < GAP_X / 2. {
                let (start, end) = (fx + WIDTH, tx + WIDTH + 3.);
                let rail = start.max(end) + 18. + offset * 5.;
                curve(start, rail, end)
            } else if moved || (fy == ty_card && dx == WIDTH + GAP_X) {
                curve(start, (start + end) / 2. + offset * 4. - 8., end)
            } else {
                let margin = 18. + offset * 6.;
                let turn = start + sign * margin;
                let approach = end - sign * margin;
                let clear_y = fy.max(ty_card) - GAP_Y / 2. + offset * 4. - 8.;
                Route::Lines(vec![
                    (start, sy),
                    (turn, sy),
                    (turn, clear_y),
                    (approach, clear_y),
                    (approach, ty),
                    (end, ty),
                ])
            };
            links.push(Link {
                from: from.name,
                to: to.name,
                route,
            });
        }
    }
    Layout {
        cards,
        links,
        size: (width, height),
    }
}

fn port(card: &Card<'_>, name: Option<&str>) -> f32 {
    let offset = if let Some(index) = card
        .columns
        .iter()
        .position(|column| Some(column.name) == name)
    {
        HEADER + (index as f32 + 0.5) * ROW
    } else if card.hidden > 0 {
        card.height - ROW / 2.
    } else {
        HEADER / 2.
    };
    card.position.1 + offset
}

#[cfg(test)]
mod tests {
    use super::*;
    use rakit_core::database::sqlite::diagram::{ForeignKey, Table, TableId};

    #[test]
    fn orders_the_focus_and_routes_using_the_columns() {
        let id = |name: &str| TableId { name: name.into() };
        let table = |name: &str| Table {
            id: id(name),
            available: true,
            columns: vec![],
        };
        let data = Diagram {
            tables: vec![table("child"), table("parent"), table("unrelated")],
            keys: vec![ForeignKey {
                from: id("child"),
                to: id("parent"),
                columns: vec![("a".into(), Some("b".into()))],
            }],
            truncated: false,
        };
        let result = build(&data, Some("parent"), None, &HashMap::new());
        assert_eq!(result.cards[0].name, "parent");
        assert_eq!(result.cards[1].name, "child");
        assert!(result.cards[1].columns[0].foreign_key);
        let Route::Curve((x, y), _, _, (target, _)) = result.links[0].route else {
            panic!("expected row link")
        };
        assert_eq!(
            (x, y, target),
            (
                PADDING + WIDTH + GAP_X,
                PADDING + HEADER + ROW / 2.,
                PADDING + WIDTH + 3.
            )
        );
    }
}
