use regex::{Regex, RegexBuilder};
use std::{ops::Range, sync::LazyLock};

fn is_word_char(c: char) -> bool {
    !c.is_whitespace() && !"\"'`()[]{}<>|;,".contains(c)
}

/// The word around `byte`, keeping paths and URLs whole.
pub(super) fn word(text: &str, byte: usize) -> Range<usize> {
    let byte = byte.min(text.len());
    let start = text.get(..byte).map_or(0, |head| {
        head.char_indices()
            .rev()
            .take_while(|(_, c)| is_word_char(*c))
            .last()
            .map_or(byte, |(at, _)| at)
    });
    let end = text.get(byte..).map_or(byte, |tail| {
        tail.char_indices()
            .find(|(_, c)| !is_word_char(*c))
            .map_or(text.len(), |(at, _)| byte + at)
    });
    start..end
}

/// Warp's default word separators, as RaKit ports them.
const SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?«»";

/// The word around `byte` when Smart Select is off; `allow` lists characters kept inside words.
fn plain_word(text: &str, byte: usize, allow: &str) -> Range<usize> {
    let part = |c: char| !c.is_whitespace() && (!SEPARATORS.contains(c) || allow.contains(c));
    let (head, tail) = text.split_at(byte);
    let start = head
        .char_indices()
        .rev()
        .take_while(|(_, c)| part(*c))
        .last()
        .map_or(byte, |(at, _)| at);
    let end = tail
        .char_indices()
        .find(|(_, c)| !part(*c))
        .map_or(text.len(), |(at, _)| byte + at);
    start..end
}

/// URL, e-mail, number, path and dotted name, tried in this order.
static SMART: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let word = r"\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\x{200c}\x{200d}";
    [
        r"[a-z][a-z\d.-]*://(([W.-]+(:[W.-]+)?@)?([W-]+((\.[W-]+)+)|(\[[:\da-f]+\]))(:\d{1,5})?)?([W.,@?^=%&:/~+#-]*[W@?^=%&/~+#-])?",
        r"[W\d!#$%&'*+\-/=?^\x60{|}~.]+@[a-z\d-]+\.[a-z\d.-]+[a-z\d-]",
        r"-?\d(\.\d+)?(e[+-]?\d+)",
        r"(~|\b[a-z]:|[W.*-]+)?[/\\][/\\W.*-]*",
        r"[W]+([.-][W]+)*",
    ]
    .iter()
    .map(|pattern| {
        RegexBuilder::new(&pattern.replace('W', word))
            .case_insensitive(true)
            .build()
            .expect("Smart Select pattern")
    })
    .collect()
});

/// What a double-click takes. Smart Select keeps whole URLs, paths and numbers.
pub(in crate::pane) fn double_click(
    text: &str,
    byte: usize,
    smart: bool,
    allow: &str,
) -> Range<usize> {
    let mut byte = byte.min(text.len());
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    if !smart {
        return plain_word(text, byte, allow);
    }
    let base = plain_word(text, byte, "");
    // Matching stays within the run of non-space text, at most 1,000 characters a side.
    let start = text[..byte]
        .char_indices()
        .rev()
        .take(1000)
        .take_while(|(_, c)| !c.is_whitespace())
        .last()
        .map_or(byte, |(at, _)| at);
    let end = text[byte..]
        .char_indices()
        .take(1000)
        .take_while(|(_, c)| !c.is_whitespace())
        .last()
        .map_or(byte, |(at, c)| byte + at + c.len_utf8());
    for pattern in SMART.iter() {
        for found in pattern.find_iter(&text[start..end]) {
            let (from, to) = (start + found.start(), start + found.end());
            if from <= byte && byte < to {
                return base.start.min(from)..base.end.max(to);
            }
        }
    }
    base
}

/// The web links of a line.
pub(in crate::pane) fn links(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    for scheme in ["http://", "https://"] {
        let mut end = 0;
        for (start, _) in text.match_indices(scheme) {
            if start >= end {
                let rest = &text[start..];
                let delimiter = rest
                    .find(|c: char| c.is_whitespace() || "\"'`<>".contains(c))
                    .unwrap_or(rest.len());
                let link = rest[..delimiter].trim_end_matches(['.', ',', ')', ']', ':', ';']);
                end = start + link.len();
            }
            if end > start + scheme.len() {
                found.push(start..end);
            }
        }
    }
    found.sort_by_key(|range| range.start);
    found
}

pub(super) fn path_word(text: &str, byte: usize) -> Option<Range<usize>> {
    let found = word(text, byte);
    // Between words, `word` reaches back to the one before.
    let on_word = text
        .get(byte..)
        .and_then(|tail| tail.chars().next())
        .is_some_and(is_word_char);
    let link = links(text).iter().any(|link| link.contains(&byte));
    (on_word && !link).then_some(found)
}

/// `path:line:column` as compilers print it, without the position.
pub(super) fn path_of(token: &str) -> &str {
    let mut path = token.trim_end_matches([':', '.']);
    while let Some((head, tail)) = path.rsplit_once(':') {
        if tail.is_empty() || !tail.bytes().all(|b| b.is_ascii_digit()) {
            break;
        }
        path = head;
    }
    path
}
