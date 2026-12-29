//! The editable result of a conflicted text file: where each conflict sits in the
//! text, and how edits move it. Pure, so it is tested without a repository.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    sync::Arc,
};

const HISTORY: usize = 256;

/// One conflict as each version has it. `text` is the marked block.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    pub text: String,
    pub ours: String,
    /// Absent when the markers carried no base section.
    pub base: Option<String>,
    pub theirs: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Ours,
    Theirs,
    /// Current, then incoming.
    Both,
    /// Incoming, then current.
    Reversed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Unresolved,
    Resolved(Choice),
    Edited,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub range: Range<usize>,
    pub block: Arc<Block>,
    /// An edit reached across the conflict's edge, so its range is no longer
    /// only this conflict. It can be edited by hand, but not accepted or reset.
    pub detached: bool,
}

impl Block {
    pub fn replacement(&self, choice: Choice) -> String {
        let join = |first: &str, second: &str| {
            let mut all = first.to_owned();
            // A side that ends the file may lack its newline.
            if !first.is_empty() && !second.is_empty() && !first.ends_with('\n') {
                all.push_str(if self.text.contains("\r\n") {
                    "\r\n"
                } else {
                    "\n"
                });
            }
            all + second
        };
        match choice {
            Choice::Ours => self.ours.clone(),
            Choice::Theirs => self.theirs.clone(),
            Choice::Both => join(&self.ours, &self.theirs),
            Choice::Reversed => join(&self.theirs, &self.ours),
        }
    }

    fn status(&self, text: &str) -> Status {
        if text == self.text || has_markers(text) || self.has_separator(text) {
            return Status::Unresolved;
        }
        [Choice::Ours, Choice::Theirs, Choice::Both, Choice::Reversed]
            .into_iter()
            .find(|choice| self.replacement(*choice) == text)
            .map_or(Status::Edited, Status::Resolved)
    }
}

impl Block {
    /// A base or middle marker left behind, which neither side holds itself.
    fn has_separator(&self, text: &str) -> bool {
        let own = |line: &str| {
            [Some(&self.ours), Some(&self.theirs), self.base.as_ref()]
                .into_iter()
                .flatten()
                .any(|side| side.lines().any(|held| held == line))
        };
        text.lines()
            .any(|line| (line == "=======" || is_marker(line, '|')) && !own(line))
    }
}

/// Whether a line still opens or closes a conflict.
pub fn has_markers(text: &str) -> bool {
    text.split('\n')
        .any(|line| is_marker(line, '<') || is_marker(line, '>'))
}

fn is_marker(line: &str, mark: char) -> bool {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let rest = line.trim_start_matches(mark);
    line.len() - rest.len() == 7 && (rest.is_empty() || rest.starts_with(' '))
}

/// The conflicts marked in `text` with Git's standard markers. `None` when the
/// markers are nested, unterminated or ambiguous.
pub fn marked(text: &str) -> Option<Vec<Region>> {
    enum At {
        Outside,
        Ours,
        Base,
        Theirs,
    }
    let mut at = At::Outside;
    let mut regions = Vec::new();
    let mut block = Block::default();
    let (mut start, mut offset) = (0, 0);
    for line in text.split_inclusive('\n') {
        let bare = line.strip_suffix('\n').unwrap_or(line);
        let end = offset + line.len();
        let separator = bare.strip_suffix('\r').unwrap_or(bare) == "=======";
        match at {
            At::Outside if is_marker(bare, '<') => {
                (at, start) = (At::Ours, offset);
                block = Block::default();
            }
            At::Outside if is_marker(bare, '>') => return None,
            At::Outside => {}
            _ if is_marker(bare, '<') => return None,
            At::Ours if is_marker(bare, '|') => {
                at = At::Base;
                block.base = Some(String::new());
            }
            At::Ours | At::Base if separator => at = At::Theirs,
            At::Theirs if separator => return None,
            At::Theirs if is_marker(bare, '>') => {
                at = At::Outside;
                block.text = text[start..end].to_owned();
                regions.push(Region {
                    range: start..end,
                    block: Arc::new(std::mem::take(&mut block)),
                    detached: false,
                });
            }
            _ if is_marker(bare, '>') => return None,
            At::Ours => block.ours.push_str(line),
            At::Base => block.base.get_or_insert_default().push_str(line),
            At::Theirs => block.theirs.push_str(line),
        }
        offset = end;
    }
    matches!(at, At::Outside).then_some(regions)
}

