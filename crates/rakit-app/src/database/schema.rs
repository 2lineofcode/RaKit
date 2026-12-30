//! Table, view and schema forms, ported from RaKit's CreateTableForm.tsx and
//! SchemaChangeDialog.tsx.

mod forms;
mod render;
mod request;
mod submit;
#[cfg(test)]
mod tests;

use super::{Catalog, Content, DatabaseView, Tab, dialog::Dialog};
use crate::dropdown::{Dropdown, Picked};
use crate::{icons::icon_button, prefs::ui_text};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Disableable,
    input::{Input, InputState, TextareaState},
};
use rakit_core::{
    database::{
        self, postgres,
        sqlite::schema::{self, Change, Column},
    },
    i18n::t,
    theme::Theme,
};
use std::path::PathBuf;

type Choices = Entity<Dropdown>;

#[derive(Clone, Copy, PartialEq)]
pub enum Area {
    Table,
    Columns,
    Keys,
    Indexes,
    Triggers,
}

#[derive(Clone, Copy)]
enum Action {
    RenameTable,
    AddColumn,
    RenameColumn,
    DropColumn,
    TableComment,
    ColumnType,
    ColumnDefault,
    ColumnRequired,
    ColumnComment,
    Reference,
    SaveForeignKey,
    DropForeignKey,
    SaveIndex,
    DropIndex,
    SaveTrigger,
    DropTrigger,
}

enum Form {
    Table {
        name: Entity<InputState>,
        columns: Vec<NewColumn>,
        next: usize,
    },
    View {
        name: Entity<InputState>,
        query: Entity<TextareaState>,
    },
    Edit(Box<Edit>),
}

struct NewColumn {
    id: usize,
    name: Entity<InputState>,
    kind: Choices,
    primary: bool,
    required: bool,
    _changes: Subscription,
}

struct Edit {
    selector: Choices,
    actions: Vec<Action>,
    selected: usize,
    fields: Fields,
    preview: Option<Preview>,
    columns: Vec<String>,
    indexes: Vec<String>,
    foreign_keys: Vec<String>,
    triggers: Vec<String>,
    _subscription: Subscription,
}

struct Fields {
    name: Entity<InputState>,
    default: Entity<InputState>,
    target_table: Entity<InputState>,
    target_schema: Entity<InputState>,
    target_columns: Entity<TextareaState>,
    target_column: Entity<InputState>,
    body: Entity<TextareaState>,
    object: Choices,
    kind: Choices,
    update: Choices,
    delete: Choices,
    timing: Choices,
    event: Choices,
    checked: bool,
}

#[derive(Clone)]
enum Preview {
    Sqlite(schema::Preview),
    Postgres(postgres::query::SchemaPreview),
}

impl Preview {
    fn sql(&self) -> &str {
        match self {
            Self::Sqlite(value) => &value.sql,
            Self::Postgres(value) => &value.sql,
        }
    }
}

#[derive(Clone)]
enum Destination {
    Sqlite(PathBuf),
    Postgres {
        target: postgres::Target,
        schema: String,
    },
}

pub struct Schema {
    profile: i64,
    destination: Destination,
    table: String,
    form: Form,
    _changes: Vec<Subscription>,
}

fn input(
    value: &str,
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<DatabaseView>,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut input = InputState::new(window, cx).placeholder(t(placeholder));
        input.set_value(value.to_owned(), window, cx);
        input
    })
}

fn text_area(
    rows: usize,
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<DatabaseView>,
) -> Entity<TextareaState> {
    cx.new(|cx| {
        TextareaState::new(window, cx)
            .auto_grow(rows, rows)
            .placeholder(t(placeholder))
    })
}

fn choices(
    labels: impl IntoIterator<Item = impl Into<SharedString>>,
    index: usize,
    cx: &mut Context<DatabaseView>,
) -> Choices {
    let labels: Vec<_> = labels.into_iter().map(Into::into).collect();
    cx.new(|cx| {
        let mut dropdown = Dropdown::new(Vec::new(), "Choose", 0., cx);
        dropdown.items = labels;
        dropdown.selected = index;
        dropdown
    })
}

fn selected(value: &Choices, cx: &App) -> usize {
    value.read(cx).selected
}

fn read(value: &Entity<InputState>, cx: &App) -> String {
    value.read(cx).value().to_string()
}

impl NewColumn {
    fn new(id: usize, server: bool, window: &mut Window, cx: &mut Context<DatabaseView>) -> Self {
        let name = input(if id == 0 { "id" } else { "" }, "customer_id", window, cx);
        let changes = cx.observe(&name, |_, _, cx| cx.notify());
        let types = if server {
            postgres::query::COLUMN_TYPES
        } else {
            schema::TYPES
        };
        Self {
            id,
            name,
            _changes: changes,
            kind: choices(types, usize::from(id != 0), cx),
            primary: id == 0,
            required: id == 0,
        }
    }
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::RenameTable => "Rename table",
            Self::AddColumn => "Add column",
            Self::RenameColumn => "Rename column",
            Self::DropColumn => "Drop column",
            Self::TableComment => "Edit table comment",
            Self::ColumnType => "Change column type",
            Self::ColumnDefault => "Change column default",
            Self::ColumnRequired => "Change column nullability",
            Self::ColumnComment => "Edit column comment",
            Self::Reference => "Add reference column",
            Self::SaveForeignKey => "Add or replace foreign key",
            Self::DropForeignKey => "Drop foreign key",
            Self::SaveIndex => "Add or replace index",
            Self::DropIndex => "Drop index",
            Self::SaveTrigger => "Add or replace trigger",
            Self::DropTrigger => "Drop trigger",
        }
    }

    fn objects(self, edit: &Edit) -> &[String] {
        match self {
            Self::RenameColumn
            | Self::DropColumn
            | Self::ColumnType
            | Self::ColumnDefault
            | Self::ColumnRequired
            | Self::ColumnComment => &edit.columns,
            Self::SaveIndex | Self::DropIndex => &edit.indexes,
            Self::SaveForeignKey | Self::DropForeignKey => &edit.foreign_keys,
            Self::SaveTrigger | Self::DropTrigger => &edit.triggers,
            _ => &[],
        }
    }

    fn replacing(self) -> bool {
        matches!(
            self,
            Self::SaveIndex | Self::SaveTrigger | Self::SaveForeignKey
        )
    }
}

impl Schema {
    pub fn title(&self) -> &'static str {
        match &self.form {
            Form::Table { .. } => "Create table",
            Form::View { .. } => "Create view",
            Form::Edit(edit) if edit.preview.is_some() => "Review schema change",
            Form::Edit(_) => "Edit schema",
        }
    }

    pub fn submit(&self, busy: bool) -> &'static str {
        if busy {
            return "Working…";
        }
        match &self.form {
            Form::Table { .. } => "Create table",
            Form::View { .. } => "Create view",
            Form::Edit(edit) if edit.preview.is_some() => "Apply changes",
            Form::Edit(_) => "Preview SQL",
        }
    }

    pub fn reviewing(&self) -> bool {
        matches!(&self.form, Form::Edit(edit) if edit.preview.is_some())
    }

    pub fn ready(&self, cx: &App) -> bool {
        match &self.form {
            Form::Table { name, columns, .. } => {
                !read(name, cx).trim().is_empty()
                    && columns
                        .iter()
                        .all(|column| !read(&column.name, cx).trim().is_empty())
            }
            Form::View { name, query } => {
                !read(name, cx).trim().is_empty() && !query.read(cx).value().trim().is_empty()
            }
            Form::Edit(_) => true,
        }
    }
}
