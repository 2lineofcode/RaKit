use super::*;

impl DatabaseView {
    pub(in crate::database) fn toggle_relation(
        &mut self,
        profile: i64,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let key = (profile, name);
        if self.explorer.expanded.remove(&key).is_some() {
            self.explorer.relation_loads.remove(&key);
            cx.notify();
            return;
        }
        let path = self.path(profile);
        let mut postgres_job = None;
        if path.is_none() {
            let Some(Catalog::Postgres(catalog)) = self.catalogs.get(&profile) else {
                return;
            };
            let Some(relation) = catalog
                .relations
                .iter()
                .find(|relation| relation.qualified() == key.1)
                .cloned()
            else {
                return;
            };
            let target = self
                .profiles
                .iter()
                .find(|entry| entry.id == profile)
                .and_then(|entry| entry.postgres.clone());
            let (Some(target), Some(password), Some(runtime)) = (
                target,
                self.postgres_passwords.get(&profile).cloned(),
                crate::runtime::get(),
            ) else {
                return;
            };
            postgres_job = Some(crate::database::PostgresJob(runtime.spawn(async move {
                postgres::structure(&target, &password, &relation).await
            })));
        }

        self.explorer.expanded.insert(key.clone(), Details::Loading);
        let loading = key.clone();
        let task = cx.spawn(async move |view, cx| {
            let loaded = if let Some(mut job) = postgres_job {
                (&mut job.0)
                    .await
                    .unwrap_or(Err("Unable to read PostgreSQL table structure."))
            } else if let Some(path) = path {
                let name = loading.1.clone();
                cx.background_spawn(async move { sqlite::structure(&path, &name) })
                    .await
            } else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                if let Some(details) = view.explorer.expanded.get_mut(&loading) {
                    *details = match loaded {
                        Ok(structure) => Details::Ready(structure),
                        Err(error) => Details::Failed(error),
                    };
                    view.explorer.relation_loads.remove(&loading);
                    cx.notify();
                }
            });
        });
        self.explorer.relation_loads.insert(key, task);
        cx.notify();
    }

    pub(super) fn relation_items(&self, profile: i64, name: &str) -> Vec<Item> {
        let name = name.to_owned();
        let mut items = vec![
            Item::new("Open data", Command::Data(profile, name.clone())),
            Item::new("View structure", Command::Structure(profile, name.clone())),
        ];
        if self.has_table_diagram(profile, &name) {
            items.push(Item::new(
                "ER Diagram",
                Command::Diagram(profile, Some(name.clone())),
            ));
        }
        if self.can_edit_schema(profile, &name) {
            items.push(Item::new(
                "Edit table…",
                Command::EditTable(profile, name.clone()),
            ));
        }
        items.push(Item::new("Open in SQL editor", Command::Select(profile, name)).separated());
        items
    }

    /// The Tables or Views group; `None` while a search leaves it empty.
    pub(super) fn group<'a>(
        &self,
        scope_key: GroupKey,
        relations: impl Iterator<Item = (String, &'a str, bool)>,
        needle: &str,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (profile, schema, kind) = &scope_key;
        let (profile, kind) = (*profile, *kind);
        let depth = if schema.is_some() { 2 } else { 1 };
        let can_create = self.writable
            && !self.internal_profile(profile)
            && (schema.is_none() || self.postgres_passwords.contains_key(&profile));
        let view_kind = kind == Kind::Views;
        let [title, refresh, filtering, none, no_match] = match kind {
            Kind::Tables => [
                "Tables",
                "Refresh tables",
                "Filter tables",
                "No tables",
                "No matching tables",
            ],
            Kind::Views => [
                "Views",
                "Refresh views",
                "Filter views",
                "No views",
                "No matching views",
            ],
        };
        let scope: Vec<_> = relations
            .filter(|(_, name, view)| {
                *view == view_kind
                    && (needle.is_empty()
                        || match schema {
                            Some(schema) => {
                                format!("{schema}.{name}").to_lowercase().contains(needle)
                            }
                            None => name.to_lowercase().contains(needle),
                        })
            })
            .collect();
        if !needle.is_empty() && scope.is_empty() {
            return None;
        }
        let filter = self.explorer.filters.get(&scope_key);
        let typed = filter
            .map(|filter| filter.input.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        let matches: Vec<_> = scope
            .into_iter()
            .filter(|relation| relation.1.to_lowercase().contains(&typed))
            .collect();
        let searching = self.explorer.search.is_some() && !needle.is_empty();
        let open = searching || (view_kind == self.explorer.flipped.contains(&scope_key));
        let key = match schema {
            Some(schema) => format!("database-group-{profile}-{schema:?}-{view_kind}"),
            None => format!("database-group-{profile}-{view_kind}"),
        };
        let group = SharedString::from(key.clone());
        let toggle = Node::Group(scope_key.clone());
        let line = self
            .tree_row(
                group.clone(),
                toggle.clone(),
                depth,
                Some(open),
                theme,
                window,
                cx,
            )
            .child(chevron(open, theme))
            .child(icon("list-flat", 15., theme.muted))
            .child(div().flex_none().child(t(title)))
            .child(meta(format!("({})", matches.len()), theme))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.toggle_node(&toggle, window, cx);
            }));
        let filter_key = scope_key.clone();
        let actions = hover_actions(group.clone(), filter.is_some())
            .rounded(px(crate::ui::CONTROL_RADIUS))
            .bg(rgb(if filter.is_some() {
                theme.panel
            } else {
                theme.raised
            }))
            .child(
                action(
                    SharedString::from(format!("{key}-refresh")),
                    "refresh",
                    t(refresh).to_owned(),
                    theme,
                )
                .on_click(cx.listener(move |view, _, _, cx| view.open_catalog(profile, cx))),
            )
            .child(
                action(
                    SharedString::from(format!("{key}-filter")),
                    "list-filter",
                    t(filtering).to_owned(),
                    theme,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.toggle_group_filter(filter_key.clone(), window, cx)
                })),
            );
        let actions = actions.when(can_create, |actions| {
            actions.child(
                action(
                    SharedString::from(format!("{key}-create")),
                    "plus",
                    t(if view_kind {
                        "Create view"
                    } else {
                        "Create table"
                    })
                    .to_owned(),
                    theme,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view_kind {
                        view.explorer.flipped.insert(scope_key.clone());
                    } else {
                        view.explorer.flipped.remove(&scope_key);
                    }
                    view.create_relation(profile, scope_key.1.as_deref(), view_kind, window, cx);
                })),
            )
        });
        let mut node = div()
            .flex()
            .flex_col()
            .child(div().relative().group(group).child(line).child(actions));
        if !open {
            return Some(node);
        }
        let mut children = branch(theme);
        if let Some(filter) = filter {
            children = children.child(div().mx(px(6.)).mt(px(5.)).mb(px(2.)).child(
                crate::ui::text_field(
                    &filter.input,
                    t(if view_kind {
                        "Filter views"
                    } else {
                        "Filter tables"
                    }),
                    Some("list-filter"),
                    Vec::new(),
                    window,
                    cx,
                    theme,
                ),
            ));
        }
        if matches.is_empty() {
            children = children.child(empty(
                t(if typed.is_empty() { none } else { no_match }),
                theme,
            ));
        }
        for relation in matches {
            children = children.child(self.relation(profile, relation, theme, window, cx));
        }
        node = node.child(children);
        Some(node)
    }

    pub(super) fn relation(
        &self,
        profile: i64,
        (name, title, is_view): (String, &str, bool),
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let key = format!("database-relation-{profile}-{name}");
        let group = SharedString::from(key.clone());
        let depth = if self.server_engine(profile).is_some() {
            3
        } else {
            2
        };
        let details = self.explorer.expanded.get(&(profile, name.clone()));
        let current = self.relation_at(self.last_relation_tab) == Some((profile, name.as_str()));
        let node = Node::Relation(profile, name.clone());
        let focused =
            self.explorer.cursor.as_ref() == Some(&node) && self.explorer.focus.is_focused(window);
        let (open_name, menu_name, expand_name, structure_name, data_name, sql_name) = (
            name.clone(),
            name.clone(),
            name.clone(),
            name.clone(),
            name.clone(),
            name.clone(),
        );
        let line = self
            .tree_row(
                group.clone(),
                node,
                depth,
                Some(details.is_some()),
                theme,
                window,
                cx,
            )
            .pl(px(ICON_START))
            .when(focused, |line| line.pr(px(73.)))
            .group_hover(group.clone(), |line| line.pr(px(73.)))
            .when(current, |line| {
                line.bg(rgb(theme.accent_soft)).text_color(rgb(theme.text))
            })
            .child(icon(
                if is_view { "eye" } else { "table" },
                15.,
                theme.muted,
            ))
            .child(label(title.to_owned()))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    let items = view.relation_items(profile, &menu_name);
                    view.open_menu(event.position, items, window, cx);
                }),
            )
            // A single click only focuses; a double click or Enter opens.
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    view.open_table(profile, open_name.clone(), window, cx);
                }
            }));
        let expand = div()
            .id(SharedString::from(format!("{key}-expand")))
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(ICON_START))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .tooltip({
                let hint = SharedString::from(tf(
                    if details.is_some() {
                        "Collapse {0}"
                    } else {
                        "Expand {0}"
                    },
                    &[title],
                ));
                move |window, cx| crate::ui::tooltip(hint.clone()).build(window, cx)
            })
            .child(chevron(details.is_some(), theme))
            .on_click(cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                view.toggle_relation(profile, expand_name.clone(), cx);
            }));
        let editable = self.can_edit_schema(profile, &name);
        let actions = hover_actions(group.clone(), focused)
            .child(
                action(
                    SharedString::from(format!("{key}-structure")),
                    if editable { "pencil" } else { "symbol-field" },
                    t(if editable {
                        "Edit table…"
                    } else {
                        "View structure"
                    })
                    .to_owned(),
                    theme,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.command(
                        if editable {
                            Command::EditTable(profile, structure_name.clone())
                        } else {
                            Command::Structure(profile, structure_name.clone())
                        },
                        window,
                        cx,
                    )
                })),
            )
            .child(
                action(
                    SharedString::from(format!("{key}-data")),
                    "list-flat",
                    t("Open data").to_owned(),
                    theme,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.command(Command::Data(profile, data_name.clone()), window, cx)
                })),
            )
            .child(
                action(
                    SharedString::from(format!("{key}-sql")),
                    "file-code",
                    t("Open in SQL editor").to_owned(),
                    theme,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.command(Command::Select(profile, sql_name.clone()), window, cx)
                })),
            );
        let mut node = div().flex().flex_col().child(
            div()
                .relative()
                .group(group)
                .child(line)
                .child(expand)
                .child(actions),
        );
        if let Some(details) = details {
            node = node.child(match details {
                Details::Loading => {
                    branch(theme).child(empty(t("Loading table structure…"), theme))
                }
                Details::Failed(error) => branch(theme).child(
                    empty(&rakit_core::i18n::translate(error), theme).text_color(rgb(theme.error)),
                ),
                Details::Ready(structure) => {
                    self.relation_details((profile, &name), structure, depth, theme, window, cx)
                }
            });
        }
        node
    }

    fn relation_details(
        &self,
        (profile, relation): (i64, &str),
        structure: &sqlite::Structure,
        depth: usize,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        // (glyph, name, type, primary key)
        type Entry = (&'static str, String, Option<String>, bool);
        let columns: Vec<Entry> = structure
            .columns
            .iter()
            .map(|column| {
                let declared = if column.data_type.is_empty() {
                    t("Not declared").to_owned()
                } else {
                    column.data_type.clone()
                };
                let glyph = if column.primary_key {
                    "key"
                } else {
                    "symbol-field"
                };
                (
                    glyph,
                    column.name.clone(),
                    Some(declared),
                    column.primary_key,
                )
            })
            .collect();
        let named = |names: Vec<&String>, glyph: &'static str| -> Vec<Entry> {
            names
                .into_iter()
                .map(|name| (glyph, name.clone(), None, false))
                .collect()
        };
        let indexes = structure.indexes.iter().map(|index| &index.name).collect();
        let triggers = structure
            .triggers
            .iter()
            .map(|trigger| &trigger.name)
            .collect();
        let mut node = branch(theme);
        for (title, glyph, entries, none, initially_open) in [
            ("Columns", "table", columns, "No columns", true),
            ("Indexes", "key", named(indexes, "key"), "No indexes", false),
            (
                "Triggers",
                "symbol-event",
                named(triggers, "symbol-event"),
                "No triggers",
                false,
            ),
        ] {
            let key = (profile, relation.to_owned(), title);
            let open = initially_open != self.explorer.subgroups.contains(&key);
            let id = format!("database-sub-{profile}-{relation}-{title}");
            node = node.child(
                self.tree_row(
                    SharedString::from(id.clone()),
                    Node::Sub(profile, relation.to_owned(), title),
                    depth + 1,
                    Some(open),
                    theme,
                    window,
                    cx,
                )
                .child(chevron(open, theme))
                .child(icon(glyph, 15., theme.muted))
                .child(label(t(title)))
                .on_click(cx.listener(move |view, _, _, cx| {
                    if !view.explorer.subgroups.remove(&key) {
                        view.explorer.subgroups.insert(key.clone());
                    }
                    cx.notify();
                })),
            );
            if !open {
                continue;
            }
            let mut children = branch(theme);
            if entries.is_empty() {
                children = children.child(empty(t(none), theme));
            }
            for (index, (glyph, name, declared, primary)) in entries.into_iter().enumerate() {
                let relation = relation.to_owned();
                children = children.child(
                    self.tree_row(
                        SharedString::from(format!("{id}-{index}")),
                        Node::Entry(profile, relation.clone(), title, index),
                        depth + 2,
                        None,
                        theme,
                        window,
                        cx,
                    )
                    .pl(px(ICON_START))
                    .child(icon(
                        glyph,
                        15.,
                        if primary { theme.success } else { theme.muted },
                    ))
                    .child(label(name))
                    .children(declared.map(|declared| meta(declared, theme).min_w_0().truncate()))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.command(Command::Structure(profile, relation.clone()), window, cx)
                    })),
                );
            }
            node = node.child(children);
        }
        node
    }
}
