use super::*;
use gpui_kit::component::ActiveTheme as _;
use std::sync::LazyLock;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

/// Highlight names per row, for the original and the changed side.
pub(in crate::git) type Syntax = Vec<[Vec<(Range<usize>, &'static str)>; 2]>;

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

fn syntax_for(language: &str) -> Option<&'static SyntaxReference> {
    let token = match language {
        "text" => return None,
        "make" => "Makefile",
        "javascript" => "js",
        "typescript" => "ts",
        "markdown" => "md",
        other => other,
    };
    SYNTAXES.find_syntax_by_token(token)
}

fn name(scope: Scope) -> Option<&'static str> {
    let scope = scope.build_string();
    let is = |prefix: &str| scope.starts_with(prefix);
    Some(if is("punctuation.definition") {
        return None;
    } else if is("comment") {
        "comment"
    } else if is("string") {
        "string"
    } else if is("constant") {
        "number"
    } else if is("storage.type.numeric") || is("storage.type.primitive") {
        "type"
    } else if is("keyword.operator") {
        return None;
    } else if is("keyword") || is("storage") || is("variable.language") {
        "keyword"
    } else if is("entity.name.function")
        || is("support.function")
        || is("support.macro")
        || is("variable.function")
    {
        "function"
    } else if is("entity.name.tag") {
        "tag"
    } else if is("entity.other.attribute-name") {
        "attribute"
    } else if is("entity.name") || is("support.type") || is("support.class") {
        "type"
    } else {
        return None;
    })
}

struct Parser {
    state: ParseState,
    scopes: ScopeStack,
}

impl Parser {
    fn new(syntax: &SyntaxReference) -> Self {
        Self {
            state: ParseState::new(syntax),
            scopes: ScopeStack::new(),
        }
    }

    fn line(&mut self, text: &str) -> Vec<(Range<usize>, &'static str)> {
        let mut found: Vec<(Range<usize>, &'static str)> = Vec::new();
        // Minified lines would stall the regex engine.
        if text.len() > 2048 {
            return found;
        }
        let line = format!("{text}\n");
        let Ok(operations) = self.state.parse_line(&line, &SYNTAXES) else {
            return found;
        };
        let mut start = 0;
        let ends = operations.iter().map(|(at, op)| (*at, Some(op)));
        for (end, operation) in ends.chain([(text.len(), None)]) {
            let end = end.min(text.len());
            if start < end
                && let Some(name) = self.scopes.scopes.iter().rev().find_map(|s| name(*s))
            {
                found.push((start..end, name));
            }
            start = start.max(end);
            if let Some(operation) = operation {
                let _ = self.scopes.apply(operation);
            }
        }
        found
    }
}

/// Colors both sides of a diff. A hunk starts fresh: the lines before it are unknown.
pub(in crate::git) fn highlight(rows: &[Row], language: &str) -> Syntax {
    let Some(syntax) = syntax_for(language) else {
        return Vec::new();
    };
    let mut parsers = [Parser::new(syntax), Parser::new(syntax)];
    let mut expected = [1; 2];
    rows.iter()
        .map(|row| {
            let Row::Lines(old, new) = row else {
                return Default::default();
            };
            let mut found: [Vec<(Range<usize>, &'static str)>; 2] = Default::default();
            for (side, cell) in [old, new].into_iter().enumerate() {
                if let Some(cell) = cell {
                    if cell.line != expected[side] {
                        parsers[side] = Parser::new(syntax);
                    }
                    expected[side] = cell.line + 1;
                    found[side] = parsers[side].line(&cell.text);
                }
            }
            found
        })
        .collect()
}

/// The same for a file shown whole, on the changed side.
pub(in crate::git) fn highlight_plain(lines: &[SharedString], language: &str) -> Syntax {
    let Some(syntax) = syntax_for(language) else {
        return Vec::new();
    };
    let mut parser = Parser::new(syntax);
    lines
        .iter()
        .map(|line| [Vec::new(), parser.line(line)])
        .collect()
}

/// Theme styles for the highlight names of one line.
pub(in crate::git) fn styles(
    names: Option<&[(Range<usize>, &'static str)]>,
    cx: &App,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let theme = &cx.theme().highlight_theme;
    names
        .unwrap_or_default()
        .iter()
        .filter_map(|(range, name)| Some((range.clone(), theme.style(name)?)))
        .collect()
}
