//! The HTML a note may use, and RaKit's Mermaid limits, applied to the
//! Markdown handed to the renderer. Ported from `markdownSyntax.ts` and
//! `MermaidDiagram.tsx` (3cab6227); the note on disk is never changed.

use super::document::parse_options;
use markdown::mdast::Node;
use std::ops::Range;

/// Formatting tags only: no images, scripts, styles or embeds.
const TAGS: &[&str] = &[
    "p",
    "br",
    "hr",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "strong",
    "em",
    "del",
    "s",
    "b",
    "i",
    "u",
    "sup",
    "sub",
    "kbd",
    "abbr",
    "mark",
    "blockquote",
    "ul",
    "ol",
    "li",
    "pre",
    "code",
    "a",
    "table",
    "thead",
    "tbody",
    "tr",
    "th",
    "td",
    "div",
    "span",
    "section",
];

/// The value of a quoted or bare attribute.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find(name) {
        let start = from + found;
        from = start + name.len();
        let boundary = tag[..start]
            .chars()
            .next_back()
            .is_some_and(char::is_whitespace);
        let rest = tag[from..].trim_start();
        let Some(rest) = rest.strip_prefix('=').filter(|_| boundary) else {
            continue;
        };
        let rest = rest.trim_start();
        return match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => rest[1..].split(quote).next(),
            _ => rest.split([' ', '\t', '\n', '>', '/']).next(),
        };
    }
    None
}

/// Where a tag ends, skipping `>` inside quotes.
fn tag_end(html: &str) -> Option<usize> {
    let mut quote = None;
    for (at, character) in html.char_indices() {
        match (quote, character) {
            (Some(open), _) if open == character => quote = None,
            (None, '"' | '\'') => quote = Some(character),
            (None, '>') => return Some(at + 1),
            _ => {}
        }
    }
    None
}

/// Keep allowed tags without their attributes; anything else leaves only text.
pub fn clean_html(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let Some(end) = tag_end(rest) else {
            out.push_str("&lt;");
            rest = &rest[1..];
            continue;
        };
        let tag = &rest[..end];
        rest = &rest[end..];
        let body = tag[1..tag.len() - 1].trim();
        let closing = body.starts_with('/');
        let name: String = body
            .trim_start_matches('/')
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        // The contents of these are not text.
        if !closing && ["script", "style", "iframe", "template"].contains(&name.as_str()) {
            let close = format!("</{name}");
            rest = rest
                .to_ascii_lowercase()
                .find(&close)
                .and_then(|at| rest[at..].find('>').map(|end| &rest[at + end + 1..]))
                .unwrap_or("");
            continue;
        }
        if name == "img" {
            out.push_str(
                &attribute(tag, "alt")
                    .unwrap_or_default()
                    .replace('<', "&lt;"),
            );
            continue;
        }
        if !TAGS.contains(&name.as_str()) {
            continue;
        }
        // The renderer has no keyboard style; show keys as code.
        let shown = if name == "kbd" { "code" } else { &name };
        if closing {
            out.push_str(&format!("</{shown}>"));
            continue;
        }
        out.push('<');
        out.push_str(shown);
        for key in ["href", "title", "align", "start"] {
            let allowed = match key {
                "href" => name == "a",
                "title" => name == "a" || name == "abbr",
                "align" => name == "td" || name == "th",
                _ => name == "ol",
            };
            if allowed && let Some(value) = attribute(tag, key) {
                out.push_str(&format!(" {key}=\"{}\"", value.replace('"', "&quot;")));
            }
        }
        out.push('>');
    }
    out.push_str(rest);
    out
}

fn valid_diagram(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    let blocked = [
        "%%{",
        "%% {",
        "http:",
        "https:",
        "data:",
        "javascript:",
        "file:",
        "href=",
        "href =",
        "src=",
        "src =",
        "img:",
        "image:",
        "icon:",
        "@import",
        "url(",
    ];
    source.len() <= 16_000
        && !source
            .lines()
            .any(|line| line.trim_start().starts_with("---"))
        && !blocked.iter().any(|pattern| lower.contains(pattern))
        && source.matches("--").count() + source.matches("==>").count() <= 200
}

fn collect(source: &str, node: &Node, edits: &mut Vec<(Range<usize>, String)>) {
    let range = node
        .position()
        .map(|position| position.start.offset..position.end.offset.min(source.len()));
    match (node, range) {
        (Node::Html(html), Some(range)) => edits.push((range, clean_html(&html.value))),
        (Node::Code(code), Some(range))
            if code.lang.as_deref() == Some("mermaid") && !valid_diagram(&code.value) =>
        {
            let label = rakit_core::i18n::t("Unable to render diagram.");
            edits.push((range, format!("{label}\n\n````text\n{}\n````", code.value)));
        }
        // `$$x$$` alone on its line is display math.
        (Node::Paragraph(paragraph), Some(range))
            if matches!(paragraph.children.as_slice(), [Node::InlineMath(_)])
                && source[range.clone()].starts_with("$$")
                && source[range.clone()].ends_with("$$") =>
        {
            if let [Node::InlineMath(math)] = paragraph.children.as_slice() {
                edits.push((range, format!("$$\n{}\n$$", math.value)));
            }
        }
        _ => {
            for child in node.children().into_iter().flatten() {
                collect(source, child, edits);
            }
        }
    }
}

/// The Markdown the renderer may see.
pub fn prepare(source: &str) -> String {
    let mut edits = Vec::new();
    if let Ok(tree) = markdown::to_mdast(source, &parse_options()) {
        collect(source, &tree, &mut edits);
    }
    let mut out = source.to_owned();
    for (range, replacement) in edits.into_iter().rev() {
        out.replace_range(range, &replacement);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{clean_html, prepare};

    #[test]
    fn only_formatting_html_reaches_the_renderer() {
        assert_eq!(
            prepare("H<sub>2</sub>O <mark onclick=\"x()\">hi</mark> <kbd>K</kbd>"),
            "H<sub>2</sub>O <mark>hi</mark> <code>K</code>"
        );
        assert_eq!(
            clean_html("<img src=\"https://x/a.png\" alt=\"pic\"><script>bad()</script>ok"),
            "picok"
        );
        assert_eq!(
            clean_html("<a href='https://a.example' style=\"x\">a</a><iframe src=x></iframe>"),
            "<a href=\"https://a.example\">a</a>"
        );
        assert_eq!(prepare("$$x^2$$"), "$$\nx^2\n$$");
        assert!(prepare("```mermaid\n%%{init: {}}%%\ngraph TD\n```").contains("````text"));
        assert_eq!(prepare("`<img src=x>`"), "`<img src=x>`");
    }
}
