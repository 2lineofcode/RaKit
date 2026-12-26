//! Export the visible columns, positions, and edges of the ER diagram as SVG.

use super::layout::{HEADER, Layout, ROW, Route, WIDTH};
use rakit_core::theme::Theme;
use std::fmt::Write as _;

fn label(value: &str, limit: usize) -> String {
    let mut output = String::new();
    let clipped = value.chars().count() > limit;
    for character in value.chars().take(limit - usize::from(clipped)) {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            c if matches!(c, '\t' | '\n' | '\r' | ' '..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}') => {
                output.push(c)
            }
            _ => output.push('�'),
        }
    }
    if clipped {
        output.push('…');
    }
    output
}

pub fn export(layout: &Layout<'_>, theme: Theme) -> String {
    let (width, height) = layout.size;
    let accent = theme.accent;
    let canvas = theme.frame;
    let border = theme.control_border;
    let panel = theme.panel;
    let heading = theme.heading;
    let muted = theme.muted;
    let color = theme.text;
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}" font-family="system-ui, sans-serif">
<rect width="{width}" height="{height}" fill="#{canvas:06x}"/>
<defs><marker id="arrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto"><path d="M 0 0 L 8 4 L 0 8 Z" fill="#{accent:06x}"/></marker></defs>
"##
    );
    for link in &layout.links {
        let path = match &link.route {
            Route::Lines(points) => {
                let mut path = String::from("M");
                for (i, (x, y)) in points.iter().enumerate() {
                    let command = if i == 0 { "" } else { "L " };
                    let _ = write!(path, " {command}{x} {y}");
                }
                path
            }
            Route::Curve((sx, sy), (ax, ay), (bx, by), (ex, ey)) => {
                format!("M {sx} {sy} C {ax} {ay}, {bx} {by}, {ex} {ey}")
            }
        };
        let _ = writeln!(
            svg,
            r##"<path d="{path}" fill="none" stroke="#{accent:06x}" stroke-width="1.5" marker-end="url(#arrow)"/>"##
        );
    }
    for card in &layout.cards {
        let (x, y) = card.position;
        let height = card.height;
        let name = label(card.name, 25);
        let _ = writeln!(
            svg,
            r##"<g transform="translate({x} {y})"><rect width="{WIDTH}" height="{height}" rx="5" fill="#{panel:06x}" stroke="#{border:06x}"/>
<path d="M 0 {HEADER} H {WIDTH}" stroke="#{border:06x}"/><text x="9" y="19" fill="#{heading:06x}" font-size="12" font-weight="600">{name}</text>"##
        );
        for (index, column) in card.columns.iter().enumerate() {
            let y = HEADER + (index as f32 + 0.7) * ROW;
            let badges = match (
                column.column.is_some_and(|column| column.primary_key),
                column.foreign_key,
            ) {
                (true, true) => "PK FK",
                (true, false) => "PK",
                (false, true) => "FK",
                (false, false) => "",
            };
            let name = label(column.name, 15);
            let data_type = label(column.column.map_or("", |column| &column.data_type), 9);
            let _ = writeln!(
                svg,
                r##"<text x="7" y="{y}" fill="#{accent:06x}" font-size="9">{badges}</text><text x="37" y="{y}" fill="#{color:06x}" font-size="11">{name}</text><text x="202" y="{y}" text-anchor="end" fill="#{muted:06x}" font-size="10">{data_type}</text>"##
            );
        }
        if !card.expanded && card.hidden > 0 {
            let hidden = card.hidden;
            let y = height - 6.;
            let _ = writeln!(
                svg,
                r##"<text x="105" y="{y}" text-anchor="middle" fill="#{muted:06x}" font-size="11">+{hidden}</text>"##
            );
        }
        svg.push_str("</g>\n");
    }
    svg.push_str("</svg>");
    svg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_table_and_column_names_in_svg_text() {
        assert_eq!(label("<&>\u{1}", 25), "&lt;&amp;&gt;�");
        assert_eq!(label("á界𐍈", 2), "á…");
    }
}
