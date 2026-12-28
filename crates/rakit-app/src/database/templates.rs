//! Built-in SQLite completion templates from RaKit's sqlCompletion.ts.

use gpui::Context;
use gpui_kit::component::input::{EditorState, InputEdit, InputEditsEvent, Rope};
use std::{cell::RefCell, ops::Range};

const TEMPLATES: &[(&str, &str, &str)] = &[
    ("sel", "Select all columns", "SELECT *\nFROM ${1:table};"),
    (
        "selw",
        "Select with a filter",
        "SELECT *\nFROM ${1:table}\nWHERE ${2:condition};",
    ),
    (
        "selc",
        "Select specific columns",
        "SELECT ${1:columns}\nFROM ${2:table};",
    ),
    (
        "selcw",
        "Select columns with a filter",
        "SELECT ${1:columns}\nFROM ${2:table}\nWHERE ${3:condition};",
    ),
    (
        "selj",
        "Select with a join",
        "SELECT ${1:columns}\nFROM ${2:left_table}\nJOIN ${3:right_table} ON ${4:condition};",
    ),
    (
        "selg",
        "Group and count rows",
        "SELECT ${1:column}, COUNT(*)\nFROM ${2:table}\nGROUP BY $1;",
    ),
    ("count", "Count rows", "SELECT COUNT(*)\nFROM ${1:table};"),
    (
        "ins",
        "Insert a row",
        "INSERT INTO ${1:table} (${2:columns})\nVALUES (${3:values});",
    ),
    (
        "upd",
        "Update matching rows",
        "UPDATE ${1:table}\nSET ${2:column} = ${3:value}\nWHERE ${4:condition};",
    ),
    (
        "del",
        "Delete matching rows",
        "DELETE FROM ${1:table}\nWHERE ${2:condition};",
    ),
    (
        "cte",
        "Common table expression",
        "WITH ${1:name} AS (\n\t${2:SELECT ...}\n)\nSELECT * FROM $1;",
    ),
    ("explain", "Explain a query", "EXPLAIN ${1:SELECT ...};"),
];

struct Expansion {
    text: String,
    fields: Vec<Vec<Range<usize>>>,
}

fn expand(mut template: &str) -> Expansion {
    let mut text = String::new();
    let mut fields: Vec<Vec<Range<usize>>> = Vec::new();
    while let Some((prefix, rest)) = template.split_once('$') {
        text.push_str(prefix);
        let (index, value, tail) = if let Some(rest) = rest.strip_prefix('{') {
            let (field, tail) = rest.split_once('}').expect("closed template field");
            let (index, value) = field.split_once(':').expect("template field with default");
            (
                index.parse::<usize>().expect("numeric template field") - 1,
                value.to_owned(),
                tail,
            )
        } else {
            let (number, tail) = rest.split_at(1);
            let index = number.parse::<usize>().expect("numeric template link") - 1;
            let value = text[fields[index][0].clone()].to_owned();
            (index, value, tail)
        };
        let start = text.len();
        text.push_str(&value);
        if fields.len() <= index {
            fields.resize_with(index + 1, Vec::new);
        }
        fields[index].push(start..text.len());
        template = tail;
    }
    text.push_str(template);
    Expansion { text, fields }
}

struct Offered {
    range: Range<usize>,
    items: Vec<Expansion>,
}

struct Active {
    fields: Vec<Vec<Range<usize>>>,
    index: usize,
    end: usize,
}

impl Active {
    fn apply(&mut self, edit: InputEdit) -> bool {
        let changed = edit.start_byte..edit.old_end_byte;
        let delta = edit.new_end_byte as isize - edit.old_end_byte as isize;
        if !self.fields[self.index]
            .iter()
            .any(|range| range.start <= changed.start && changed.end <= range.end)
        {
            return false;
        }
        for range in self.fields.iter_mut().flatten() {
            if range.start <= changed.start && changed.end <= range.end {
                range.end = range.end.saturating_add_signed(delta);
            } else if range.start >= changed.end {
                range.start = range.start.saturating_add_signed(delta);
                range.end = range.end.saturating_add_signed(delta);
            }
        }
        self.end = self.end.saturating_add_signed(delta);
        true
    }

    fn select(&self, editor: &mut EditorState, cx: &mut Context<EditorState>) {
        editor.set_selections(
            self.fields[self.index]
                .iter()
                .cloned()
                .map(|range| (range, false))
                .collect(),
            cx,
        );
    }
}

