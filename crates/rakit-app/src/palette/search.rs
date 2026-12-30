//! Searchable actions, stable recent keys, grouping and ranking.

use super::*;

use super::sources::project_items;

impl Palette {
    /// What the list shows, group by group.
    pub(super) fn groups(&self, cx: &App) -> Vec<Group> {
        let raw = self.query.read(cx).value();
        if let Some(query) = raw.strip_prefix("agents:") {
            let query = query.trim().to_lowercase();
            let items = self
                .agents
                .iter()
                .filter(|agent| agent.label.to_lowercase().contains(&query))
                .cloned()
                .collect();
            return vec![Group {
                label: t("Agent Inbox"),
                items,
            }];
        }
        if let Some(name) = raw.strip_prefix("workspace:") {
            let name = name.trim();
            let label = if name.is_empty() {
                t("Workspace name").to_owned()
            } else {
                format!("{} · {name}", t("Save workspace"))
            };
            let items = vec![Item {
                detail: t(
                    "Active tab, matching Saved Commands, running tunnels and connected database",
                )
                .into(),
                ..item(
                    "save-workspace",
                    label,
                    "terminal",
                    Target::Choice(Choice::SaveProject(name.to_owned())),
                )
            }];
            return vec![Group {
                label: t("Project Workspaces"),
                items,
            }];
        }
        if let Some(query) = raw.strip_prefix("projects:") {
            let query = query.trim().to_lowercase();
            let mut items = project_items(cx);
            items.retain(|item| {
                format!("{} {}", item.label, item.detail)
                    .to_lowercase()
                    .contains(&query)
            });
            return vec![Group {
                label: t("Recent projects"),
                items,
            }];
        }
        if raw.starts_with('@') {
            let items = match &self.files {
                Some(Ok((items, _))) => items.clone(),
                _ => Vec::new(),
            };
            return vec![Group { label: "", items }];
        }
        let saved_only = raw.starts_with('>');
        let query = raw.strip_prefix('>').unwrap_or(&raw).trim().to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        let mut commands: Vec<Item> = self
            .saved
            .iter()
            .map(|entry| Item {
                category: Some(t("Saved Commands")),
                detail: entry
                    .command
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(100)
                    .collect(),
                ..item(
                    format!("command:{}", entry.id.unwrap_or_default()),
                    entry.name.clone(),
                    "terminal",
                    Target::Saved(entry.clone()),
                )
            })
            .collect();
        if !saved_only {
            commands.push(item(
                "new-saved-command",
                t("New saved command"),
                "plus",
                Target::NewSaved,
            ));
        }
        let mut groups = vec![Group {
            label: t("Saved Commands"),
            items: commands,
        }];
        if !saved_only {
            groups.push(Group {
                label: t("Project tasks"),
                items: self
                    .tasks
                    .iter()
                    .map(|command| Item {
                        category: Some(t("Project tasks")),
                        alias: "Project tasks",
                        ..item(
                            format!("task:{command}"),
                            command.clone(),
                            "terminal",
                            Target::Choice(Choice::Insert(command.clone(), true)),
                        )
                    })
                    .collect(),
            });
            let mut hosts = self.hosts.clone();
            if self.data.is_writable() {
                hosts.push(named(
                    "action:new-ssh",
                    "New SSH host",
                    "plus",
                    Choice::NewSsh,
                ));
            }
            groups.push(Group {
                label: "SSH",
                items: hosts,
            });
            let mut notes = self.notes.clone();
            if self.data.is_writable() {
                notes.push(named(
                    "action:new-note",
                    "New note",
                    "plus",
                    Choice::NewNote,
                ));
            }
            groups.push(Group {
                label: t("Notes"),
                items: notes,
            });
            groups.push(Group {
                label: t("Database"),
                items: self.databases.clone(),
            });
            self.add_navigation(&mut groups);
            let mut projects = vec![named(
                "action:name-project",
                "Save Active Tab as Workspace…",
                "plus",
                Choice::NameProject,
            )];
            projects.extend(self.projects.iter().map(|name| {
                item(
                    format!("project:{name}"),
                    name.clone(),
                    "terminal",
                    Target::Choice(Choice::OpenProject(name.clone())),
                )
            }));
            groups.push(Group {
                label: t("Project Workspaces"),
                items: projects,
            });
            groups.push(Group {
                label: t("Project Startup"),
                items: self
                    .projects
                    .iter()
                    .map(|name| Item {
                        alias: "Project Startup",
                        detail: t("Review local commands before running").into(),
                        ..item(
                            format!("startup:{name}"),
                            tf("Start project · {0}", &[name]),
                            "terminal",
                            Target::Choice(Choice::StartProject(name.clone())),
                        )
                    })
                    .collect(),
            });
            let mut recent_projects = project_items(cx);
            if raw.trim().is_empty() {
                recent_projects.truncate(RECENT_PROJECTS);
            }
            groups.push(Group {
                label: t("Recent projects"),
                items: recent_projects,
            });
            self.add_terminal_actions(&mut groups);
        }
        if query.is_empty() {
            if saved_only {
                return groups;
            }
            let mut recent = Vec::new();
            for key in &self.recent {
                for group in &mut groups {
                    if let Some(at) = group.items.iter().position(|item| item.key == *key) {
                        recent.push(group.items.remove(at));
                    }
                }
            }
            groups.insert(
                0,
                Group {
                    label: t("Recent"),
                    items: recent,
                },
            );
            return groups;
        }
        if !saved_only {
            groups.push(Group {
                label: t("Settings"),
                items: setting_items(&terms, cx),
            });
        }
        let text = |group: &str, item: &Item| {
            format!("{} {} {} {group}", item.label, item.alias, item.detail).to_lowercase()
        };
        // The saved command itself is searched beyond the shortened detail.
        let matched = |group: &str, item: &Item| {
            let mut text = text(group, item);
            if let Target::Saved(entry) = &item.target {
                text.push(' ');
                text.push_str(&entry.command.to_lowercase());
            }
            terms.iter().all(|term| text.contains(term))
        };
        let mut found: Vec<Item> = groups
            .iter()
            .flat_map(|group| group.items.iter().filter(|item| matched(group.label, item)))
            .cloned()
            .collect();
        if found.is_empty() && terms.len() == 1 && query.len() >= 2 {
            found = fuzzy_items(&groups, &query);
        }
        found.sort_by_key(|item| {
            let label = item.label.to_lowercase();
            if label == query {
                0
            } else if label.starts_with(&query) {
                1
            } else if terms.iter().all(|term| label.contains(term)) {
                2
            } else {
                3
            }
        });
        if saved_only {
            found.retain(|item| matches!(item.target, Target::Saved(_)));
            for item in &mut found {
                item.category = None;
            }
            return vec![Group {
                label: t("Saved Commands"),
                items: found,
            }];
        }
        vec![Group {
            label: "",
            items: found,
        }]
    }

