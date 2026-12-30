use super::*;
use markdown::mdast::Node;

impl Document {
    pub fn parse(text: &str) -> Self {
        let mut document = Self::default();
        if let Ok(tree) = markdown::to_mdast(text, &parse_options()) {
            document.walk(text, &tree, true);
            document.marks.sort_by_key(|(range, _, _)| range.start);
            document.spans.sort_by_key(|(range, _)| range.start);
            document.max_inline_len = document
                .marks
                .iter()
                .map(|(r, _, _)| r.len())
                .chain(document.spans.iter().map(|(r, _)| r.len()))
                .max()
                .unwrap_or(0);
        }
        document
    }

    fn walk(&mut self, text: &str, node: &Node, top: bool) {
        let Some(position) = node.position() else {
            return;
        };
        let range = position.start.offset..position.end.offset.min(text.len());
        let source = &text[range.clone()];
        let lines = line_start(text, range.start)..line_end(text, range.end);
        match node {
            Node::Root(root) => {
                for child in &root.children {
                    self.walk(text, child, true);
                }
                return;
            }
            Node::Table(_) => {
                self.blocks.push(Block {
                    range: lines,
                    kind: BlockKind::Table,
                });
                return;
            }
            Node::Code(_) | Node::Math(_) => {
                if let Node::Code(code) = node
                    && matches!(
                        code.lang.as_deref(),
                        Some("sh" | "bash" | "shell" | "zsh" | "fish")
                    )
                    && !code.value.trim().is_empty()
                    && !code
                        .value
                        .chars()
                        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
                {
                    self.shells.push((lines.start, code.value.clone()));
                }
                self.blocks.push(Block {
                    range: lines.clone(),
                    kind: BlockKind::Rendered,
                });
                self.code.push(lines);
                return;
            }
            Node::List(_) | Node::Blockquote(_) if top && needs_renderer(node) => {
                self.blocks.push(Block {
                    range: lines.clone(),
                    kind: BlockKind::Rendered,
                });
            }
            Node::Html(_) if top => {
                self.blocks.push(Block {
                    range: lines,
                    kind: BlockKind::Rendered,
                });
                return;
            }
            Node::Paragraph(paragraph) if top && rich(&paragraph.children) => {
                self.blocks.push(Block {
                    range: lines.clone(),
                    kind: BlockKind::Rendered,
                });
            }
            Node::Heading(heading) => {
                self.headings.push((lines.clone(), heading.depth));
                if source.starts_with('#') {
                    let marker = source.len() - source.trim_start_matches('#').len();
                    let spaces = source[marker..].len() - source[marker..].trim_start().len();
                    self.marks.push((
                        range.start..range.start + marker + spaces,
                        lines.clone(),
                        Replace::Hidden,
                    ));
                } else if let Some(underline) = source.rfind('\n') {
                    self.marks.push((
                        range.start + underline + 1..range.end,
                        lines.clone(),
                        Replace::Hidden,
                    ));
                }
            }
            Node::Strong(node) => self.inline(&range, &lines, &node.children, |style| {
                style.bold = true;
            }),
            Node::Emphasis(node) => self.inline(&range, &lines, &node.children, |style| {
                style.italic = true;
            }),
            Node::Delete(node) => self.inline(&range, &lines, &node.children, |style| {
                style.strike = true;
            }),
            Node::Image(image) => {
                self.style(range.clone(), |style| {
                    style.muted = true;
                    style.italic = true;
                });
                if !image.alt.is_empty()
                    && source.starts_with("![")
                    && let Some(close) = source.find("](")
                {
                    for marker in [range.start..range.start + 2, range.start + close..range.end] {
                        self.marks.push((marker, lines.clone(), Replace::Hidden));
                    }
                }
            }
            Node::Link(node) => {
                // `<https://…>` hides its angle brackets; bare autolinks have none.
                if source.starts_with('<') && source.len() > 2 {
                    self.style(range.clone(), |style| style.link = true);
                    for marker in [range.start..range.start + 1, range.end - 1..range.end] {
                        self.marks.push((marker, lines.clone(), Replace::Hidden));
                    }
                } else if source.starts_with('[') {
                    self.inline(&range, &lines, &node.children, |style| style.link = true);
                } else {
                    self.style(range.clone(), |style| style.link = true);
                }
            }
            Node::InlineCode(_) => {
                self.style(range.clone(), |style| style.code = true);
                let ticks = source.len() - source.trim_start_matches('`').len();
                for marker in [
                    range.start..range.start + ticks,
                    range.end - ticks..range.end,
                ] {
                    self.marks.push((marker, lines.clone(), Replace::Hidden));
                }
            }
            Node::Blockquote(_) => {
                self.quotes.push(lines.clone());
                let mut at = lines.start;
                for line in text[lines.clone()].split('\n') {
                    let indent = line.len() - line.trim_start().len();
                    let rest = &line[indent..];
                    if let Some(quoted) = rest.strip_prefix('>') {
                        let length = if quoted.starts_with(' ') { 2 } else { 1 };
                        self.marks.push((
                            at + indent..at + indent + length,
                            at..at + line.len(),
                            Replace::Hidden,
                        ));
                    }
                    at += line.len() + 1;
                }
            }
            Node::ListItem(item) => {
                let line = lines.start..line_end(text, range.start);
                let bullet = source.starts_with(['-', '+', '*']);
                let marker = source.find(char::is_whitespace).unwrap_or(source.len());
                self.style(range.start..range.start + marker, |style| {
                    style.muted = true
                });
                // GFM wants text after the box; a fresh, empty task still shows one.
                let checked =
                    item.checked
                        .or_else(|| match bullet.then(|| source[marker..].trim())? {
                            "[ ]" => Some(false),
                            "[x]" | "[X]" => Some(true),
                            _ => None,
                        });
                if let Some(checked) = checked {
                    if let Some(open) = source.find('[') {
                        let start = if bullet {
                            range.start
                        } else {
                            range.start + open
                        };
                        let marker = start..range.start + open + 3;
                        self.marks
                            .push((marker.clone(), marker, Replace::Task(checked)));
                    }
                } else if bullet {
                    self.marks
                        .push((range.start..range.start + 1, line, Replace::Bullet));
                }
            }
            Node::ThematicBreak(_) => {
                self.rules.push(lines.clone());
                self.marks.push((range.clone(), lines, Replace::Hidden));
            }
            Node::Text(_) => {
                static WIKI: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                    regex::Regex::new(r"\[\[[^\[\]\r\n]+\]\]").expect("wiki link pattern")
                });
                for link in WIKI.find_iter(source) {
                    if source[..link.start()].ends_with('\\') {
                        continue;
                    }
                    let span = range.start + link.start()..range.start + link.end();
                    self.style(span.clone(), |style| style.link = true);
                    self.wiki.push(span);
                }
                // Backslash escapes disappear outside the edited line.
                let bytes = source.as_bytes();
                let mut index = 0;
                while index + 1 < bytes.len() {
                    if bytes[index] == b'\\' && bytes[index + 1].is_ascii_punctuation() {
                        let at = range.start + index;
                        self.marks
                            .push((at..at + 1, lines.clone(), Replace::Hidden));
                        index += 2;
                    } else {
                        index += 1;
                    }
                }
            }
            _ => {}
        }
        if let Some(children) = node.children() {
            for child in children {
                self.walk(text, child, false);
            }
        }
    }

    fn style(&mut self, range: Range<usize>, apply: impl Fn(&mut Style)) {
        let mut style = Style::default();
        apply(&mut style);
        self.spans.push((range, style));
    }

    /// Style the content and hide the punctuation around it.
    fn inline(
        &mut self,
        range: &Range<usize>,
        lines: &Range<usize>,
        children: &[Node],
        apply: impl Fn(&mut Style),
    ) {
        self.style(range.clone(), apply);
        let first = children.first().and_then(Node::position);
        let last = children.last().and_then(Node::position);
        let (Some(first), Some(last)) = (first, last) else {
            return;
        };
        for marker in [range.start..first.start.offset, last.end.offset..range.end] {
            if marker.start < marker.end {
                self.marks.push((marker, lines.clone(), Replace::Hidden));
            }
        }
    }
}

/// Math and HTML inside a list or quote cannot be drawn as styled text.
fn needs_renderer(node: &Node) -> bool {
    matches!(node, Node::InlineMath(_) | Node::Math(_) | Node::Html(_))
        || node
            .children()
            .is_some_and(|children| children.iter().any(needs_renderer))
}

/// Paragraphs that Live Preview renders as a whole: links, images, math and HTML.
fn rich(children: &[Node]) -> bool {
    children.iter().any(|node| {
        matches!(
            node,
            Node::Link(_)
                | Node::LinkReference(_)
                | Node::Image(_)
                | Node::ImageReference(_)
                | Node::InlineMath(_)
                | Node::Html(_)
        ) || node.children().is_some_and(|children| rich(children))
    })
}
