// Not `*`: GPUI's prelude has its own `test`.
use super::{Arc, Block, Match, Row, layout::breaks, match_row, row_end};

#[test]
fn block_spacing_keeps_the_scroll_anchor_in_the_same_logical_row() {
    let rows = [
        Row::Gap(0),
        Row::Meta(0),
        Row::Command(0, 0, 0),
        Row::OutputGap(0),
        Row::Output(0, 0, 0),
    ];
    let scroll = super::BlockScroll::default();
    let line = gpui::px(18.);
    scroll.sync(&rows, &[], &Default::default(), 1, line, true);
    let (start, end) = scroll.span(4, 4);
    assert_eq!((start, end), (gpui::px(59.), gpui::px(77.)));
    assert_eq!(scroll.row_at(start + gpui::px(3.)).item_ix, 4);
    scroll.sync(&rows, &[], &Default::default(), 1, line, false);
    assert_eq!(scroll.span(4, 4).0, gpui::px(57.));
}

#[test]
fn wraps_by_screen_columns() {
    assert_eq!(breaks("", 4).collect::<Vec<_>>(), [0]);
    assert_eq!(breaks("abcdefghij", 4).collect::<Vec<_>>(), [0, 4, 8]);
    // A wide character never straddles two rows.
    assert_eq!(row_end("abc漢d", 0, 4), 3);
    assert_eq!(breaks("abcd", 0).collect::<Vec<_>>(), [0]);
}

#[test]
fn find_reveals_the_screen_row_containing_the_match() {
    let blocks = [Arc::new(Block {
        id: 1,
        command: String::new(),
        cwd: None,
        remote_session: 0,
        exit_status: None,
        seconds: None,
        lines: Vec::new(),
    })];
    let rows = [
        Row::Output(0, 0, 0),
        Row::Output(0, 0, 40),
        Row::Output(0, 0, 80),
        Row::Output(0, 1, 0),
    ];
    let found = Match {
        block: 1,
        command: false,
        line: 0,
        range: 60..85,
    };
    assert_eq!(match_row(&rows, &blocks, &found), Some(1));
}

#[test]
fn bookmarks_jump_from_the_selection_and_leave_with_their_blocks() {
    let blocks = |ids: &[u64]| -> Vec<Arc<Block>> {
        ids.iter()
            .map(|&id| {
                Arc::new(Block {
                    id,
                    command: format!("echo {id}"),
                    cwd: None,
                    remote_session: 0,
                    exit_status: Some(0),
                    seconds: None,
                    lines: Vec::new(),
                })
            })
            .collect()
    };
    let mut list = super::BlockList::default();
    list.update(1, || blocks(&[1, 2, 3, 4]));
    list.toggle_bookmark(1);
    list.toggle_bookmark(3);
    // With nothing selected, up starts from the newest bookmark.
    list.jump_bookmark(false);
    assert_eq!(list.selected, Some(3));
    list.jump_bookmark(false);
    assert_eq!(list.selected, Some(1));
    list.jump_bookmark(false);
    assert_eq!(list.selected, Some(1));
    list.jump_bookmark(true);
    assert_eq!(list.selected, Some(3));
    list.update(2, || blocks(&[2, 3, 4]));
    assert!(!list.bookmarked(1) && list.bookmarked(3));
    list.toggle_bookmark(3);
    assert!(!list.bookmarked(3));
}

#[test]
fn a_fold_moves_only_what_is_on_screen_and_ends_whole() {
    let mut list = super::BlockList::default();
    list.update(1, || {
        vec![Arc::new(Block {
            id: 1,
            command: "ls".into(),
            cwd: None,
            remote_session: 0,
            exit_status: Some(0),
            seconds: None,
            lines: vec![Default::default(); 100],
        })]
    });
    let output = |list: &super::BlockList| {
        let rows = list.rows.iter();
        rows.filter(|row| matches!(row, Row::Output(..))).count()
    };
    // Just started: the rows are still there, no more than the screen holds.
    list.seen_rows = 10;
    list.toggle(1, true);
    assert!((1..=10).contains(&output(&list)));
    list.fold.as_mut().unwrap().since -= super::FOLD;
    assert!(!list.advance_fold());
    assert_eq!(output(&list), 0);
    list.toggle(1, true);
    list.fold.as_mut().unwrap().since -= super::FOLD;
    list.advance_fold();
    assert_eq!(output(&list), 100);
    assert!(list.short.is_empty());
}

#[test]
fn wrapped_highlights_are_relative_to_each_visible_row() {
    let clipped = super::highlights::within(
        vec![
            (0..2, Default::default()),
            (2..12, Default::default()),
            (12..15, Default::default()),
        ],
        &(4..12),
    );
    assert_eq!(clipped.len(), 1);
    assert_eq!(clipped[0].0, 0..8);
}
