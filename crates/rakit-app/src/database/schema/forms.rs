use super::*;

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

    pub(super) fn postgres_schema_table(
        &self,
        profile: i64,
        name: &str,
    ) -> Option<&postgres::Relation> {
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
}
