use super::*;

pub(super) fn mark_styles(
    marks: Option<&Marks>,
    theme: Theme,
) -> impl Iterator<Item = (Range<usize>, HighlightStyle)> {
    marks.into_iter().flatten().map(move |(range, current)| {
        let style = if *current {
            HighlightStyle {
                color: Some(rgb(theme.terminal.background).into()),
                background_color: Some(rgb(theme.accent).into()),
                ..Default::default()
            }
        } else {
            HighlightStyle {
                background_color: Some(rgba((theme.accent << 8) | 0x4d).into()),
                ..Default::default()
            }
        };
        (range.clone(), style)
    })
}

pub(super) fn output_highlights(
    line: &OutputLine,
    marks: Option<&Marks>,
    chosen: Vec<(Range<usize>, HighlightStyle)>,
    links: &[Range<usize>],
    row: &Range<usize>,
    theme: Theme,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let intersects = |range: &Range<usize>| range.start < row.end && range.end > row.start;
    let first = line
        .spans
        .partition_point(|span| span.range.end <= row.start);
    let spans = line.spans[first..]
        .iter()
        .take_while(|span| span.range.start < row.end)
        .map(|span| {
            (
                span.range.clone(),
                HighlightStyle {
                    color: span.fg.map(|c| rgb(c).into()),
                    background_color: span.bg.map(|c| rgb(c).into()),
                    font_weight: span.bold.then_some(FontWeight::BOLD),
                    font_style: span.italic.then_some(FontStyle::Italic),
                    underline: span.underline.then_some(UnderlineStyle {
                        thickness: px(1.),
                        color: None,
                        wavy: false,
                    }),
                    fade_out: span.dim.then_some(0.35),
                    ..Default::default()
                },
            )
        });
    let first_link = links.partition_point(|link| link.end <= row.start);
    let linked = links[first_link..]
        .iter()
        .take_while(|link| link.start < row.end)
        .map(|range| {
            let underline = UnderlineStyle {
                thickness: px(1.),
                color: None,
                wavy: false,
            };
            let style = HighlightStyle {
                underline: Some(underline),
                ..Default::default()
            };
            (range.clone(), style)
        });
    let shown = combine_highlights(
        spans.collect::<Vec<_>>(),
        mark_styles(marks, theme)
            .filter(|(range, _)| intersects(range))
            .collect::<Vec<_>>(),
    )
    .collect::<Vec<_>>();
    let shown = combine_highlights(shown, linked.collect::<Vec<_>>()).collect::<Vec<_>>();
    combine_highlights(shown, chosen).collect()
}

/// The highlights of one screen row, relative to its start.
pub(super) fn within(
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    row: &Range<usize>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    highlights
        .into_iter()
        .filter_map(|(range, style)| {
            let start = range.start.max(row.start);
            let end = range.end.min(row.end);
            (start < end).then(|| (start - row.start..end - row.start, style))
        })
        .collect()
}
