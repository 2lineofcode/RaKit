use super::*;

struct Loaded {
    docker: Option<Docker>,
    contexts: Vec<docker::Context>,
    context: Option<docker::Context>,
    result: docker::Result<Data>,
}

/// Everything the page shows, read in one background pass.
fn load(
    program: Option<PathBuf>,
    selected: Option<String>,
    tab: Tab,
    // The first read also counts what the other tabs list, for the sidebar.
    first: bool,
    // Volumes already measured.
    measured: HashMap<String, String>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Loaded {
    let mut loaded = Loaded {
        docker: None,
        contexts: vec![],
        context: None,
        result: Ok(Data::default()),
    };
    loaded.result = (|| {
        let base = Docker::new(match program {
            Some(program) => program,
            None => docker::find_executable()?,
        });
        loaded.contexts = base.contexts(cancel)?;
        let context = match &selected {
            Some(name) => loaded.contexts.iter().find(|c| &c.name == name),
            None => loaded.contexts.iter().find(|c| c.current),
        }
        .filter(|context| !context.endpoint.is_empty())
        .cloned()
        .ok_or_else(|| docker::Error::Context(selected.clone().unwrap_or_default()))?;
        let docker = base.with_context(&context.name)?;
        loaded.context = Some(context);
        loaded.docker = Some(docker.clone());
        let mut data = Data {
            version: Some(docker.version(cancel)?),
            containers: docker.containers(cancel)?,
            ..Data::default()
        };
        match tab {
            Tab::Dashboard => data.host = Some(docker.host(cancel)?),
            Tab::Images => data.images = docker.images(cancel)?,
            Tab::Volumes => {
                data.volumes = docker.volumes(cancel)?;
                // Details are extra: the list stands without them.
                let _ = docker.date_volumes(&mut data.volumes, cancel);
                data.volume_sizes = measured;
                if data
                    .volumes
                    .iter()
                    .any(|volume| !data.volume_sizes.contains_key(&volume.name))
                {
                    data.volume_sizes = docker.volume_sizes(cancel).unwrap_or_default();
                }
            }
            Tab::Networks => {
                data.networks = docker.networks(cancel)?;
                let _ = docker.detail_networks(&mut data.networks, cancel);
            }
            Tab::Compose => {}
            Tab::Containers => {}
        }
        // The container tree offers Start and Stop only for projects that can run.
        if matches!(tab, Tab::Dashboard | Tab::Containers | Tab::Compose) {
            for project in data.containers.iter().filter_map(|c| c.project.as_ref()) {
                data.projects
                    .entry(project.name.clone())
                    .or_insert_with(|| project.validate().err().map(|e| e.detail().to_owned()));
            }
        }
        if first {
            // A count that cannot be read must not take the page with it.
            if tab != Tab::Images {
                data.images = docker.images(cancel).unwrap_or_default();
            }
            if tab != Tab::Volumes {
                data.volumes = docker.volumes(cancel).unwrap_or_default();
            }
            if tab != Tab::Networks {
                data.networks = docker.networks(cancel).unwrap_or_default();
            }
        }
        hide_internal(&mut data);
        Ok(data)
    })();
    loaded
}

/// Leaves out Kiri's own builder with its state volume and image, as Kiri does,
/// so both apps count the same things.
fn hide_internal(data: &mut Data) {
    let (internal, containers): (Vec<Container>, _) = std::mem::take(&mut data.containers)
        .into_iter()
        .partition(|c| c.internal);
    data.containers = containers;
    for builder in internal {
        let state = format!("{}_state", builder.name);
        data.volumes.retain(|volume| volume.name != state);
        // Kept when something of the user's runs the same image.
        if !data
            .containers
            .iter()
            .any(|c| c.image_id == builder.image_id)
        {
            data.images.retain(|image| image.id != builder.image_id);
        }
    }
}

impl DockerView {
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        if let Some(job) = &self.refresh {
            // Whatever is in flight may predate a change or show another tab.
            job.stop();
            self.refresh_again = true;
            return;
        }
        self.refresh_timer = None;
        let (job, finished) = ScanJob::new(());
        let cancel = job.cancel.clone();
        self.refresh = Some(job);
        let (program, selected, tab) = (
            self.program.clone(),
            self.selected_context.clone(),
            self.tab,
        );
        let reads = self.reads;
        let first = self.data.is_none();
        let measured = self
            .data
            .as_ref()
            .map(|data| data.volume_sizes.clone())
            .unwrap_or_default();
        let task = cx.background_spawn({
            let cancel = cancel.clone();
            async move {
                let _finished = finished;
                load(program, selected, tab, first, measured, &cancel)
            }
        });
        cx.spawn(async move |view, cx| {
            let loaded = task.await;
            let _ = view.update(cx, |view, cx| {
                if view.reads != reads || !view.active {
                    return;
                }
                // Read before the job goes: dropping it raises the flag.
                let cancelled = cancel.load(Ordering::Acquire);
                view.refresh = None;
                if std::mem::take(&mut view.refresh_again) || cancelled {
                    view.refresh(cx);
                    return;
                }
                view.apply(loaded, tab, cx);
                view.refresh_timer = Some(cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(REFRESH).await;
                    let _ = view.update(cx, |view, cx| view.refresh(cx));
                }));
                view.sample(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply(&mut self, loaded: Loaded, tab: Tab, cx: &mut Context<Self>) {
        // A slow CLI reports no contexts at all. Keep the ones on screen.
        if matches!(loaded.result, Err(docker::Error::Timeout)) && self.data.is_some() {
            self.notice = Some(t("Docker did not answer in time.").into());
            return;
        }
        self.contexts = loaded.contexts;
        let names: Vec<SharedString> = self
            .contexts
            .iter()
            .map(|c| c.name.clone().into())
            .collect();
        let chosen = loaded
            .context
            .as_ref()
            .map(|c| c.name.clone())
            .or_else(|| self.selected_context.clone());
        let index = chosen
            .and_then(|name| self.contexts.iter().position(|c| c.name == name))
            .unwrap_or(0);
        self.contexts_menu.update(cx, |menu, cx| {
            menu.items = names;
            menu.selected = index;
            cx.notify();
        });
        self.context = loaded.context;
        self.docker = loaded.docker;
        match loaded.result {
            Ok(mut data) => {
                // Keep what other tabs read, so switching back is not empty.
                if let Some(old) = self.data.take() {
                    if tab != Tab::Dashboard {
                        data.host = old.host;
                    }
                    if tab != Tab::Images {
                        data.images = old.images;
                    }
                    if tab != Tab::Volumes {
                        data.volumes = old.volumes;
                        data.volume_sizes = old.volume_sizes;
                    }
                    if tab != Tab::Networks {
                        data.networks = old.networks;
                    }
                    if !matches!(tab, Tab::Dashboard | Tab::Containers | Tab::Compose) {
                        data.projects = old.projects;
                    }
                }
                let ids: HashSet<&str> = data.containers.iter().map(|c| c.id.as_str()).collect();
                self.stats.retain(|id, _| ids.contains(id.as_str()));
                if self.selected.as_deref().is_some_and(|id| !ids.contains(id)) {
                    self.clear_container();
                }
                self.collapsed_projects
                    .retain(|name| data.projects.contains_key(name));
                let references: HashSet<String> = data
                    .images
                    .iter()
                    .map(|image| image.reference())
                    .chain(data.volumes.iter().map(|volume| volume.name.clone()))
                    .chain(data.networks.iter().map(|network| network.id.clone()))
                    .collect();
                self.picked.retain(|picked| references.contains(picked));
                self.data = Some(data);
                self.problem = None;
            }
            Err(error) => {
                self.data = None;
                self.stats.clear();
                self.leave_page();
                self.problem = Some(error);
            }
        }
    }

    /// CPU and memory, on the tabs that show them, one sample at a time.
    pub(super) fn sample(&mut self, cx: &mut Context<Self>) {
        let wanted = matches!(self.tab, Tab::Dashboard | Tab::Containers | Tab::Compose)
            && matches!(self.overlay, Overlay::None);
        let running = self
            .data
            .as_ref()
            .is_some_and(|data| data.containers.iter().any(|c| c.state != State::Stopped));
        if !self.active || self.sampling.is_some() || self.stats_timer.is_some() || !wanted {
            return;
        }
        if !running {
            self.stats.clear();
            return;
        }
        let Some(docker) = self.docker.clone() else {
            return;
        };
        let (job, finished) = ScanJob::new(());
        let cancel = job.cancel.clone();
        self.sampling = Some(job);
        let reads = self.reads;
        let task = cx.background_spawn(async move {
            let _finished = finished;
            docker.stats(&cancel)
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                if view.reads != reads || !view.active {
                    return;
                }
                view.sampling = None;
                // Only what is listed, so totals leave out what is hidden.
                let listed: HashSet<&str> = view
                    .data
                    .iter()
                    .flat_map(|data| &data.containers)
                    .map(|c| c.id.as_str())
                    .collect();
                view.stats = result
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|stats| listed.contains(stats.id.as_str()))
                    .map(|stats| (stats.id.clone(), stats))
                    .collect();
                view.stats_timer = Some(cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(REFRESH).await;
                    let _ = view.update(cx, |view, cx| {
                        view.stats_timer = None;
                        view.sample(cx);
                    });
                }));
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Loaded, docker};
    #[gpui::test]
    fn timeout_preserves_the_current_container(cx: &mut gpui::TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let (view, cx) = crate::docker::tests::open(directory.path(), cx);
        view.update_in(cx, |view, window, cx| {
            let id = view.data.as_ref().unwrap().containers[0].id.clone();
            view.open_container(id, window, cx);
        });
        cx.run_until_parked();
        view.update(cx, |view, cx| {
            view.apply(
                Loaded {
                    docker: None,
                    contexts: vec![],
                    context: None,
                    result: Err(docker::Error::Timeout),
                },
                view.tab,
                cx,
            );
            assert!(view.opened().is_some() && view.page.detail.is_some());
            assert!(view.docker.is_some() && view.notice.is_some());
        });
    }
}
