use super::{Axis, Layout, Side, drop_side};
use gpui::{Bounds, EntityId, point, size};

fn id(n: u64) -> EntityId {
    EntityId::from(n)
}

/// 1 | 2 on top of 3 | 4: columns first, then rows inside each.
fn four() -> Layout {
    let mut layout = Layout::Pane(id(1));
    layout.place(id(1), id(2), false, Axis::Horizontal, 10);
    layout.place(id(1), id(3), false, Axis::Vertical, 11);
    layout.place(id(2), id(4), false, Axis::Vertical, 12);
    layout
}

fn rects(layout: &Layout) -> Vec<(EntityId, [f32; 4])> {
    let mut panes = Vec::new();
    layout.geometry(Bounds::new(point(0., 0.), size(100., 100.)), &mut panes);
    panes
        .into_iter()
        .map(|(pane, r)| (pane, [r.origin.x, r.origin.y, r.size.width, r.size.height]))
        .collect()
}

#[test]
fn splits_keep_pane_ids_and_closing_collapses_the_parent() {
    let four = four();
    assert_eq!(four.panes(), [id(1), id(3), id(2), id(4)]);
    assert_eq!(
        rects(&four),
        [
            (id(1), [0., 0., 50., 50.]),
            (id(3), [0., 50., 50., 50.]),
            (id(2), [50., 0., 50., 50.]),
            (id(4), [50., 50., 50., 50.]),
        ]
    );
    let mut side = Layout::Pane(id(1));
    side.place(id(1), id(2), false, Axis::Horizontal, 10);
    assert!(side.remove(&[id(2)]) == Some(Layout::Pane(id(1))));
    assert!(Layout::Pane(id(1)).remove(&[id(1)]).is_none());
}

#[test]
fn directional_focus_follows_geometry_without_wrapping() {
    let layout = four();
    let go = |from, horizontal, forward| layout.adjacent(id(from), horizontal, forward);
    assert_eq!(go(1, true, true), Some(id(2)));
    assert_eq!(go(1, false, true), Some(id(3)));
    assert_eq!(go(3, true, true), Some(id(4)));
    assert_eq!(go(4, true, false), Some(id(3)));
    assert_eq!(go(4, false, false), Some(id(2)));
    for (from, horizontal, forward) in [
        (1, true, false),
        (4, true, true),
        (1, false, false),
        (4, false, true),
        (9, false, true),
    ] {
        assert_eq!(go(from, horizontal, forward), None);
    }
    assert_eq!(Layout::Pane(id(1)).adjacent(id(1), true, true), None);
    let mut uneven = layout.clone();
    *uneven.ratio_mut(11).unwrap() = 0.3;
    assert_eq!(uneven.adjacent(id(3), true, true), Some(id(4)));
    assert_eq!(uneven.adjacent(id(1), true, true), Some(id(2)));
    let spanning = uneven.remove(&[id(4)]).unwrap();
    assert_eq!(spanning.adjacent(id(3), true, true), Some(id(2)));
    assert_eq!(spanning.adjacent(id(2), true, false), Some(id(3)));
}

#[test]
fn moving_and_swapping_panes_keeps_every_pane_once() {
    let mut layout = four();
    layout.swap(id(1), id(4));
    assert_eq!(layout.panes(), [id(4), id(3), id(2), id(1)]);
    let before = layout.clone();
    layout.move_pane(id(4), id(4), Side::Left, 20);
    layout.move_pane(id(4), id(9), Side::Left, 20);
    // Already there.
    layout.move_pane(id(4), id(3), Side::Up, 20);
    assert!(layout == before);
    layout.move_pane(id(4), id(2), Side::Right, 20);
    assert_eq!(layout.panes(), [id(3), id(2), id(4), id(1)]);
    assert_eq!(layout.adjacent(id(2), true, true), Some(id(4)));
}

#[test]
fn drop_zones_use_the_dominant_direction_and_ignore_the_center() {
    assert_eq!(drop_side(0.5, 0.5), None);
    assert_eq!(drop_side(0.6, 0.55), None);
    assert_eq!(drop_side(0.1, 0.5), Some(Side::Left));
    assert_eq!(drop_side(0.9, 0.4), Some(Side::Right));
    assert_eq!(drop_side(0.5, 0.1), Some(Side::Up));
    assert_eq!(drop_side(0.4, 0.9), Some(Side::Down));
}