/// The result text and its conflicts, kept in step with edits, undo and redo.
#[derive(Clone, Default)]
pub struct Document {
    pub text: String,
    pub regions: Vec<Region>,
    /// Conflicts of earlier texts, so undo and redo restore them exactly.
    seen: Vec<(u64, Vec<Region>)>,
}

impl Document {
    pub fn new(text: String, regions: Vec<Region>) -> Self {
        let mut document = Self {
            text,
            regions,
            seen: Vec::new(),
        };
        document.remember();
        document
    }

    pub fn status(&self, index: usize) -> Option<Status> {
        let region = self.regions.get(index)?;
        let text = self.text.get(region.range.clone())?;
        Some(region.block.status(text))
    }

    pub fn unresolved(&self) -> usize {
        (0..self.regions.len())
            .filter(|index| self.status(*index) == Some(Status::Unresolved))
            .count()
    }

    fn remember(&mut self) {
        let key = key(&self.text);
        self.seen.retain(|(seen, _)| *seen != key);
        if self.seen.len() >= HISTORY {
            self.seen.remove(0);
        }
        self.seen.push((key, self.regions.clone()));
    }

    /// Replace bytes `start..old_end` with `new`, as an editor reports an edit.
    pub fn edit(&mut self, start: usize, old_end: usize, new: &str) -> bool {
        if self.text.get(start..old_end).is_none() {
            return false;
        }
        self.text.replace_range(start..old_end, new);
        let new_end = start + new.len();
        for region in &mut self.regions {
            let Range { start: s, end: e } = region.range.clone();
            let outside = old_end <= s || start >= e;
            let inside = s <= start && old_end <= e;
            region.detached |= !outside && !inside;
            // An insertion at a region's start belongs to it; one at its end does not.
            region.range = if old_end < s || (old_end == s && start < old_end) {
                s - old_end + new_end..e - old_end + new_end
            } else if start > e || (start == e && s != e) {
                s..e
            } else {
                let end = if old_end <= e {
                    e - old_end + new_end
                } else {
                    new_end
                };
                s.min(start)..end
            };
        }
        self.restore();
        true
    }

    fn restore(&mut self) {
        let key = key(&self.text);
        if let Some((_, regions)) = self.seen.iter().find(|(seen, _)| *seen == key) {
            self.regions.clone_from(regions);
        }
        self.remember();
    }

    /// Start over from another text and its conflicts; undo leads back.
    pub fn load(&mut self, other: &Document) {
        self.text.clone_from(&other.text);
        self.regions.clone_from(&other.regions);
        self.remember();
    }

    /// Put `new` in place of conflict `index`. Returns the replaced byte range, for
    /// the editor to apply the same change.
    pub fn replace(&mut self, index: usize, new: &str) -> Option<Range<usize>> {
        let region = self.regions.get(index).filter(|region| !region.detached)?;
        let old = region.range.clone();
        self.text.get(old.clone())?;
        self.text.replace_range(old.clone(), new);
        let new_end = old.start + new.len();
        for (at, region) in self.regions.iter_mut().enumerate() {
            if at == index {
                region.range = old.start..new_end;
            } else if at > index {
                let Range { start, end } = region.range.clone();
                region.range =
                    start.max(old.end) - old.end + new_end..end.max(old.end) - old.end + new_end;
            }
        }
        self.remember();
        Some(old)
    }
}

