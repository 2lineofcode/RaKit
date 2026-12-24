//! Lanes of the commit graph, ported from RaKit's `commitGraph`.

use std::collections::HashMap;

#[derive(Debug, PartialEq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    /// Leaves from this commit's dot rather than passing by.
    pub parent: bool,
    pub color: usize,
}

#[derive(Debug, PartialEq)]
pub struct Row {
    pub lane: usize,
    pub color: usize,
    /// A child above reaches this commit.
    pub incoming: bool,
    pub width: usize,
    pub edges: Vec<Edge>,
}

/// `commits` are `(hash, parents)`, newest first.
pub fn rows(commits: &[(&str, &[String])]) -> Vec<Row> {
    let mut lanes: Vec<&str> = Vec::new();
    let mut colors: HashMap<&str, usize> = HashMap::new();
    let mut next = 0;
    let mut fresh = || {
        next += 1;
        next - 1
    };
    commits
        .iter()
        .map(|&(hash, parents)| {
            let found = lanes.iter().position(|lane| *lane == hash);
            let lane = found.unwrap_or_else(|| {
                lanes.push(hash);
                lanes.len() - 1
            });
            let color = *colors.entry(hash).or_insert_with(&mut fresh);
            let mut unique: Vec<&str> = Vec::new();
            for parent in parents {
                if !unique.contains(&parent.as_str()) {
                    unique.push(parent);
                }
            }
            for (index, parent) in unique.iter().enumerate() {
                colors
                    .entry(parent)
                    .or_insert_with(|| if index == 0 { color } else { fresh() });
            }
            let before = lanes.clone();
            lanes.remove(lane);
            for parent in unique.iter().rev() {
                if !lanes.contains(parent) {
                    lanes.insert(lane, parent);
                }
            }
            let at = |wanted: &str| lanes.iter().position(|lane| *lane == wanted).unwrap_or(0);
            let mut edges: Vec<Edge> = before
                .iter()
                .enumerate()
                .filter(|(_, other)| **other != hash)
                .map(|(from, other)| Edge {
                    from,
                    to: at(other),
                    parent: false,
                    color: colors[other],
                })
                .collect();
            edges.extend(unique.iter().enumerate().map(|(index, parent)| Edge {
                from: lane,
                to: at(parent),
                parent: true,
                color: if index == 0 { color } else { colors[parent] },
            }));
            Row {
                lane,
                color,
                incoming: found.is_some(),
                width: before.len().max(lanes.len()),
                edges,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::rows;

    #[test]
    fn a_merge_opens_a_second_lane_that_closes_again() {
        let parents = |list: &[&str]| list.iter().map(|p| (*p).to_owned()).collect::<Vec<_>>();
        let (merge, main, side, root) = (
            parents(&["main", "side"]),
            parents(&["root"]),
            parents(&["root"]),
            parents(&[]),
        );
        let graph = rows(&[
            ("merge", &merge),
            ("main", &main),
            ("side", &side),
            ("root", &root),
        ]);
        assert_eq!(graph[0].width, 2);
        assert_eq!((graph[2].lane, graph[2].incoming), (1, true));
        assert_eq!(graph[3].lane, 0);
        assert!(graph[3].edges.is_empty());
    }
}