    fn chorded(
        &self,
        key: &str,
        label: &'static str,
        glyph: &'static str,
        shortcut: &str,
        choice: Choice,
    ) -> Item {
        let chord = keybindings::shortcut_label(&self.shortcuts, shortcut);
        Item {
            shortcut: (!chord.is_empty()).then_some(chord),
            ..named(key, label, glyph, choice)
        }
    }

    fn add_navigation(&self, groups: &mut Vec<Group>) {
        let mut go = vec![
            self.chorded(
                "action:agent-dashboard",
                "Agent Dashboard",
                "terminal",
                "workspace:agent-dashboard",
                Choice::AgentDashboard,
            ),
            named(
                "action:agent-inbox",
                "Agent Inbox",
                "terminal",
                Choice::AgentInbox,
            ),
            named(
                "action:broadcast",
                "Broadcast draft to all panes in this tab",
                "terminal",
                Choice::Broadcast,
            ),
            self.chorded(
                "page:system-monitor",
                "System Monitor",
                "pulse",
                "workspace:system-monitor",
                Choice::SystemMonitor,
            ),
            self.chorded(
                "page:notes",
                "Notes",
                "file-text",
                "workspace:notes",
                Choice::Notes,
            ),
            self.chorded(
                "page:docker",
                "Docker",
                "docker-container",
                "workspace:docker",
                Choice::Docker,
            ),
            named(
                "page:database",
                "Database workspace",
                "database",
                Choice::OpenDatabase,
            ),
            named("page:terminal", "Terminal", "terminal", Choice::Terminal),
            self.chorded(
                "page:ssh",
                "SSH",
                "server",
                "workspace:ssh",
                Choice::OpenSsh,
            ),
            self.chorded(
                "page:settings",
                "Settings",
                "settings",
                "workspace:settings",
                Choice::OpenSettings,
            ),
        ];
        if self.cwd.is_some() {
            go.push(named(
                "action:git-changes",
                "Open Git Changes",
                "terminal",
                Choice::GitChanges,
            ));
        }
        groups.push(Group {
            label: t("Go to"),
            items: go,
        });
        groups.push(Group {
            label: t("Network Tools"),
            items: crate::network::palette_tabs()
                .map(|(tab, key, label)| named(key, label, "server", Choice::Network(tab)))
                .collect(),
        });
    }

