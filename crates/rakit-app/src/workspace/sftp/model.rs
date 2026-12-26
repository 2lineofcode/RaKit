//! Sorting, selection and formatting, ported from RaKit src/features/ssh/sftpModel.ts.

use rakit_core::i18n::{Language, language, t};
use rakit_ssh::sftp::Entry;
use std::{cmp::Ordering, collections::HashSet};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Sort {
    Name,
    Size,
    Modified,
}

/// Case-insensitive order that compares digit runs as numbers.
fn natural(a: &str, b: &str) -> Ordering {
    let mut a = a.chars().flat_map(char::to_lowercase).peekable();
    let mut b = b.chars().flat_map(char::to_lowercase).peekable();
    fn digits(chars: &mut std::iter::Peekable<impl Iterator<Item = char>>) -> String {
        let mut out = String::new();
        while let Some(c) = chars.next_if(char::is_ascii_digit) {
            out.push(c);
        }
        out.trim_start_matches('0').to_owned()
    }
    loop {
        return match (a.peek().copied(), b.peek().copied()) {
            (None, None) => Ordering::Equal,
            (None, _) => Ordering::Less,
            (_, None) => Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (x, y) = (digits(&mut a), digits(&mut b));
                match x.len().cmp(&y.len()).then_with(|| x.cmp(&y)) {
                    Ordering::Equal => continue,
                    other => other,
                }
            }
            (Some(x), Some(y)) if x == y => {
                a.next();
                b.next();
                continue;
            }
            (Some(x), Some(y)) => x.cmp(&y),
        };
    }
}

/// Indexes of the visible entries, folders first.
pub(super) fn sorted(
    entries: &[Entry],
    query: &str,
    sort: Sort,
    descending: bool,
    hidden: bool,
) -> Vec<usize> {
    let needle = query.to_lowercase();
    let mut rows: Vec<usize> = (0..entries.len())
        .filter(|&i| {
            let name = &entries[i].name;
            (hidden || !name.starts_with('.')) && name.to_lowercase().contains(&needle)
        })
        .collect();
    rows.sort_by(|&a, &b| {
        let (a, b) = (&entries[a], &entries[b]);
        (b.kind == "folder")
            .cmp(&(a.kind == "folder"))
            .then_with(|| {
                let order = match sort {
                    Sort::Name => Ordering::Equal,
                    Sort::Size => a.size.cmp(&b.size),
                    Sort::Modified => a.modified.cmp(&b.modified),
                }
                .then_with(|| natural(&a.name, &b.name));
                if descending { order.reverse() } else { order }
            })
    });
    rows
}

/// The selection after a click or key on `name`.
pub(super) fn selection(
    names: &[&str],
    selected: &HashSet<String>,
    name: &str,
    anchor: Option<&str>,
    toggle: bool,
    range: bool,
) -> HashSet<String> {
    let at = |wanted: &str| names.iter().position(|other| *other == wanted);
    if range && let Some(a) = anchor.and_then(at) {
        return match at(name) {
            Some(b) => names[a.min(b)..=a.max(b)]
                .iter()
                .map(|name| name.to_string())
                .collect(),
            None => selected.clone(),
        };
    }
    if toggle {
        let mut next = selected.clone();
        if !next.remove(name) {
            next.insert(name.to_owned());
        }
        next
    } else {
        HashSet::from([name.to_owned()])
    }
}

pub(super) fn join(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

pub(super) fn parent(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".into(),
        Some(end) => path[..end].into(),
    }
}

fn decimal(value: String) -> String {
    if language() == Language::Indonesian {
        value.replace('.', ",")
    } else {
        value
    }
}

pub(super) fn size(size: Option<u64>) -> String {
    let Some(size) = size else {
        return "—".into();
    };
    if size < 1024 {
        return format!("{size} B");
    }
    let mut value = size as f64 / 1024.;
    let mut unit = 0;
    let units = ["KiB", "MiB", "GiB", "TiB"];
    while value >= 1024. && unit < units.len() - 1 {
        value /= 1024.;
        unit += 1;
    }
    let value = format!("{value:.1}");
    format!(
        "{} {}",
        decimal(value.trim_end_matches(".0").into()),
        units[unit]
    )
}

/// `Dec 25, 26` in local time.
pub(super) fn date(seconds: Option<u64>) -> String {
    let Some(seconds) = seconds else {
        return "—".into();
    };
    let time = seconds as libc::time_t;
    // SAFETY: both pointers are valid for the duration of the call.
    let parts = unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&time, &mut parts).is_null() {
            return "—".into();
        }
        parts
    };
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let indonesian = [
        "Jan", "Feb", "Mar", "Apr", "Mei", "Jun", "Jul", "Agu", "Sep", "Okt", "Nov", "Des",
    ];
    let (month, day, year) = (
        parts.tm_mon.clamp(0, 11) as usize,
        parts.tm_mday,
        parts.tm_year.rem_euclid(100),
    );
    if language() == Language::Indonesian {
        format!("{day} {} {year:02}", indonesian[month])
    } else {
        format!("{} {day}, {year:02}", months[month])
    }
}

/// Translate a message that came back from `rakit_ssh` or the SSH vault.
pub(super) fn message(text: &str) -> String {
    const KNOWN: &[&str] = &[
        "A file or folder with this name already exists.",
        "Choose a saved SSH host.",
        "Choose a destination outside the source.",
        "Confirm replacing existing files first.",
        "Connect to an SFTP host first.",
        "Destination changed during transfer. Prepare the transfer again.",
        "Destination changed during transfer. Try again.",
        "Destination has a different file type. Rename it first.",
        "Destination size cannot be verified.",
        "Destination verification timed out.",
        "Enter a filename without slashes or control characters (255 bytes maximum).",
        "File or folder not found.",
        "File size is unavailable.",
        "Invalid SFTP response.",
        "Invalid SSH endpoint.",
        "Invalid SSH username.",
        "Invalid file action.",
        "Invalid file path.",
        "Invalid transfer action.",
        "Local file operation failed. Check permissions and available space.",
        "Operation is too large (10,000 items or 32 levels maximum).",
        "SFTP connection closed. Check host key and authentication in Terminal.",
        "SFTP connection closed.",
        "SFTP is busy. Try again shortly.",
        "SFTP operation failed.",
        "SFTP operation is unsupported.",
        "SFTP request timed out.",
        "SFTP unavailable.",
        "SFTP version 3 is required.",
        "SFTP worker failed.",
        "SSH host not found.",
        "Select a local folder first.",
        "Select up to 200 items at once.",
        "Source changed since preview. Prepare the transfer again.",
        "The SSH host list could not be read.",
        "Transfer cancelled.",
        "Transfer exceeds 1 TiB.",
        "Transfer not found.",
        "Transfer plan is too large.",
        "Transfer preview expired. Try again.",
        "Transfer queue is full. Clear finished transfers first.",
        "Unable to read local file.",
        "Unable to start SFTP.",
        "Unable to write local file. Check available space.",
    ];
    KNOWN
        .iter()
        .find(|known| **known == text)
        .map_or_else(|| text.to_owned(), |known| t(known).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_ranges_and_orders_numbers() {
        assert_eq!(natural("a2", "A10"), Ordering::Less);
        let names = ["a", "b", "c"];
        let range = selection(&names, &HashSet::new(), "c", Some("a"), false, true);
        assert_eq!(range.len(), 3);
        assert_eq!(parent("/a"), "/");
        assert_eq!(join("/", "a"), "/a");
    }
}
