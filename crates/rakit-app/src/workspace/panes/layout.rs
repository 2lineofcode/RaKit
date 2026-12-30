use super::*;

impl Layout {
    pub(super) fn swap(&mut self, a: EntityId, b: EntityId) {
        match self {
            Self::Pane(id) if *id == a => *id = b,
            Self::Pane(id) if *id == b => *id = a,
            Self::Pane(_) => {}
            Self::Split(.., first, second) => {
                first.swap(a, b);
                second.swap(a, b);
            }
        }
    }

    fn beside(&self, axis: Axis, left: EntityId, right: EntityId) -> bool {
        let Self::Split(own, .., first, second) = self else {
            return false;
        };
        (*own == axis
            && matches!(**first, Self::Pane(id) if id == left)
            && matches!(**second, Self::Pane(id) if id == right))
            || first.beside(axis, left, right)
            || second.beside(axis, left, right)
    }

    /// Put `source` on one side of `target`; both are already in this tree.
    pub(super) fn move_pane(&mut self, source: EntityId, target: EntityId, side: Side, node: u32) {
        let panes = self.panes();
        if source == target || !panes.contains(&source) || !panes.contains(&target) {
            return;
        }
        let (left, right) = if side.before() {
            (source, target)
        } else {
            (target, source)
        };
        if self.beside(side.axis(), left, right) {
            return;
        }
        if let Some(mut next) = self.remove(&[source]) {
            next.place(target, source, side.before(), side.axis(), node);
            *self = next;
        }
    }

    /// The closest pane in one direction that shares an edge span with `source`.
    pub(in crate::workspace) fn adjacent(
        &self,
        source: EntityId,
        horizontal: bool,
        forward: bool,
    ) -> Option<EntityId> {
        let mut panes = Vec::new();
        self.geometry(Bounds::new(point(0., 0.), size(1., 1.)), &mut panes);
        let project = |r: Bounds<f32>| {
            if horizontal {
                (r.origin.x, r.size.width, r.origin.y, r.size.height)
            } else {
                (r.origin.y, r.size.height, r.origin.x, r.size.width)
            }
        };
        let (_, current) = panes.iter().find(|(id, _)| *id == source)?;
        let (origin, span, cross, cross_span) = project(*current);
        panes
            .into_iter()
            .filter_map(|(id, rect)| {
                if id == source {
                    return None;
                }
                let (candidate, length, side, side_length) = project(rect);
                let gap = if forward {
                    candidate - origin - span
                } else {
                    origin - candidate - length
                };
                let overlap = (side + side_length).min(cross + cross_span) - side.max(cross);
                (gap >= -1e-6 && overlap > 1e-6).then_some((
                    id,
                    gap,
                    (side + side_length / 2. - cross - cross_span / 2.).abs(),
                ))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)))
            .map(|(id, _, _)| id)
    }

    pub(super) fn geometry(&self, rect: Bounds<f32>, panes: &mut Vec<(EntityId, Bounds<f32>)>) {
        match self {
            Self::Pane(id) => panes.push((*id, rect)),
            Self::Split(axis, _, ratio, first, second) => {
                let (mut a, mut b) = (rect, rect);
                match axis {
                    Axis::Horizontal => {
                        a.size.width *= *ratio;
                        b.size.width -= a.size.width;
                        b.origin.x += a.size.width;
                    }
                    Axis::Vertical => {
                        a.size.height *= *ratio;
                        b.size.height -= a.size.height;
                        b.origin.y += a.size.height;
                    }
                }
                first.geometry(a, panes);
                second.geometry(b, panes);
            }
        }
    }

    pub(super) fn ratio_mut(&mut self, node: u32) -> Option<&mut f32> {
        match self {
            Self::Pane(_) => None,
            Self::Split(_, id, ratio, first, second) => {
                if *id == node {
                    Some(ratio)
                } else {
                    first.ratio_mut(node).or_else(|| second.ratio_mut(node))
                }
            }
        }
    }
}

impl Layout {
    pub(super) fn axis_of(&mut self, node: u32) -> Option<Axis> {
        match self {
            Self::Pane(_) => None,
            Self::Split(axis, id, _, first, second) => {
                if *id == node {
                    Some(*axis)
                } else {
                    first.axis_of(node).or_else(|| second.axis_of(node))
                }
            }
        }
    }
}
