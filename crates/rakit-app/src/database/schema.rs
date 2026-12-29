//! Table, view and schema forms, ported from RaKit's CreateTableForm.tsx and
//! SchemaChangeDialog.tsx.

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

impl Fields {
    fn new(
        action: Action,
        table: &str,
        objects: &[String],
        window: &mut Window,
        cx: &mut Context<DatabaseView>,
    ) -> Self {
        let names = action
            .replacing()
            .then(|| t("Create new").to_owned())
            .into_iter()
            .chain(objects.iter().cloned());
        Self {
            name: input(
                if matches!(action, Action::RenameTable) {
                    table
                } else {
                    ""
                },
                match action {
                    Action::RenameTable => "orders",
                    Action::Reference => "customer_id",
                    Action::SaveIndex => "idx_orders_customer_id",
                    Action::SaveForeignKey => "fk_orders_customer",
                    Action::SaveTrigger => "orders_audit",
                    _ => "status",
                },
                window,
                cx,
            ),
            default: input("", "'pending'", window, cx),
            target_table: input(
                "",
                if matches!(action, Action::SaveTrigger) {
                    "public"
                } else {
                    "customers"
                },
                window,
                cx,
            ),
            target_schema: input("", "public", window, cx),
            target_columns: text_area(3, "id\nregion_id", window, cx),
            target_column: input(
                "",
                if matches!(action, Action::SaveTrigger) {
                    "audit_order"
                } else {
                    "id"
                },
                window,
                cx,
            ),
            body: text_area(
                if matches!(action, Action::SaveIndex) {
                    3
                } else {
                    5
                },
                match action {
                    Action::SaveIndex | Action::SaveForeignKey => "customer_id\nregion_id",
                    Action::SaveTrigger => "INSERT INTO audit_log (order_id) VALUES (NEW.id);",
                    Action::TableComment => "Orders placed by customers",
                    _ => "Order status",
                },
                window,
                cx,
            ),
            object: choices(names, 0, cx),
            kind: choices(
                ["Integer", "Text", "Real", "Boolean", "Binary"].map(t),
                1,
                cx,
            ),
            update: choices(schema::RULES, 0, cx),
            delete: choices(schema::RULES, 0, cx),
            timing: choices(schema::TIMINGS, 0, cx),
            event: choices(schema::EVENTS, 0, cx),
            checked: false,
        }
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

    fn request(&self, cx: &App) -> Change {
        match &self.form {
            Form::Table { name, columns, .. } => Change::CreateTable {
                name: read(name, cx).trim().to_owned(),
                columns: columns
                    .iter()
                    .map(|column| Column {
                        name: read(&column.name, cx).trim().to_owned(),
                        kind: selected(&column.kind, cx),
                        required: column.required,
                        primary: column.primary,
                    })
                    .collect(),
            },
            Form::View { name, query } => Change::CreateView {
                name: read(name, cx).trim().to_owned(),
                query: query.read(cx).value().to_string(),
            },
            Form::Edit(edit) => {
                let action = edit.actions[edit.selected];
                let fields = &edit.fields;
                let name = read(&fields.name, cx);
                let index =
                    selected(&fields.object, cx).checked_sub(usize::from(action.replacing()));
                let object = index.and_then(|index| action.objects(edit).get(index).cloned());
                let new_name = || {
                    if name.is_empty() {
                        object.clone().unwrap_or_default()
                    } else {
                        name.clone()
                    }
                };
                let column = || Column {
                    name: name.clone(),
                    kind: selected(&fields.kind, cx),
                    required: fields.checked,
                    primary: false,
                };
                match action {
                    Action::RenameTable => Change::RenameTable(name),
                    Action::AddColumn => Change::AddColumn {
                        column: column(),
                        default: read(&fields.default, cx),
                    },
                    Action::RenameColumn => Change::RenameColumn {
                        column: object.unwrap_or_default(),
                        name,
                    },
                    Action::DropColumn => Change::DropColumn(object.unwrap_or_default()),
                    Action::ColumnType => Change::ColumnType {
                        column: object.unwrap_or_default(),
                        kind: selected(&fields.kind, cx),
                    },
                    Action::ColumnDefault => Change::ColumnDefault {
                        column: object.unwrap_or_default(),
                        value: read(&fields.default, cx),
                    },
                    Action::ColumnRequired => Change::ColumnRequired {
                        column: object.unwrap_or_default(),
                        required: fields.checked,
                    },
                    Action::TableComment | Action::ColumnComment => Change::Comment {
                        column: matches!(action, Action::ColumnComment)
                            .then(|| object.unwrap_or_default()),
                        text: fields.body.read(cx).value().to_string(),
                    },
                    Action::Reference => Change::AddReference {
                        column: column(),
                        table: read(&fields.target_table, cx),
                        target: read(&fields.target_column, cx),
                        update: selected(&fields.update, cx),
                        delete: selected(&fields.delete, cx),
                    },
                    Action::SaveForeignKey => {
                        let lines = |field: &Entity<TextareaState>| {
                            field
                                .read(cx)
                                .value()
                                .lines()
                                .filter(|line| !line.is_empty())
                                .map(str::to_owned)
                                .collect()
                        };
                        Change::SaveForeignKey {
                            name: new_name(),
                            existing: object,
                            columns: lines(&fields.body),
                            target_schema: read(&fields.target_schema, cx),
                            target_table: read(&fields.target_table, cx),
                            target_columns: lines(&fields.target_columns),
                            update: selected(&fields.update, cx),
                            delete: selected(&fields.delete, cx),
                        }
                    }
                    Action::DropForeignKey => Change::DropForeignKey(object.unwrap_or_default()),
                    Action::SaveIndex => Change::SaveIndex {
                        name: new_name(),
                        existing: object,
                        columns: fields
                            .body
                            .read(cx)
                            .value()
                            .lines()
                            .filter(|line| !line.is_empty())
                            .map(str::to_owned)
                            .collect(),
                        unique: fields.checked,
                    },
                    Action::DropIndex => Change::DropIndex(object.unwrap_or_default()),
                    Action::SaveTrigger
                        if matches!(self.destination, Destination::Postgres { .. }) =>
                    {
                        Change::SavePostgresTrigger {
                            name: new_name(),
                            existing: object,
                            timing: selected(&fields.timing, cx),
                            event: selected(&fields.event, cx),
                            function_schema: read(&fields.target_table, cx),
                            function_name: read(&fields.target_column, cx),
                        }
                    }
                    Action::SaveTrigger => Change::SaveTrigger {
                        name: new_name(),
                        existing: object,
                        timing: selected(&fields.timing, cx),
                        event: selected(&fields.event, cx),
                        body: fields.body.read(cx).value().to_string(),
                    },
                    Action::DropTrigger => Change::DropTrigger(object.unwrap_or_default()),
                }
            }
        }
    }
}

impl DatabaseView {
    pub fn create_relation(
        &mut self,
        profile: i64,
        schema: Option<&str>,
        is_view: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.writable || self.dialog.is_some() || self.internal_profile(profile) {
            return;
        }
        let destination = if let Some(schema) = schema {
            let Some(target) = self
                .profiles
                .iter()
                .find(|entry| entry.id == profile)
                .and_then(|entry| entry.postgres.clone())
                .filter(|target| target.engine == postgres::Engine::Postgres)
            else {
                return;
            };
            Destination::Postgres {
                target,
                schema: schema.to_owned(),
            }
        } else if let Some(path) = self.path(profile) {
            Destination::Sqlite(path)
        } else {
            return;
        };
        let name = input(
            "",
            if is_view { "pending_orders" } else { "orders" },
            window,
            cx,
        );
        let mut changes = vec![cx.observe(&name, |_, _, cx| cx.notify())];
        let form = if is_view {
            let query = text_area(
                7,
                "SELECT * FROM orders WHERE status = 'pending';",
                window,
                cx,
            );
            changes.push(cx.observe(&query, |_, _, cx| cx.notify()));
            Form::View {
                name: name.clone(),
                query,
            }
        } else {
            Form::Table {
                name: name.clone(),
                columns: vec![NewColumn::new(0, schema.is_some(), window, cx)],
                next: 1,
            }
        };
        self.show(
            Dialog::Schema(Box::new(Schema {
                profile,
                destination,
                table: String::new(),
                form,
                _changes: changes,
            })),
            cx,
        );
        name.focus_handle(cx).focus(window, cx);
    }

