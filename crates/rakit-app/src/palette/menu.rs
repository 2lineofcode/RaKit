//! Context menus for saved commands and recent projects.

use super::*;

impl Palette {
    /// The actions of the selected saved command or project, below its row.
    pub(super) fn open_actions(&mut self, cx: &mut Context<Self>) {
        let menu = self
            .entries(cx)
            .into_iter()
            .nth(self.selected)
            .and_then(|item| match item.target {
                Target::Saved(entry) => Some(Menu::Saved(entry)),
                Target::Project(project) => Some(Menu::Project(project)),
                _ => None,
            });
        if let Some(menu) = menu {
            self.open_menu(menu, self.row.get(), cx);
        }
    }

    pub(super) fn open_menu(
        &mut self,
        menu: Menu,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.menu = Some((menu, position));
        self.menu_row = 0;
        cx.notify();
    }

    /// Up and down move within a project's menu while it is open.
    pub(super) fn arrow(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some((Menu::Project(project), _)) = &self.menu else {
            return self.step(forward, cx);
        };
        cx.stop_propagation();
        let count = self.project_actions(project, cx).len();
        self.menu_row = (self.menu_row + if forward { 1 } else { count - 1 }) % count;
        cx.notify();
    }

    pub(super) fn project_actions(
        &self,
        project: &Project,
        cx: &App,
    ) -> Vec<(String, ProjectAction)> {
        let missing = crate::recent::is_missing(&project.path, cx);
        let mut actions = Vec::new();
        if missing {
            actions.push((t("Locate folder…").to_owned(), ProjectAction::Locate));
        } else {
            actions.push((t("Open in new tab").to_owned(), ProjectAction::Open));
        }
        if let Some(name) = project
            .workspace
            .as_ref()
            .filter(|name| self.projects.contains(name))
        {
            actions.push((
                tf("Open workspace · {0}", &[name]),
                ProjectAction::Workspace,
            ));
            actions.push((tf("Start project · {0}", &[name]), ProjectAction::Start));
        }
        let pin = if project.pinned {
            "Unpin project"
        } else {
            "Pin project"
        };
        actions.push((t(pin).to_owned(), ProjectAction::Pin));
        actions.push((t("Remove from recent").to_owned(), ProjectAction::Remove));
        actions
    }

    pub(super) fn run_project_action(
        &mut self,
        project: Project,
        action: ProjectAction,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        let choice = match action {
            ProjectAction::Open => Choice::ProjectFolder(project.path),
            ProjectAction::Locate => Choice::LocateProject(project.path),
            ProjectAction::Workspace => Choice::OpenProject(project.workspace.unwrap_or_default()),
            ProjectAction::Start => Choice::StartProject(project.workspace.unwrap_or_default()),
            // The list stays open to manage more.
            ProjectAction::Pin => {
                crate::recent::set_pinned(&self.data, project.path, !project.pinned, cx);
                return cx.notify();
            }
            ProjectAction::Remove => {
                crate::recent::remove(&self.data, project.path, cx);
                return cx.notify();
            }
        };
        cx.emit(Event::Choose(choice));
    }

    /// Show the recent projects with the actions of one of them open.
    pub fn show_project(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.query.update(cx, |query, cx| {
            query.set_value("", window, cx);
            query.insert("projects:", window, cx);
        });
        self.query_changed(window, cx);
        let found = self
            .entries(cx)
            .into_iter()
            .enumerate()
            .find_map(|(at, item)| match item.target {
                Target::Project(project) if project.path == path => Some((at, project)),
                _ => None,
            });
        if let Some((at, project)) = found {
            self.selected = at;
            let viewport = window.viewport_size();
            let position = point(viewport.width / 2., viewport.height / 2.);
            self.open_menu(Menu::Project(project), position, cx);
        }
    }

    pub(super) fn command_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (entry, position) = self.menu.clone()?;
        let theme = Prefs::get(cx).theme;
        let entry = match entry {
            Menu::Saved(entry) => entry,
            Menu::Project(project) => return Some(self.project_menu(project, position, cx)),
        };
        let menu = ui::menu(theme)
            .min_w(px(170.))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .child(
                ui::menu_item("edit-saved", t("Edit saved command"), false, true, theme).on_click(
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.menu = None;
                        this.edit(entry.clone(), window, cx);
                    }),
                ),
            );
        Some(
            deferred(
                anchored()
                    .position(position)
                    .child(menu.menu_in("palette-menu")),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    fn project_menu(
        &self,
        project: Project,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Prefs::get(cx).theme;
        let rows = self
            .project_actions(&project, cx)
            .into_iter()
            .enumerate()
            .map(|(index, (label, action))| {
                let project = project.clone();
                ui::menu_item(
                    ("project-action", index),
                    label,
                    false,
                    self.menu_row == index,
                    theme,
                )
                .debug_selector(move || format!("project-action-{index}"))
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.menu_row != index {
                        this.menu_row = index;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.run_project_action(project.clone(), action, cx);
                }))
            })
            .collect::<Vec<_>>();
        let menu = ui::menu(theme)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .children(rows);
        deferred(
            anchored()
                .position(position)
                .child(menu.menu_in("project-menu")),
        )
        .with_priority(2)
        .into_any_element()
    }
}
