//! What Live Preview shows for a Markdown note, and the Markdown editing
//! commands, ported from RaKit's `livePreview.ts` and `editorMenu.ts` (3cab6227).

use markdown::mdast::Node;
use std::ops::Range;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    /// Markdown punctuation that stays visible while its line is edited.
    pub syntax: bool,
    /// Image alt text and list numbers are dimmed.
    pub muted: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Replace {
    Hidden,
    Bullet,
    Task(bool),
}

/// A source range that a preview line shows differently.
#[derive(Clone, PartialEq, Debug)]
pub struct Cut {
    pub range: Range<usize>,
    pub with: Replace,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BlockKind {
    Table,
    /// Shown rendered until the cursor enters it.
    Rendered,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Block {
    pub range: Range<usize>,
    pub kind: BlockKind,
}

#[derive(Default)]
pub struct Document {
    spans: Vec<(Range<usize>, Style)>,
    /// Punctuation with the line range that reveals it again.
    marks: Vec<(Range<usize>, Range<usize>, Replace)>,
    max_inline_len: usize,
    pub blocks: Vec<Block>,
    pub wiki: Vec<Range<usize>>,
    pub shells: Vec<(usize, String)>,
    headings: Vec<(Range<usize>, u8)>,
    quotes: Vec<Range<usize>>,
    code: Vec<Range<usize>>,
    rules: Vec<Range<usize>>,
}

#[derive(Default, PartialEq, Debug)]
pub struct Line {
    pub heading: u8,
    pub quote: bool,
    pub code: bool,
    pub rule: bool,
}

pub fn parse_options() -> markdown::ParseOptions {
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    options
}

pub fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |end| end + 1)
}

pub fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |end| at + end)
}