    pub fn can_edit_schema(&self, profile: i64, name: &str) -> bool {
        self.writable
            && !self.internal_profile(profile)
            && match self.catalogs.get(&profile) {
                Some(Catalog::Ready(catalog)) => catalog
                    .relations
                    .iter()
                    .any(|relation| relation.name == name && !relation.view),
                _ => self.postgres_schema_table(profile, name).is_some(),
            }
    }

    fn postgres_schema_table(&self, profile: i64, name: &str) -> Option<&postgres::Relation> {
        if self.server_engine(profile) != Some(postgres::Engine::Postgres)
            || !self.postgres_passwords.contains_key(&profile)
        {
            return None;
        }
        let Some(Catalog::Postgres(catalog)) = self.catalogs.get(&profile) else {
            return None;
        };
        catalog
            .relations
            .iter()
            .find(|relation| !relation.view && relation.qualified() == name)
    }

    pub fn edit_schema(
        &mut self,
        id: u64,
        area: Area,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() {
            return;
        }
        let Some(Tab {
            profile,
            content: Content::Table(table),
            ..
        }) = self.tabs.iter().find(|tab| tab.id == id)
        else {
            return;
        };
        if !self.can_edit_schema(*profile, &table.name) {
            return;
        }
        let (profile, name) = (*profile, table.name.clone());
        let (destination, bare_name) = if let Some(path) = self.path(profile) {
            (Destination::Sqlite(path), name.as_str())
        } else {
            let Some(relation) = self.postgres_schema_table(profile, &name) else {
                return;
            };
            let Some(target) = self
                .profiles
                .iter()
                .find(|entry| entry.id == profile)
                .and_then(|entry| entry.postgres.clone())
            else {
                return;
            };
            (
                Destination::Postgres {
                    target,
                    schema: relation.schema.clone(),
                },
                relation.name.as_str(),
            )
        };
        let (columns, indexes, triggers) = match &table.structure {
            Some(structure) => (
                structure
                    .columns
                    .iter()
                    .map(|column| column.name.clone())
                    .collect::<Vec<_>>(),
                structure
                    .indexes
                    .iter()
                    .filter(|index| index.origin == "c")
                    .map(|index| index.name.clone())
                    .collect::<Vec<_>>(),
                structure
                    .triggers
                    .iter()
                    .map(|trigger| trigger.name.clone())
                    .collect::<Vec<_>>(),
            ),
            None if area == Area::Table => (Vec::new(), Vec::new(), Vec::new()),
            None => return,
        };
        let mut foreign_keys: Vec<_> = table
            .structure
            .iter()
            .flat_map(|structure| &structure.foreign_keys)
            .filter_map(|key| key.editable_name.clone())
            .collect();
        foreign_keys.dedup();
        let server = matches!(destination, Destination::Postgres { .. });
        let actions = match area {
            Area::Table if server => vec![Action::RenameTable, Action::TableComment],
            Area::Columns if server && !columns.is_empty() => vec![
                Action::AddColumn,
                Action::RenameColumn,
                Action::DropColumn,
                Action::ColumnType,
                Action::ColumnDefault,
                Action::ColumnRequired,
                Action::ColumnComment,
            ],
            Area::Table => vec![Action::RenameTable],
            Area::Columns if !columns.is_empty() => {
                vec![Action::AddColumn, Action::RenameColumn, Action::DropColumn]
            }
            Area::Columns => vec![Action::AddColumn],
            Area::Keys if server && !foreign_keys.is_empty() => {
                vec![Action::SaveForeignKey, Action::DropForeignKey]
            }
            Area::Keys if server => vec![Action::SaveForeignKey],
            Area::Keys => vec![Action::Reference],
            Area::Indexes if !indexes.is_empty() => vec![Action::SaveIndex, Action::DropIndex],
            Area::Indexes => vec![Action::SaveIndex],
            Area::Triggers if !triggers.is_empty() => {
                vec![Action::SaveTrigger, Action::DropTrigger]
            }
            Area::Triggers => vec![Action::SaveTrigger],
        };
        let selector = choices(actions.iter().map(|action| t(action.label())), 0, cx);
        let subscription = cx.subscribe_in(
            &selector,
            window,
            |view, selector, _: &Picked, window, cx| {
                let index = selected(selector, cx);
                let Some(Dialog::Schema(form)) = &mut view.dialog else {
                    return;
                };
                let Form::Edit(edit) = &mut form.form else {
                    return;
                };
                if index != edit.selected && !view.busy {
                    edit.selected = index;
                    let action = edit.actions[index];
                    edit.fields =
                        Fields::new(action, &form.table, action.objects(edit), window, cx);
                    view.dialog_error = None;
                    cx.notify();
                }
            },
        );
        let objects = match area {
            Area::Indexes => &indexes,
            Area::Keys => &foreign_keys,
            _ => &triggers,
        };
        let edit = Edit {
            fields: Fields::new(actions[0], bare_name, objects, window, cx),
            selector,
            selected: 0,
            actions,
            columns,
            indexes,
            foreign_keys,
            triggers,
            preview: None,
            _subscription: subscription,
        };
        self.dialog_focus.focus(window, cx);
        self.show(
            Dialog::Schema(Box::new(Schema {
                profile,
                destination,
                table: name,
                form: Form::Edit(Box::new(edit)),
                _changes: Vec::new(),
            })),
            cx,
        );
    }

