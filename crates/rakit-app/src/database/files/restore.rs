use super::*;
use crate::database::{Content, TABS, properties, result};

impl DatabaseView {
    pub(in crate::database) fn resume_view(
        &mut self,
        mut saved: crate::workspace::state::Database,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::workspace::state::DatabaseContent;
        self.explorer.width = saved.width.map(|width| width.clamp(160., 600.));
        self.explorer.hidden = saved.explorer_hidden;
        self.collapsed = saved
            .collapsed
            .into_iter()
            .take(256)
            .filter(|id| self.profiles.iter().any(|profile| profile.id == *id))
            .collect();
        if !self.tabs.is_empty() || saved.tabs.is_empty() {
            return;
        }
        saved.tabs.truncate(TABS);
        let sources: HashSet<_> = saved
            .tabs
            .iter()
            .filter_map(|tab| match &tab.content {
                DatabaseContent::File { owner, link, .. } if self.supports_query_files(*owner) => {
                    Some(Source {
                        owner: *owner,
                        link: link.clone(),
                    })
                }
                _ => None,
            })
            .collect();
        let files = self.documents.files.clone();
        let data = self.data.clone();
        self.restoring_view = true;
        cx.spawn_in(window, async move |view, cx| {
            let snapshots = cx
                .background_spawn(async move {
                    let Ok(mut files) = files.lock() else {
                        return Vec::new();
                    };
                    sources
                        .into_iter()
                        .filter_map(|source| {
                            let snapshot = files.action(&data, &source, Action::List).ok()?;
                            Some((source, snapshot))
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.restoring_view = false;
                if !view.tabs.is_empty() || view.dialog.is_some() {
                    cx.notify();
                    return;
                }
                for (source, snapshot) in snapshots {
                    view.file_snapshot(&source, snapshot);
                }
                let focus = window.focused(cx);
                let mut active = None;
                for (index, tab) in saved.tabs.into_iter().enumerate() {
                    if !view
                        .profiles
                        .iter()
                        .any(|profile| profile.id == tab.profile)
                    {
                        continue;
                    }
                    let previous = view.active;
                    let (tab_state_table, tab_state_diagram) = (tab.table, tab.diagram);
                    match tab.content {
                        DatabaseContent::Query => {
                            view.open_query(tab.profile, String::new(), window, cx)
                        }
                        DatabaseContent::File { owner, link, id } => {
                            view.open_document(Source { owner, link }, id, window, cx);
                        }
                        DatabaseContent::Table {
                            name,
                            properties,
                            diagram,
                        } => {
                            if diagram {
                                view.open_diagram(tab.profile, Some(name), window, cx);
                            } else {
                                view.open_relation(tab.profile, name, properties, window, cx);
                            }
                        }
                        DatabaseContent::Diagram => {
                            view.open_diagram(tab.profile, None, window, cx)
                        }
                    }
                    if let Some(id) = view.active.filter(|id| Some(*id) != previous) {
                        let mut needs_reload = false;
                        let diagram = view.tab(id).and_then(|tab| match &mut tab.content {
                            Content::Table(table) => {
                                if let Some(saved) = tab_state_table {
                                    table.section = properties::SECTIONS
                                        .get(saved.section)
                                        .map_or(Default::default(), |(section, ..)| *section);
                                    if result::PAGE_SIZES.contains(&saved.size) {
                                        needs_reload =
                                            table.grid.size != saved.size || saved.offset != 0;
                                        table.grid.size = saved.size;
                                        table.grid.offset = saved.offset;
                                    }
                                }
                                table.diagram.clone()
                            }
                            Content::Diagram(diagram) => Some(diagram.clone()),
                            Content::Query(_) => None,
                        });
                        if let (Some(diagram), Some(saved)) = (diagram, tab_state_diagram) {
                            diagram.update(cx, |diagram, cx| {
                                diagram.restore_view(saved);
                                cx.notify();
                            });
                        }
                        if needs_reload {
                            view.reload(id, cx);
                        }
                    }
                    if saved.active == Some(index) && view.active != previous {
                        active = view.active;
                    }
                }
                view.active = active.or(view.active);
                if let Some(focus) = focus {
                    focus.focus(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}
