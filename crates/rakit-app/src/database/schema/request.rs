use super::*;

impl Schema {
    pub(super) fn request(&self, cx: &App) -> Change {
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