    fn add_terminal_actions(&self, groups: &mut Vec<Group>) {
        groups.push(Group {
            label: t("Terminal"),
            items: vec![
                self.chorded(
                    "action:reopen-tab",
                    "Reopen Closed Tab",
                    "terminal",
                    "terminal:reopen-tab",
                    Choice::ReopenTab,
                ),
                self.chorded(
                    "action:new-tab",
                    "New Tab",
                    "plus",
                    "terminal:new-tab",
                    Choice::NewTab,
                ),
                self.chorded(
                    "action:split-right",
                    "Split Right",
                    "terminal",
                    "terminal:split-right",
                    Choice::SplitRight,
                ),
                self.chorded(
                    "action:split-down",
                    "Split Down",
                    "terminal",
                    "terminal:split-down",
                    Choice::SplitDown,
                ),
                self.chorded(
                    "action:maximize-pane",
                    "Maximize Pane",
                    "screen-full",
                    "terminal:maximize",
                    Choice::MaximizePane,
                ),
                self.chorded(
                    "action:close-pane",
                    "Close Pane",
                    "terminal",
                    "workspace:close",
                    Choice::ClosePane,
                ),
                self.chorded(
                    "action:zen",
                    "Toggle Zen Mode",
                    "screen-full",
                    "workspace:zen",
                    Choice::Zen,
                ),
                self.chorded(
                    "action:floating",
                    "Toggle Floating Terminal",
                    "window",
                    "workspace:floating-terminal",
                    Choice::Floating,
                ),
                self.chorded(
                    "action:sync-scroll",
                    "Toggle Synchronized Scrolling",
                    "terminal",
                    "terminal:sync-scroll",
                    Choice::SyncScroll,
                ),
            ],
        });
        groups.push(Group {
            label: t("Appearance"),
            items: vec![
                named("themes", "Change Theme", "settings", Choice::Themes),
                Item {
                    detail: t("Terminal").into(),
                    ..named(
                        "background-animation",
                        "Terminal Background",
                        "terminal",
                        Choice::Background,
                    )
                },
            ],
        });
    }

    pub(super) fn entries(&self, cx: &App) -> Vec<Item> {
        self.groups(cx)
            .into_iter()
            .flat_map(|group| group.items)
            .collect()
    }
}

pub(super) fn fuzzy_items(groups: &[Group], query: &str) -> Vec<Item> {
    let matcher = SkimMatcherV2::default().element_limit(65_536);
    let mut results: Vec<_> = groups
        .iter()
        .flat_map(|group| &group.items)
        .filter_map(|item| {
            [item.label.as_str(), item.alias]
                .into_iter()
                .filter_map(|label| matcher.fuzzy_match(&label.to_lowercase(), query))
                .max()
                .map(|score| (item, score))
        })
        .collect();
    results.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
    results.into_iter().map(|(item, _)| item.clone()).collect()
}

/// Settings rows and tabs that name one of the terms.
fn setting_items(terms: &[&str], cx: &App) -> Vec<Item> {
    let mut items = Vec::new();
    for &(destination, tab, labels) in SETTINGS {
        let section = if tab.is_empty() {
            destination.to_owned()
        } else {
            format!("{destination} › {tab}")
        };
        let path = format!("Settings › {section}");
        let entry = |label: Option<&'static str>| {
            let name = label.map_or_else(|| section.clone(), str::to_owned);
            Item {
                detail: if label.is_some() {
                    path.clone()
                } else {
                    t("Settings").into()
                },
                ..item(
                    format!("setting:{destination}/{tab}/{}", label.unwrap_or_default()),
                    name,
                    "settings",
                    Target::Choice(Choice::Settings(destination, tab, label)),
                )
            }
        };
        if !tab.is_empty() {
            items.push(entry(None));
        }
        for &label in labels
            .iter()
            .filter(|label| crate::settings::visible(label, cx))
        {
            let name = label.to_lowercase();
            if terms.iter().any(|term| name.contains(term)) {
                items.push(entry(Some(label)));
            }
        }
    }
    items
}