    pub fn schema_back(&mut self, cx: &mut Context<Self>) {
        if let Some(Dialog::Schema(form)) = &mut self.dialog
            && let Form::Edit(edit) = &mut form.form
        {
            edit.preview = None;
            self.dialog_error = None;
            cx.notify();
        }
    }

    pub fn submit_schema(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Schema(form)) = &mut self.dialog else {
            return;
        };
        if self.busy || !self.writable {
            return;
        }
        if !form.ready(cx) {
            self.dialog_error = Some("Check the schema change fields.");
            cx.notify();
            return;
        }
        let request = form.request(cx);
        let confirmation = match &form.form {
            Form::Edit(edit) => edit.preview.clone(),
            _ => None,
        };
        let (profile, destination, table) =
            (form.profile, form.destination.clone(), form.table.clone());
        let relation = self.postgres_schema_table(profile, &table).cloned();
        let data = self.data.clone();
        let password = self.postgres_passwords.get(&profile).cloned();
        self.busy = true;
        self.dialog_error = None;
        cx.spawn_in(window, async move |view, cx| {
            let (result, request, table) = match destination {
                Destination::Sqlite(path) => cx
                    .background_spawn(async move {
                        let result = database::profiles(&data).and_then(|profiles| {
                            if !profiles.iter().any(|entry| entry.id == profile && entry.path.as_ref() == Some(&path)) {
                                return Err("This connection changed. Reopen it before running SQL.");
                            }
                            let confirmation = match confirmation.as_ref() {
                                Some(Preview::Sqlite(value)) => Some(value),
                                _ => None,
                            };
                            schema::change(&path, &data.root().join("rakit.sqlite3"), &table, &request, confirmation)
                                .map(|preview| preview.map(Preview::Sqlite))
                        });
                        (result, Some(request), table)
                    }).await,
                Destination::Postgres { target, schema } => {
                    let expected = target.clone();
                    let valid = cx.background_spawn(async move {
                        database::profiles(&data).and_then(|profiles| {
                            profiles.iter().any(|entry| entry.id == profile && entry.postgres.as_ref() == Some(&expected))
                                .then_some(())
                                .ok_or("This connection changed. Reopen it before running SQL.")
                        })
                    }).await;
                    let (result, request) = match (valid, password, crate::pane::terminal_ai_runtime()) {
                        (Err(error), _, _) => (Err(error), None),
                        (Ok(()), Some(password), Some(runtime)) => {
                            let mut job = super::PostgresJob(runtime.spawn(async move {
                                let result = if let Some(relation) = relation {
                                    let confirmation = match confirmation.as_ref() {
                                        Some(Preview::Postgres(value)) => Some(value),
                                        _ => None,
                                    };
                                    postgres::query::alter_relation(&target, &password, &relation, &request, confirmation).await
                                        .map(|preview| preview.map(Preview::Postgres))
                                } else {
                                    postgres::query::create_relation(&target, &password, &schema, &request).await.map(|()| None)
                                };
                                let request = match request {
                                    Change::RenameTable(name) => Change::RenameTable(format!(
                                        "{}.{}", target.engine.quote(&schema), target.engine.quote(&name)
                                    )),
                                    request => request,
                                };
                                (result, Some(request))
                            }));
                            (&mut job.0).await.unwrap_or((Err(
                                "PostgreSQL did not confirm the change. Refresh the catalog before retrying.",
                            ), None))
                        }
                        _ => (Err("Open the PostgreSQL connection before running a query."), None),
                    };
                    (result, request, table)
                }
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                match result {
                    Err(error) => view.dialog_error = Some(error),
                    Ok(Some(preview)) => {
                        if let Some(Dialog::Schema(form)) = &mut view.dialog
                            && let Form::Edit(edit) = &mut form.form
                        {
                            edit.preview = Some(preview);
                            view.dialog_focus.focus(window, cx);
                        }
                    }
                    Ok(None) => {
                        view.close_dialog(window, cx);
                        view.explorer.forget(profile);
                        view.open_catalog(profile, cx);
                        let engine = view.server_engine(profile);
                        match request {
                            None | Some(Change::CreateTable { .. } | Change::CreateView { .. }) => {}
                            Some(request) => {
                                let mut reload = Vec::new();
                                for tab in &mut view.tabs {
                                    if tab.profile == profile
                                        && let Content::Table(value) = &mut tab.content
                                        && value.name == table
                                    {
                                        match &request {
                                            Change::RenameTable(name) => {
                                                value
                                                    .query
                                                    .rename_relation(engine, &table, name, window, cx);
                                                value.name = name.clone();
                                                if engine == Some(postgres::Engine::Postgres) {
                                                    value.postgres_relation = postgres::Relation::from_qualified(name);
                                                }
                                            }
                                            Change::RenameColumn { column, name } => {
                                                for filter in &mut value.grid.filters {
                                                    if filter.column == *column {
                                                        filter.column = name.clone();
                                                    }
                                                }
                                                if let Some(sort) = &mut value.grid.sort
                                                    && sort.column == *column
                                                {
                                                    sort.column = name.clone();
                                                }
                                            }
                                            Change::DropColumn(column) => {
                                                value
                                                    .grid
                                                    .filters
                                                    .retain(|filter| filter.column != *column);
                                                if value
                                                    .grid
                                                    .sort
                                                    .as_ref()
                                                    .is_some_and(|sort| sort.column == *column)
                                                {
                                                    value.grid.sort = None;
                                                }
                                            }
                                            _ => {}
                                        }
                                        value.grid.reset_rows();
                                        value.page = None;
                                        value.structure = None;
                                        value.query.clear_result();
                                        value.query.note = None;
                                        if let Some(query) = value.query.running.take() {
                                            query.store(true, std::sync::atomic::Ordering::Relaxed);
                                        }
                                        reload.push(tab.id);
                                    }
                                }
                                for id in reload {
                                    view.reload(id, cx);
                                }
                            }
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn schema_body(
        &self,
        form: &Schema,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let profile = self
            .profiles
            .iter()
            .find(|entry| entry.id == form.profile)
            .map(|entry| entry.label.as_str())
            .unwrap_or("");
        let target = if let Destination::Postgres { schema, .. } = &form.destination {
            format!("{profile} · {schema}")
        } else if form.table.is_empty() {
            profile.to_owned()
        } else {
            format!("{profile} · {}", form.table)
        };
        let note = |text: String| {
            div()
                .text_size(ui_text(11.))
                .text_color(rgb(theme.muted))
                .child(text)
        };
        let label = |text: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .text_color(rgb(theme.secondary))
                .child(t(text))
        };
        let text = |caption, input: &Entity<InputState>, cx: &App| {
            crate::ui::form_field(caption, input, self.busy, window, cx, theme)
        };
        let area = |state, cx: &App| crate::ui::form_area(state, self.busy, window, cx, theme);
        let pick = |caption: &'static str, state: &Choices, cx: &mut App| {
            state.update(cx, |dropdown, _| dropdown.disabled = self.busy);
            crate::ui::dialog_field(t(caption), state.clone(), theme)
        };
        let body = div().flex().flex_col().gap(px(10.));
        match &form.form {
            Form::Table { name, columns, .. } => {
                let mut rows = div()
                    .id("database-create-columns")
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .max_h(px(250.))
                    .overflow_y_scroll();
                for (index, column) in columns.iter().enumerate() {
                    let key = column.id;
                    let toggle = |primary: bool, value: bool, name: &'static str| {
                        let enabled = !self.busy && (primary || !column.primary);
                        crate::ui::chip((name, key), t(name), value, enabled, theme).when(
                            enabled,
                            |chip| {
                                chip.on_click(cx.listener(move |view, _, _, cx| {
                                    if let Some(Dialog::Schema(form)) = &mut view.dialog
                                        && let Form::Table { columns, .. } = &mut form.form
                                        && let Some(column) = columns.get_mut(index)
                                    {
                                        if primary {
                                            column.primary = !value;
                                        } else {
                                            column.required = !value;
                                        }
                                        cx.notify();
                                    }
                                }))
                            },
                        )
                    };
                    let flags = [
                        toggle(true, column.primary, "PK"),
                        toggle(false, column.primary || column.required, "Required"),
                    ];
                    rows =
                        rows.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(div().flex_1().min_w_0().child(
                                    crate::ui::text_field_control(
                                        Input::new(&column.name).disabled(self.busy),
                                        column.name.focus_handle(cx).is_focused(window),
                                        None,
                                        Vec::new(),
                                        theme,
                                    ),
                                ))
                                .child(div().w(px(100.)).child(column.kind.clone()))
                                .children(flags)
                                .when(columns.len() > 1 && !self.busy, |row| {
                                    row.child(
                                        icon_button(
                                            ("database-create-drop-column", key),
                                            "trash",
                                            t("Remove column"),
                                            theme,
                                        )
                                        .on_click(
                                            cx.listener(move |view, _, _, cx| {
                                                if let Some(Dialog::Schema(form)) = &mut view.dialog
                                                    && let Form::Table { columns, .. } =
                                                        &mut form.form
                                                {
                                                    columns.remove(index);
                                                    cx.notify();
                                                }
                                            }),
                                        ),
                                    )
                                }),
                        );
                }
                let full = self.busy || columns.len() >= 64;
                body.child(text("Table name", name, cx)).child(rows).child(
                    crate::ui::dialog_button(
                        "database-create-add-column",
                        t("Add column"),
                        crate::ui::Kind::Plain,
                        !full,
                        theme,
                    )
                    .when(!full, |add| {
                        add.on_click(cx.listener(|view, _, window, cx| {
                            if let Some(Dialog::Schema(form)) = &mut view.dialog
                                && let Form::Table { columns, next, .. } = &mut form.form
                            {
                                columns.push(NewColumn::new(
                                    *next,
                                    matches!(form.destination, Destination::Postgres { .. }),
                                    window,
                                    cx,
                                ));
                                *next += 1;
                                cx.notify();
                            }
                        }))
                    }),
                )
            }
            Form::View { name, query } => body
                .child(note(target))
                .child(text("View name", name, cx))
                .child(label("View query").child(area(query, cx))),
            Form::Edit(edit) => {
                let body = body.child(note(target));
                let action = edit.actions[edit.selected];
                if let Some(preview) = &edit.preview {
                    return body
                        .when(matches!(action, Action::DropColumn), |body| {
                            body.child(note(
                                t("Dropping a column removes its stored values.").into(),
                            ))
                        })
                        .child(
                            div()
                                .id("database-schema-sql")
                                .max_h(px(280.))
                                .overflow_scroll()
                                .p(px(8.))
                                .bg(rgb(theme.panel))
                                .font_family("Menlo")
                                .child(preview.sql().to_owned()),
                        );
                }
                let fields = &edit.fields;
                let check = |name: &'static str, cx: &mut Context<Self>| {
                    crate::ui::checkbox(name, t(name), fields.checked, theme)
                        .on_click(cx.listener(|view, checked: &bool, _, cx| {
                            if let Some(Dialog::Schema(form)) = &mut view.dialog
                                && let Form::Edit(edit) = &mut form.form
                            {
                                edit.fields.checked = *checked;
                                cx.notify();
                            }
                        }))
                        .disabled(self.busy)
                };
                let parts = div().flex().flex_col().gap(px(8.));
                let parts = match action {
                    Action::RenameTable => parts.child(text("Name", &fields.name, cx)),
                    Action::AddColumn => parts
                        .child(text("Name", &fields.name, cx))
                        .child(pick("Data type", &fields.kind, cx))
                        .child(text("Default SQL literal", &fields.default, cx))
                        .child(check("Not Null", cx)),
                    Action::RenameColumn => parts
                        .child(pick("Column", &fields.object, cx))
                        .child(text("New name", &fields.name, cx)),
                    Action::DropColumn => parts.child(pick("Column", &fields.object, cx)),
                    Action::ColumnType => parts
                        .child(pick("Column", &fields.object, cx))
                        .child(pick("Data type", &fields.kind, cx)),
                    Action::ColumnDefault => parts
                        .child(pick("Column", &fields.object, cx))
                        .child(text("Default SQL literal", &fields.default, cx))
                        .child(note(t("Leave blank to drop the default.").into())),
                    Action::ColumnRequired => parts
                        .child(pick("Column", &fields.object, cx))
                        .child(check("Not Null", cx)),
                    Action::TableComment | Action::ColumnComment => parts
                        .when(matches!(action, Action::ColumnComment), |parts| {
                            parts.child(pick("Column", &fields.object, cx))
                        })
                        .child(label("Comment").child(area(&fields.body, cx))),
                    Action::Reference => parts
                        .child(text("New column name", &fields.name, cx))
                        .child(pick("Data type", &fields.kind, cx))
                        .child(text("Referenced table", &fields.target_table, cx))
                        .child(text("Referenced column", &fields.target_column, cx))
                        .child(pick("Update rule", &fields.update, cx))
                        .child(pick("Delete rule", &fields.delete, cx)),
                    Action::SaveForeignKey => parts
                        .child(pick("Replace existing", &fields.object, cx))
                        .child(text("Name for new or renamed object", &fields.name, cx))
                        .child(label("Columns").child(area(&fields.body, cx)))
                        .child(text("Referenced schema", &fields.target_schema, cx))
                        .child(text("Referenced table", &fields.target_table, cx))
                        .child(label("Referenced columns").child(area(&fields.target_columns, cx)))
                        .child(pick("Update rule", &fields.update, cx))
                        .child(pick("Delete rule", &fields.delete, cx)),
                    Action::DropForeignKey => {
                        parts.child(pick("Foreign key name", &fields.object, cx))
                    }
                    Action::SaveIndex => parts
                        .child(pick("Replace existing", &fields.object, cx))
                        .child(text("Name for new or renamed object", &fields.name, cx))
                        .child(label("Columns").child(area(&fields.body, cx)))
                        .child(check("Unique", cx)),
                    Action::DropIndex => parts.child(pick("Index name", &fields.object, cx)),
                    Action::SaveTrigger => parts
                        .child(pick("Replace existing", &fields.object, cx))
                        .child(text("Name for new or renamed object", &fields.name, cx))
                        .child(pick("Timing", &fields.timing, cx))
                        .child(pick("Event", &fields.event, cx))
                        .map(|parts| {
                            if matches!(form.destination, Destination::Postgres { .. }) {
                                parts
                                    .child(text("Function schema", &fields.target_table, cx))
                                    .child(text("Function name", &fields.target_column, cx))
                            } else {
                                parts.child(label("Trigger body").child(area(&fields.body, cx)))
                            }
                        }),
                    Action::DropTrigger => parts.child(pick("Trigger name", &fields.object, cx)),
                };
                body.child(pick("Action", &edit.selector, cx)).child(parts)
            }
        }
    }
}
