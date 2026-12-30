// Not `*`: GPUI's prelude has its own `test`.
use super::{lead_with_pinned, move_item};

#[test]
fn moving_a_tab_keeps_the_others_in_order_and_pinned_tabs_first() {
    let mut tabs = vec!["a", "b", "c", "d"];
    move_item(&mut tabs, 0, 2);
    assert_eq!(tabs, ["b", "c", "a", "d"]);
    move_item(&mut tabs, 3, 0);
    assert_eq!(tabs, ["d", "b", "c", "a"]);
    lead_with_pinned(&mut tabs, |tab| matches!(*tab, "c" | "a"));
    assert_eq!(tabs, ["c", "a", "d", "b"]);
}
