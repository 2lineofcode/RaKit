use super::*;

impl DatabaseView {
    pub(super) fn profile_items(&self, profile: i64) -> Vec<Item> {
        let Some(entry) = self.profiles.iter().find(|entry| entry.id == profile) else {
            return Vec::new();
        };
        let remove = Item::new("Remove connection", Command::Remove(profile)).separated();
        let rename = Item::new("Rename", Command::Rename(profile)).disabled(!self.writable);
        if entry.postgres.is_some() {
            let open = self.catalogs.get(&profile).is_some_and(Catalog::is_open);
            let mut items = vec![Item::new(
                if open { "Refresh" } else { "Open connection" },
                Command::Open(profile),
            )];
            if open {
                items.push(
                    Item::new("Close connection", Command::Close(profile))
                        .disabled(!self.can_close_connection(profile)),
                );
                if matches!(self.catalogs.get(&profile), Some(Catalog::Postgres(_))) {
                    items.push(Item::new("New query", Command::Query(profile)));
                    items.push(Item::new("ER Diagram", Command::Diagram(profile, None)));
                }
            }
            items.push(
                Item::new("Edit connection", Command::EditConnection(profile))
                    .disabled(!self.writable),
            );
            items.push(rename);
            items.push(remove.disabled(!self.writable));
            return items;
        }
        if entry.path.is_none() {
            return vec![rename, remove.disabled(!self.writable)];
        }
        let open = self.catalogs.get(&profile).is_some_and(Catalog::is_open);
        let mut items = vec![if open {
            Item::new("Refresh", Command::Open(profile))
        } else {
            Item::text(tf("Open {0}", &["SQLite"]), Command::Open(profile))
        }];
        if open {
            items.push(
                Item::new("Close connection", Command::Close(profile))
                    .disabled(!self.can_close_connection(profile)),
            );
        }
        items.push(Item::new("New query", Command::Query(profile)));
        if matches!(self.catalogs.get(&profile), Some(Catalog::Ready(_))) {
            items.push(Item::new("ER Diagram", Command::Diagram(profile, None)));
        }
        items.push(rename);
        items.push(
            Item::new("Locate File…", Command::Locate(profile))
                .disabled(!self.writable || self.busy || self.query_in_progress()),
        );
        items.push(remove.disabled(!self.writable));
        items
    }

    pub(super) fn profile_matches(&self, profile: &Profile, needle: &str) -> bool {
        needle.is_empty()
            || profile.label.to_lowercase().contains(needle)
            || matches!(self.catalogs.get(&profile.id), Some(Catalog::Ready(catalog))
                if catalog.relations.iter().any(|relation| relation.name.to_lowercase().contains(needle)))
            || matches!(self.catalogs.get(&profile.id), Some(Catalog::Postgres(catalog))
                if catalog.relations.iter().any(|relation| format!("{}.{}", relation.schema, relation.name).to_lowercase().contains(needle)))
    }

