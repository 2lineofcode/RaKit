use rakit_network::system_monitor::Process;
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

pub(super) const GROUPS: [&str; 2] = ["Applications", "Background processes"];
pub(super) const COLUMNS: [&str; 6] = [
    "Process",
    "Memory",
    "CPU %",
    if cfg!(target_os = "linux") {
        "Est. CPU W"
    } else {
        "Energy Impact"
    },
    "PID",
    "Status",
];

#[derive(Clone, Copy)]
pub(super) enum Row {
    Group {
        group: usize,
        count: usize,
        open: bool,
    },
    Process {
        index: usize,
        depth: usize,
        branch: bool,
        open: bool,
    },
}

pub(super) struct Tree {
    pub rows: Vec<Row>,
    pub count: usize,
}

pub(super) fn build(
    processes: &[Process],
    query: &str,
    toggled: &HashSet<String>,
    pinned: &HashSet<String>,
    sort: (usize, bool),
) -> Tree {
    let by_pid: HashMap<_, _> = processes
        .iter()
        .enumerate()
        .map(|(i, p)| (p.pid, i))
        .collect();
    let parents: Vec<_> = processes
        .iter()
        .map(|p| {
            (!p.is_app)
                .then_some(p.parent_pid)
                .flatten()
                .and_then(|pid| by_pid.get(&pid).copied())
        })
        .collect();
    let mut included = HashSet::new();
    for (i, p) in processes.iter().enumerate() {
        if query.is_empty()
            || p.name.to_lowercase().contains(query)
            || p.pid.to_string().contains(query)
        {
            let mut next = Some(i);
            while let Some(index) = next.filter(|index| included.insert(*index)) {
                next = if query.is_empty() {
                    None
                } else {
                    parents[index]
                };
            }
        }
    }
    let mut children = vec![Vec::new(); processes.len()];
    let mut roots = [Vec::new(), Vec::new()];
    for i in included {
        if let Some(parent) = parents[i] {
            children[parent].push(i);
        } else {
            roots[usize::from(!processes[i].is_app)].push(i);
        }
    }
    let by_process = |a: &usize, b: &usize| {
        let (a, b) = (&processes[*a], &processes[*b]);
        pinned
            .contains(&b.identity)
            .cmp(&pinned.contains(&a.identity))
            .then_with(|| match sort.0 {
                0 => compare(
                    Some(a.name.to_lowercase()),
                    Some(b.name.to_lowercase()),
                    sort.1,
                ),
                1 => compare(a.memory_bytes, b.memory_bytes, sort.1),
                2 => compare(a.cpu, b.cpu, sort.1),
                3 => compare(a.energy_impact, b.energy_impact, sort.1),
                4 => compare(Some(a.pid), Some(b.pid), sort.1),
                _ => compare(
                    a.status.map(|s| rakit_core::i18n::t(s.label())),
                    b.status.map(|s| rakit_core::i18n::t(s.label())),
                    sort.1,
                ),
            })
            .then_with(|| a.pid.cmp(&b.pid))
    };
    let mut tree = Tree {
        rows: Vec::new(),
        count: 0,
    };
    for (group, mut roots) in roots.into_iter().enumerate() {
        if roots.is_empty() {
            continue;
        }
        let count = roots.len()
            + roots
                .iter()
                .find(|&&i| processes[i].pid == 1)
                .map_or(0, |&i| children[i].len());
        tree.count += count;
        let open = !query.is_empty() || !toggled.contains(GROUPS[group]);
        tree.rows.push(Row::Group { group, count, open });
        if !open {
            continue;
        }
        roots.sort_by(by_process);
        let mut stack: Vec<_> = roots.into_iter().rev().map(|i| (i, 0)).collect();
        while let Some((index, depth)) = stack.pop() {
            let process = &processes[index];
            let branch = !children[index].is_empty();
            let open = branch
                && (!query.is_empty() || toggled.contains(&process.identity) != (process.pid == 1));
            tree.rows.push(Row::Process {
                index,
                depth,
                branch,
                open,
            });
            if open {
                children[index].sort_by(by_process);
                stack.extend(children[index].iter().rev().map(|&i| (i, depth + 1)));
            }
        }
    }
    tree
}

fn compare<T: PartialOrd>(a: Option<T>, b: Option<T>, descending: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            let order = a.partial_cmp(&b).unwrap_or(Ordering::Equal);
            if descending { order.reverse() } else { order }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(
        pid: i32,
        name: &str,
        parent_pid: Option<i32>,
        cpu: Option<f64>,
        is_app: bool,
    ) -> Process {
        Process {
            pid,
            name: name.into(),
            identity: format!("{pid}:100"),
            parent_pid,
            is_app,
            cpu,
            can_signal: false,
            memory_bytes: None,
            power: None,
            energy_impact: None,
            status: None,
            #[cfg(target_os = "macos")]
            icon: None,
        }
    }

    #[test]
    fn search_reveals_ancestors_and_sort_keeps_pins_and_missing_values_in_place() {
        let processes = [
            process(30, "Editor", Some(1), None, true),
            process(31, "Helper", Some(30), Some(20.), false),
            process(1, "launchd", None, None, false),
            process(10, "High", Some(1), Some(99.), false),
            process(11, "Pinned", Some(1), None, false),
            process(12, "Unknown", Some(1), None, false),
        ];
        let toggled = HashSet::from(["Applications".into()]);
        let pinned = HashSet::from(["11:100".into()]);
        let pids = |tree: &Tree| {
            tree.rows
                .iter()
                .filter_map(|row| match row {
                    Row::Process { index, .. } => Some(processes[*index].pid),
                    Row::Group { .. } => None,
                })
                .collect::<Vec<_>>()
        };
        let all = build(&processes, "", &toggled, &pinned, (2, true));
        assert_eq!(all.count, 5);
        assert_eq!(pids(&all), [1, 11, 10, 12]);
        assert_eq!(
            pids(&build(&processes, "helper", &toggled, &pinned, (2, true))),
            [30, 31]
        );
        assert_eq!(
            pids(&build(&processes, "12", &toggled, &pinned, (2, true))),
            [1, 12]
        );
    }
}