#[derive(Default)]
pub(super) struct Session {
    offered: RefCell<Option<Offered>>,
    active: RefCell<Option<Active>>,
}

impl Session {
    pub(super) fn offer(
        &self,
        range: Range<usize>,
        prefix: &str,
    ) -> Vec<(&'static str, &'static str, String)> {
        let mut offered = self.offered.borrow_mut();
        *offered = None;
        if self.active.borrow().is_some() {
            return Vec::new();
        }
        let mut items = Vec::new();
        let matches = TEMPLATES
            .iter()
            .filter(|(name, _, _)| name.starts_with(prefix))
            .map(|&(name, detail, source)| {
                let expansion = expand(source);
                items.push((name, detail, expansion.text.clone()));
                expansion
            })
            .collect();
        *offered = Some(Offered {
            range,
            items: matches,
        });
        items
    }

    pub(super) fn changed(
        &self,
        editor: &mut EditorState,
        event: &InputEditsEvent,
        cx: &mut Context<EditorState>,
    ) {
        let mut active = self.active.borrow_mut();
        if let Some(session) = active.as_mut() {
            if !event.edits().iter().all(|(edit, _)| session.apply(*edit)) {
                *active = None;
            }
            return;
        }
        let mut pending = self.offered.borrow_mut();
        let Some(offered) = pending.as_ref() else {
            return;
        };
        let [(edit, text)] = event.edits() else {
            *pending = None;
            return;
        };
        // Autocompletion can be requested before the triggering edit notification arrives.
        if edit.start_byte >= offered.range.start
            && edit.new_end_byte == offered.range.end
            && edit.old_end_byte <= offered.range.end
        {
            return;
        }
        let Some(expansion) = pending
            .take()
            .and_then(|offered| accepted(offered, *edit, text))
        else {
            return;
        };
        let mut session = Active {
            fields: expansion.fields,
            index: 0,
            end: edit.new_end_byte,
        };
        for field in session.fields.iter_mut().flatten() {
            field.start += edit.start_byte;
            field.end += edit.start_byte;
        }
        session.select(editor, cx);
        *active = Some(session);
    }

    pub(super) fn step(
        &self,
        editor: &mut EditorState,
        backwards: bool,
        cx: &mut Context<EditorState>,
    ) -> bool {
        let mut active = self.active.borrow_mut();
        let Some(session) = active.as_mut() else {
            return false;
        };
        if !editor.selections().iter().all(|(selection, _)| {
            session.fields[session.index]
                .iter()
                .any(|field| field.start <= selection.start && selection.end <= field.end)
        }) {
            *active = None;
            return false;
        }
        let next = if backwards {
            session.index.saturating_sub(1)
        } else {
            session.index + 1
        };
        if next == session.fields.len() {
            editor.set_selected_range(session.end..session.end, cx);
            *active = None;
        } else {
            session.index = next;
            session.select(editor, cx);
        }
        true
    }

    pub(super) fn clear(&self) {
        self.offered.borrow_mut().take();
        self.active.borrow_mut().take();
    }
}

fn accepted(offered: Offered, edit: InputEdit, text: &Rope) -> Option<Expansion> {
    if offered.range != (edit.start_byte..edit.old_end_byte) {
        return None;
    }
    let inserted = text.slice(edit.start_byte..edit.new_end_byte).to_string();
    offered.items.into_iter().find(|item| item.text == inserted)
}

#[cfg(test)]
mod tests {
    use super::{Active, expand};
    use gpui_kit::component::input::{InputEdit, Point};

    #[test]
    fn links_follow_edits_at_both_occurrences() {
        let expanded = expand("SELECT ${1:column} FROM ${2:table} GROUP BY $1;");
        assert_eq!(expanded.text, "SELECT column FROM table GROUP BY column;");
        let mut session = Active {
            fields: expanded.fields,
            index: 0,
            end: expanded.text.len(),
        };
        for range in session.fields[0].clone().into_iter().rev() {
            let point = Point::new(0, 0);
            assert!(session.apply(InputEdit {
                start_byte: range.start,
                old_end_byte: range.end,
                new_end_byte: range.start + 2,
                start_position: point,
                old_end_position: point,
                new_end_position: point,
            }));
        }
        assert_eq!(session.fields[0], [7..9, 30..32]);
        assert_eq!(
            session.fields[1].as_slice(),
            std::slice::from_ref(&(15..20))
        );
        assert_eq!(session.end, 33);
    }
}