    pub(super) fn profile_branch(
        &self,
        profile: &Profile,
        needle: &str,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = profile.id;
        let available = profile.path.is_some() || profile.postgres.is_some();
        let catalog = self.catalogs.get(&id);
        let open = catalog.is_some() && (!needle.is_empty() || !self.collapsed.contains(&id));
        let group = SharedString::from(format!("database-profile-{id}"));
        let logo = div()
            .relative()
            .flex_none()
            // A profile of an engine that is no longer offered has no mark.
            .child(if available {
                driver_logo(profile.postgres.as_ref().map(|target| target.engine), 15.)
            } else {
                icon("server", 15., theme.secondary).into_any_element()
            })
            .when(catalog.is_some_and(Catalog::is_open), |logo| {
                logo.child(
                    div()
                        .absolute()
                        .right(px(-2.))
                        .bottom(px(-1.))
                        .size(px(7.))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(theme.panel))
                        .bg(rgb(theme.success)),
                )
            });
        let line = self
            .tree_row(
                group.clone(),
                Node::Profile(id),
                0,
                available.then_some(open),
                theme,
                window,
                cx,
            )
            .pr(px(27.))
            .when(available, |line| line.child(chevron(open, theme)))
            .when(!available, |line| line.pl(px(ICON_START)))
            .child(logo)
            .child(
                label(profile.label.clone())
                    .text_size(ui_text(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.heading)),
            )
            .when(!available, |line| {
                line.child(meta(t("Unavailable").to_owned(), theme))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    let items = view.profile_items(id);
                    view.open_menu(event.position, items, window, cx);
                }),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                if available {
                    view.toggle_profile(id, window, cx);
                }
            }));
        let mut node = div().flex().flex_col().child(
            div().relative().group(group.clone()).child(line).child(
                hover_actions(group.clone(), false).child(
                    action(
                        ("database-profile-menu", id as usize),
                        "ellipsis",
                        tf("Actions for {0}", &[&profile.label]),
                        theme,
                    )
                    .on_click(cx.listener(
                        move |view, event: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            let items = view.profile_items(id);
                            view.open_menu(event.position(), items, window, cx);
                        },
                    )),
                ),
            ),
        );
        if let Some(error) = self.catalog_refresh_errors.get(&id) {
            node = node
                .child(branch(theme).child(empty(t(error), theme).text_color(rgb(theme.error))));
        }
        if !open {
            return node;
        }
        match catalog {
            None => {}
            Some(Catalog::Loading) => {
                node = node.child(branch(theme).child(empty(t("Loading…"), theme)));
            }
            Some(Catalog::Failed(error)) => {
                node = node.child(
                    branch(theme).child(empty(t(error), theme).text_color(rgb(theme.error))),
                );
            }
            Some(Catalog::Ready(catalog)) => {
                let needle = if profile.label.to_lowercase().contains(needle) {
                    ""
                } else {
                    needle
                };
                let mut children = branch(theme);
                for kind in [Kind::Tables, Kind::Views] {
                    children = children.children(self.group(
                        (id, None, kind),
                        catalog.relations.iter().map(|relation| {
                            (relation.name.clone(), relation.name.as_str(), relation.view)
                        }),
                        needle,
                        theme,
                        window,
                        cx,
                    ));
                }
                if catalog.truncated {
                    children =
                        children.child(empty(t("Showing the first 500 tables and views."), theme));
                }
                if needle.is_empty() {
                    children = children.child(self.query_branch(
                        &Source::local(id),
                        None,
                        t("Query"),
                        1,
                        theme,
                        window,
                        cx,
                    ));
                }
                node = node.child(children);
            }
            Some(Catalog::Postgres(catalog)) => {
                let needle = if profile.label.to_lowercase().contains(needle) {
                    ""
                } else {
                    needle
                };
                let mut children = branch(theme);
                for group in catalog
                    .relations
                    .chunk_by(|left, right| left.schema == right.schema)
                {
                    let relations = group.iter().filter(|relation| {
                        needle.is_empty()
                            || format!("{}.{}", relation.schema, relation.name)
                                .to_lowercase()
                                .contains(needle)
                    });
                    let mut relations = relations.peekable();
                    if relations.peek().is_none() {
                        continue;
                    }
                    let schema_name = &group[0].schema;
                    let schema = if schema_name.is_empty() {
                        "Indexes".to_owned()
                    } else {
                        schema_name.clone()
                    };
                    let schema_node = Node::Schema(id, schema.clone());
                    let toggle = schema_node.clone();
                    let open = !needle.is_empty()
                        || !self
                            .explorer
                            .collapsed_schemas
                            .contains(&(id, schema.clone()));
                    children = children.child(
                        self.tree_row(
                            SharedString::from(format!("database-schema-{id}-{schema}")),
                            schema_node,
                            1,
                            Some(open),
                            theme,
                            window,
                            cx,
                        )
                        .child(chevron(open, theme))
                        .child(icon("folder", 15., theme.muted))
                        .child(label(schema.clone()))
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                view.toggle_node(&toggle, window, cx);
                            },
                        )),
                    );
                    if open {
                        let mut rows = branch(theme);
                        if self.server_engine(id) == Some(postgres::Engine::Postgres) {
                            for kind in [Kind::Tables, Kind::Views] {
                                rows = rows.children(self.group(
                                    (id, Some(schema.clone()), kind),
                                    group.iter().map(|relation| {
                                        (
                                            relation.qualified(),
                                            relation.name.as_str(),
                                            relation.view,
                                        )
                                    }),
                                    needle,
                                    theme,
                                    window,
                                    cx,
                                ));
                            }
                        } else {
                            for relation in relations {
                                rows = rows.child(self.relation(
                                    id,
                                    (relation.qualified(), &relation.name, relation.view),
                                    theme,
                                    window,
                                    cx,
                                ));
                            }
                        }
                        children = children.child(rows);
                    }
                }

                if needle.is_empty() && self.server_engine(id) == Some(postgres::Engine::Postgres) {
                    children = children.child(self.query_branch(
                        &Source::local(id),
                        None,
                        t("Query"),
                        1,
                        theme,
                        window,
                        cx,
                    ));
                }
                if catalog.truncated {
                    children =
                        children.child(empty(t("Showing the first 500 tables and views."), theme));
                }
                node = node.child(children);
            }
        }
        node
    }
}