fn intersects(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start <= b.end && a.end >= b.start
}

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

    /// The blocks drawn as widgets: tables always, the others while the
    /// selection is elsewhere.
    /// Every heading with its first line's range and level.
    pub fn headings(&self) -> &[(Range<usize>, u8)] {
        &self.headings
    }

    pub fn widgets<'a>(
        &'a self,
        selection: &'a Range<usize>,
    ) -> impl Iterator<Item = &'a Block> + 'a {
        self.blocks.iter().filter(move |block| {
            block.kind == BlockKind::Table || !intersects(&block.range, selection)
        })
    }

    pub fn line(&self, line: &Range<usize>) -> Line {
        let within = |ranges: &[Range<usize>]| {
            ranges
                .iter()
                .any(|range| range.start <= line.start && line.end <= range.end)
        };
        Line {
            heading: self
                .headings
                .iter()
                .find(|(range, _)| range.start <= line.start && line.end <= range.end)
                .map_or(0, |(_, depth)| *depth),
            quote: within(&self.quotes),
            code: within(&self.code),
            rule: within(&self.rules),
        }
    }

    /// Styled runs and replacements for one source line. In preview, lines the
    /// selection touches show their punctuation.
    pub fn runs(
        &self,
        line: &Range<usize>,
        selection: Option<&Range<usize>>,
    ) -> (Vec<(Range<usize>, Style)>, Vec<Cut>) {
        let mut cuts = Vec::new();
        let mut syntax = Vec::new();
        // Nested styles can start on earlier lines and end in a different order.
        let earliest = line.start.saturating_sub(self.max_inline_len);
        let marks = &self.marks[self.marks.partition_point(|(r, _, _)| r.start < earliest)
            ..self.marks.partition_point(|(r, _, _)| r.start < line.end)];
        let spans = &self.spans[self.spans.partition_point(|(r, _)| r.start < earliest)
            ..self.spans.partition_point(|(r, _)| r.start < line.end)];
        for (range, reveal, with) in marks {
            if range.end <= line.start || range.start >= line.end {
                continue;
            }
            let range = range.start.max(line.start)..range.end.min(line.end);
            match selection {
                Some(selection) if !intersects(reveal, selection) => {
                    cuts.push(Cut { range, with: *with })
                }
                _ => syntax.push(range),
            }
        }
        cuts.sort_by_key(|cut| cut.range.start);
        cuts.dedup_by(|next, previous| next.range.start < previous.range.end);
        let mut edges = vec![line.start, line.end];
        for range in spans.iter().map(|(range, _)| range).chain(&syntax) {
            for edge in [range.start, range.end] {
                if edge > line.start && edge < line.end {
                    edges.push(edge);
                }
            }
        }
        edges.sort_unstable();
        edges.dedup();
        let runs = edges
            .windows(2)
            .map(|pair| {
                let covers = |range: &Range<usize>| range.start <= pair[0] && pair[1] <= range.end;
                let mut style = Style {
                    syntax: syntax.iter().any(covers),
                    ..Style::default()
                };
                for (_, span) in spans.iter().filter(|(range, _)| covers(range)) {
                    style.bold |= span.bold;
                    style.italic |= span.italic;
                    style.strike |= span.strike;
                    style.code |= span.code;
                    style.link |= span.link;
                    style.muted |= span.muted;
                }
                (pair[0]..pair[1], style)
            })
            .collect();
        (runs, cuts)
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

/// Replace `range` with `insert`, then select `select`.
#[derive(Debug, PartialEq)]
pub struct Edit {
    pub range: Range<usize>,
    pub insert: String,
    pub select: Range<usize>,
}

fn marker_length(line: &str) -> usize {
    let indent = line.len() - line.trim_start().len();
    let rest = &line[indent..];
    let after = |length: usize| {
        let tail = &rest[length..];
        indent + length + tail.len() - tail.trim_start().len()
    };
    if rest.starts_with('#') {
        let hashes = rest.len() - rest.trim_start_matches('#').len();
        if hashes <= 6 && rest[hashes..].starts_with([' ', '\t']) {
            return after(hashes);
        }
    } else if rest.starts_with('>') {
        return after(1);
    } else if rest.starts_with(['-', '+', '*']) && rest[1..].starts_with([' ', '\t']) {
        let length = after(1);
        let tail = &line[length..];
        let task = ["[ ] ", "[x] ", "[X] "]
            .iter()
            .any(|mark| tail.starts_with(mark));
        return length + if task { 4 } else { 0 };
    } else {
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits > 0
            && rest[digits..].starts_with(['.', ')'])
            && rest[digits + 1..].starts_with([' ', '\t'])
        {
            return after(digits + 1);
        }
    }
    0
}

/// Enter continues a list or quote; on an empty item it ends it.
pub fn newline(text: &str, selection: Range<usize>) -> Edit {
    let start = line_start(text, selection.start);
    let line = &text[start..line_end(text, selection.start)];
    let indent = line.len() - line.trim_start().len();
    let length = marker_length(line);
    let marker = &line[..length.max(indent)];
    let continues = length > 0 && !marker.trim_start().starts_with('#');
    if continues && line[length..].trim().is_empty() && selection.is_empty() {
        return Edit {
            range: start..start + line.len(),
            insert: String::new(),
            select: start..start,
        };
    }
    let mut prefix = if selection.start - start >= length && continues {
        marker.replace("[x]", "[ ]").replace("[X]", "[ ]")
    } else {
        line[..indent.min(selection.start - start)].to_owned()
    };
    let trimmed = prefix.trim_start();
    let digits = trimmed.len()
        - trimmed
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .len();
    if digits > 0 {
        let at = prefix.len() - trimmed.len();
        if let Ok(number) = prefix[at..at + digits].parse::<u64>() {
            prefix.replace_range(at..at + digits, &number.saturating_add(1).to_string());
        }
    }
    let insert = format!("\n{prefix}");
    let cursor = selection.start + insert.len();
    Edit {
        range: selection,
        insert,
        select: cursor..cursor,
    }
}

/// Backspace right after a list or quote marker removes the whole marker.
pub fn delete_markup(text: &str, selection: Range<usize>) -> Option<Edit> {
    if !selection.is_empty() {
        return None;
    }
    let start = line_start(text, selection.start);
    let line = &text[start..line_end(text, selection.start)];
    let length = marker_length(line);
    let indent = line.len() - line.trim_start().len();
    if length == 0 || selection.start - start != length || line[indent..].starts_with('#') {
        return None;
    }
    Some(Edit {
        range: start + indent..start + length,
        insert: String::new(),
        select: start + indent..start + indent,
    })
}

/// Number the ordered items that follow `at` after a new item was inserted.
pub fn renumber(text: &str, at: usize) -> Option<Edit> {
    let item = |line: &str| {
        let indent = line.len() - line.trim_start().len();
        let digits = line[indent..].len()
            - line[indent..]
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .len();
        let number: u64 = line.get(indent..indent + digits)?.parse().ok()?;
        line[indent + digits..]
            .starts_with(['.', ')'])
            .then_some((indent, digits, number))
    };
    let current = item(&text[line_start(text, at)..line_end(text, at)])?;
    let start = line_end(text, at) + 1;
    let mut end = start;
    let mut expected = current.2;
    let mut lines = Vec::new();
    for line in text.get(start..)?.split('\n') {
        let Some((indent, digits, number)) = item(line) else {
            break;
        };
        if indent != current.0 {
            break;
        }
        expected = expected.saturating_add(1);
        if number == expected {
            break;
        }
        lines.push(format!(
            "{}{expected}{}",
            &line[..indent],
            &line[indent + digits..]
        ));
        end += line.len() + 1;
    }
    (!lines.is_empty()).then(|| Edit {
        range: start..end - 1,
        insert: lines.join("\n"),
        select: at..at,
    })
}

/// Option+Up/Down moves the selected lines; with Shift it copies them.
pub fn move_lines(text: &str, selection: Range<usize>, down: bool, copy: bool) -> Option<Edit> {
    let start = line_start(text, selection.start);
    let end = line_end(text, selection.end);
    let block = &text[start..end];
    if copy {
        let shift = if down { block.len() + 1 } else { 0 };
        return Some(Edit {
            range: start..end,
            insert: format!("{block}\n{block}"),
            select: selection.start + shift..selection.end + shift,
        });
    }
    if down {
        if end == text.len() {
            return None;
        }
        let next = line_end(text, end + 1);
        let other = &text[end + 1..next];
        let shift = other.len() + 1;
        Some(Edit {
            range: start..next,
            insert: format!("{other}\n{block}"),
            select: selection.start + shift..selection.end + shift,
        })
    } else {
        if start == 0 {
            return None;
        }
        let previous = line_start(text, start - 1);
        let other = &text[previous..start - 1];
        let shift = other.len() + 1;
        Some(Edit {
            range: previous..end,
            insert: format!("{block}\n{other}"),
            select: selection.start - shift..selection.end - shift,
        })
    }
}

/// Shift+Command+K.
pub fn delete_lines(text: &str, selection: Range<usize>) -> Edit {
    let start = line_start(text, selection.start);
    let end = line_end(text, selection.end);
    let range = if end < text.len() {
        start..end + 1
    } else {
        start.saturating_sub(1)..end
    };
    let cursor = range.start;
    Edit {
        range,
        insert: String::new(),
        select: cursor..cursor,
    }
}

/// Command+Return opens a line below without splitting this one.
pub fn blank_line(text: &str, at: usize) -> Edit {
    let start = line_start(text, at);
    let end = line_end(text, at);
    let line = &text[start..end];
    let indent = &line[..line.len() - line.trim_start().len()];
    let insert = format!("\n{indent}");
    let cursor = end + insert.len();
    Edit {
        range: end..end,
        insert,
        select: cursor..cursor,
    }
}

/// Tab and Shift+Tab indent the selected lines by two spaces.
pub fn indent(text: &str, selection: Range<usize>, outdent: bool) -> Edit {
    let start = line_start(text, selection.start);
    let end = line_end(text, selection.end);
    let mut first = 0isize;
    let mut total = 0isize;
    let lines: Vec<String> = text[start..end]
        .split('\n')
        .enumerate()
        .map(|(index, line)| {
            let changed = if outdent {
                let spaces = line.len() - line.trim_start_matches(' ').len();
                line[spaces.min(2)..].to_owned()
            } else {
                format!("  {line}")
            };
            let delta = changed.len() as isize - line.len() as isize;
            if index == 0 {
                first = delta;
            }
            total += delta;
            changed
        })
        .collect();
    let shift = |at: usize, delta: isize| at.saturating_add_signed(delta).max(start);
    let from = shift(selection.start, first);
    let to = if selection.is_empty() {
        from
    } else {
        shift(selection.end, total)
    };
    Edit {
        range: start..end,
        insert: lines.join("\n"),
        select: from..to,
    }
}

pub fn toggle_mark(text: &str, selection: Range<usize>, marker: &str) -> Edit {
    let Range { start, end } = selection;
    let size = marker.len();
    if text[..start].ends_with(marker) && text[end..].starts_with(marker) {
        return Edit {
            range: start - size..end + size,
            insert: text[start..end].to_owned(),
            select: start - size..end - size,
        };
    }
    Edit {
        range: start..end,
        insert: format!("{marker}{}{marker}", &text[start..end]),
        select: start + size..end + size,
    }
}

/// The editor context menu's Markdown commands.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Bold,
    Italic,
    Strike,
    Code,
    Link,
    Paragraph,
    H1,
    H2,
    H3,
    Bullet,
    Numbered,
    Task,
    Quote,
    Table,
    Rule,
    CodeBlock,
}