fn key(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "a\n<<<<<<< x\nours 1\n=======\ntheirs 1\n>>>>>>> y\nb\n\
                        <<<<<<< x\nours 2\n||||||| base\nbase 2\n=======\n>>>>>>> y\nc\n";

    fn document() -> Document {
        Document::new(TEXT.into(), marked(TEXT).unwrap())
    }

    fn resolve(document: &mut Document, index: usize, choice: Choice) {
        let new = document.regions[index].block.replacement(choice);
        document.replace(index, &new).unwrap();
    }

    #[test]
    fn reads_marked_conflicts() {
        let found = marked(TEXT).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].block.ours, "ours 1\n");
        assert_eq!(found[0].block.theirs, "theirs 1\n");
        assert_eq!(found[0].block.base, None);
        assert_eq!(found[1].block.base.as_deref(), Some("base 2\n"));
        assert_eq!(found[1].block.theirs, "");
    }

    #[test]
    fn refuses_ambiguous_markers() {
        for text in [
            "<<<<<<< a\nx\n",
            ">>>>>>> a\n",
            "<<<<<<< a\n<<<<<<< b\n=======\n>>>>>>> c\n",
            "<<<<<<< a\n=======\n=======\n>>>>>>> c\n",
            "<<<<<<< a\nx\n>>>>>>> c\n",
        ] {
            assert_eq!(marked(text), None, "{text:?}");
        }
        assert_eq!(marked("Title\n=======\n").map(|r| r.len()), Some(0));
    }

    #[test]
    fn resolving_moves_later_conflicts() {
        let mut document = document();
        assert_eq!(document.unresolved(), 2);
        resolve(&mut document, 0, Choice::Both);
        assert_eq!(document.status(0), Some(Status::Resolved(Choice::Both)));
        assert_eq!(document.status(1), Some(Status::Unresolved));
        resolve(&mut document, 1, Choice::Theirs);
        assert_eq!(document.text, "a\nours 1\ntheirs 1\nb\nc\n");
        assert_eq!(document.unresolved(), 0);
        // Reset puts the marked block back, even where nothing was left of it.
        let block = document.regions[1].block.text.clone();
        document.replace(1, &block).unwrap();
        assert_eq!(document.status(1), Some(Status::Unresolved));
        assert!(document.text.ends_with(&format!("b\n{block}c\n")));
    }

    #[test]
    fn typed_edits_and_their_undo_keep_conflicts_in_place() {
        let mut document = document();
        let original = document.clone();
        let at = document.regions[1].range.clone();
        assert!(document.edit(0, 0, "// head\n"));
        assert_eq!(document.regions[1].range, at.start + 8..at.end + 8);
        assert!(document.edit(0, 8, ""));
        assert_eq!(document.regions, original.regions);
        // Deleting across a whole block and undoing it restores the same ranges.
        let range = document.regions[0].range.clone();
        let removed = document.text[range.start - 2..range.end + 2].to_owned();
        assert!(document.edit(range.start - 2, range.end + 2, ""));
        assert!(document.edit(range.start - 2, range.start - 2, &removed));
        assert_eq!(document.regions, original.regions);
        assert!(!document.edit(5, 100_000, ""));
    }

    #[test]
    fn manual_edit_resolves_once_markers_are_gone() {
        let mut document = document();
        let range = document.regions[0].range.clone();
        assert!(document.edit(range.start, range.end, "mine\n"));
        assert_eq!(document.status(0), Some(Status::Edited));
        assert_eq!(document.unresolved(), 1);
        assert!(has_markers(&document.text));
    }

    #[test]
    fn an_edit_across_a_conflict_edge_stops_accepting_it() {
        let mut document = document();
        let original = document.clone();
        // Select all and type: no conflict may claim the whole file.
        let length = document.text.len();
        let text = document.text.clone();
        assert!(document.edit(0, length, "mine\n"));
        assert!(document.regions.iter().all(|region| region.detached));
        assert_eq!(document.replace(0, "theirs\n"), None);
        assert_eq!(document.text, "mine\n");
        // Undo gives the conflicts back.
        assert!(document.edit(0, 5, &text));
        assert_eq!(document.regions, original.regions);
        let range = document.regions[0].range.clone();
        assert!(document.edit(range.start - 2, range.start + 3, "x"));
        assert!(document.regions[0].detached && !document.regions[1].detached);
    }

    #[test]
    fn starting_over_can_be_undone() {
        let mut document = document();
        let before = document.clone();
        document.load(&Document::new("clean\n".into(), Vec::new()));
        assert_eq!(document.unresolved(), 0);
        assert!(document.edit(0, 6, &before.text));
        assert_eq!(document.regions, before.regions);
    }

    #[test]
    fn a_side_without_a_final_newline_keeps_both_on_their_own_lines() {
        let block = Block {
            text: "<<<<<<< a\r\n".into(),
            ours: "one".into(),
            theirs: "two".into(),
            base: None,
        };
        assert_eq!(block.replacement(Choice::Both), "one\r\ntwo");
        assert_eq!(block.replacement(Choice::Reversed), "two\r\none");
    }
}