pub fn apply(text: &str, selection: Range<usize>, action: Action) -> Edit {
    let Range { start, end } = selection;
    let selected = &text[start..end];
    match action {
        Action::Bold => toggle_mark(text, selection, "**"),
        Action::Italic => toggle_mark(text, selection, "*"),
        Action::Strike => toggle_mark(text, selection, "~~"),
        Action::Code => toggle_mark(text, selection, "`"),
        Action::Link => {
            let url = start + selected.len() + 3;
            Edit {
                insert: format!("[{selected}](https://)"),
                select: url..url + 8,
                range: selection,
            }
        }
        Action::Table | Action::Rule | Action::CodeBlock => {
            let longest = selected
                .split(|c| c != '`')
                .map(str::len)
                .max()
                .unwrap_or(0);
            let fence = "`".repeat((longest + 1).max(3));
            let block = match action {
                Action::Table => "|  |  |\n| --- | --- |\n|  |  |".to_owned(),
                Action::Rule => "---".to_owned(),
                _ => format!("{fence}\n{selected}\n{fence}"),
            };
            let before = if start == 0 || text[..start].ends_with("\n\n") {
                ""
            } else if line_start(text, start) == start {
                "\n"
            } else {
                "\n\n"
            };
            let after = if end >= text.len() {
                "\n\n"
            } else if text[end..].starts_with("\n\n") {
                ""
            } else if line_end(text, end) == end {
                "\n"
            } else {
                "\n\n"
            };
            let cursor = start
                + before.len()
                + match action {
                    Action::CodeBlock => fence.len() + 1,
                    Action::Table => 2,
                    _ => block.len() + after.len(),
                };
            Edit {
                insert: format!("{before}{block}{after}"),
                select: cursor..cursor,
                range: selection,
            }
        }
        _ => {
            let first = line_start(text, start);
            let last = if end > start && line_start(text, end) == end {
                end - 1
            } else {
                end
            };
            let range = first..line_end(text, last);
            let prefix = match action {
                Action::H1 => "# ",
                Action::H2 => "## ",
                Action::H3 => "### ",
                Action::Bullet => "- ",
                Action::Task => "- [ ] ",
                Action::Quote => "> ",
                _ => "",
            };
            let insert = text[range.clone()]
                .split('\n')
                .enumerate()
                .map(|(index, line)| {
                    let body = &line[marker_length(line)..];
                    if action == Action::Numbered {
                        format!("{}. {body}", index + 1)
                    } else {
                        format!("{prefix}{body}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            Edit {
                select: first..first + insert.len(),
                insert,
                range,
            }
        }
    }
}

/// Fence each selected command separately, including commands that contain Markdown.
pub fn runbook(commands: &[String]) -> Option<String> {
    let mut body = String::new();
    for command in commands {
        if !rakit_core::history::storable(command) {
            return None;
        }
        let longest = command
            .split(|ch| ch != '`')
            .map(str::len)
            .max()
            .unwrap_or_default();
        let fence = "`".repeat((longest + 1).max(3));
        body.push_str(&format!("{fence}sh\n{command}\n{fence}\n\n"));
        if body.len() > 65536 {
            return None;
        }
    }
    (!body.is_empty()).then_some(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runbook_links_skip_code_and_preserve_multiline_commands() {
        let commands = [
            "pwd".to_owned(),
            "echo '```'\necho '[[private]]'".to_owned(),
        ];
        let body = runbook(&commands).unwrap() + "[[猫]] and `[[not a link]]`";
        let parsed = Document::parse(&body);
        assert_eq!(parsed.wiki.len(), 1);
        assert_eq!(&body[parsed.wiki[0].clone()], "[[猫]]");
        assert_eq!(
            parsed
                .shells
                .into_iter()
                .map(|(_, command)| command)
                .collect::<Vec<_>>(),
            commands
        );
        assert!(runbook(&[" secret".into()]).is_none());
        assert!(runbook(&vec!["x".repeat(8192); 8]).is_none());
        assert!(Document::parse("```python\nx\n```").shells.is_empty());
    }

    fn shown(text: &str, selection: Range<usize>) -> String {
        let document = Document::parse(text);
        let line = 0..line_end(text, 0);
        let (_, cuts) = document.runs(&line, Some(&selection));
        let mut out = String::new();
        let mut at = 0;
        for cut in cuts {
            out.push_str(&text[at..cut.range.start]);
            match cut.with {
                Replace::Hidden => {}
                Replace::Bullet => out.push('•'),
                Replace::Task(done) => out.push(if done { '☑' } else { '☐' }),
            }
            at = cut.range.end;
        }
        out.push_str(&text[at..line.end]);
        out
    }

    #[test]
    fn inline_styles_cross_lines_and_keep_nested_markers() {
        let text = "**first *nested*\nsecond**\n\nafter";
        let document = Document::parse(text);
        let start = text.find("second").unwrap();
        let (runs, cuts) = document.runs(&(start..start + 8), Some(&(text.len()..text.len())));
        assert!(runs[0].1.bold && !runs[0].1.italic);
        assert_eq!(cuts[0].range, start + 6..start + 8);
    }

    #[test]
    fn preview_hides_punctuation_away_from_the_cursor() {
        let away = |text: &str| {
            let text = format!("{text}\n\nx");
            shown(&text, text.len()..text.len())
        };
        assert_eq!(away("## Title"), "Title");
        assert_eq!(away("a **b** _c_ ~~d~~ `e`"), "a b c d e");
        assert_eq!(away("> quoted"), "quoted");
        assert_eq!(away("- item"), "• item");
        assert_eq!(away("- [x] done"), "☑ done");
        assert_eq!(away("- [ ]"), "☐");
        assert_eq!(shown("- [x] done", 10..10), "☑ done");
        assert_eq!(shown("**b**", 0..0), "**b**");
    }

    #[test]
    fn widgets_open_under_the_cursor_but_tables_stay() {
        let text = "```\ncode\n```\n\n| a |\n| - |\n| 1 |";
        let document = Document::parse(text);
        assert_eq!(document.widgets(&(100..100)).count(), 2);
        let inside: Vec<_> = document.widgets(&(5..5)).map(|block| block.kind).collect();
        assert_eq!(inside, [BlockKind::Table]);
    }

    fn after(text: &str, edit: Edit) -> String {
        let mut text = text.to_owned();
        text.replace_range(edit.range, &edit.insert);
        text
    }

    #[test]
    fn line_commands_and_list_markers_follow_codemirror() {
        assert_eq!(after("- a", delete_markup("- a", 2..2).unwrap()), "a");
        assert!(delete_markup("- a", 3..3).is_none());
        assert_eq!(
            after("1. a\n2. b\n2. c", renumber("1. a\n2. b\n2. c", 9).unwrap()),
            "1. a\n2. b\n3. c"
        );
        let down = move_lines("a\nb", 0..0, true, false).unwrap();
        assert_eq!(down.select, 2..2);
        assert_eq!(after("a\nb", down), "b\na");
        assert!(move_lines("a\nb", 0..0, false, false).is_none());
        assert_eq!(
            after("a", move_lines("a", 0..0, true, true).unwrap()),
            "a\na"
        );
        assert_eq!(after("a\nb\nc", delete_lines("a\nb\nc", 2..2)), "a\nc");
        assert_eq!(after("  ab", blank_line("  ab", 3)), "  ab\n  ");
    }

    #[test]
    fn images_autolinks_and_formulas_in_lists() {
        let text = "# ![alt](https://x/y.png) <https://a.example>\n\nx";
        assert_eq!(shown(text, text.len()..text.len()), "alt https://a.example");
        let list = "- $a$\n\nx";
        assert_eq!(Document::parse(list).widgets(&(8..8)).count(), 1);
    }

    #[test]
    fn enter_and_formatting_follow_markdown_structure() {
        assert_eq!(after("- a", newline("- a", 3..3)), "- a\n- ");
        assert_eq!(after("9. a", newline("9. a", 4..4)), "9. a\n10. ");
        assert_eq!(
            after("- [x] a", newline("- [x] a", 7..7)),
            "- [x] a\n- [ ] "
        );
        assert_eq!(after("- ", newline("- ", 2..2)), "");
        assert_eq!(after("# a", newline("# a", 3..3)), "# a\n");
        let bold = toggle_mark("a", 0..1, "**");
        assert_eq!(after("a", bold), "**a**");
        assert_eq!(after("**a**", toggle_mark("**a**", 2..3, "**")), "a");
        assert_eq!(
            after("# a\n> b", apply("# a\n> b", 0..7, Action::Numbered)),
            "1. a\n2. b"
        );
        assert_eq!(after("  x", indent("  x", 3..3, true)), "x");
        assert_eq!(after("x", apply("x", 1..1, Action::Rule)), "x\n\n---\n\n");
    }
}
