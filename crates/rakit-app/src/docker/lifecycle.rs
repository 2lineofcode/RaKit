use super::*;

impl DockerView {
    pub(crate) fn set_state(&mut self, open: bool, visible: bool, cx: &mut Context<Self>) {
        let was_open = std::mem::replace(&mut self.open, open);
        let active = open && visible;
        if was_open && !open {
            self.active = false;
            self.stop_work();
            self.leave_page();
        } else if self.active != active {
            self.active = active;
            if active {
                self.refresh(cx);
                if matches!(self.overlay, Overlay::Logs(_)) {
                    self.restart_logs(cx);
                }
            } else {
                self.stop_reads();
            }
        } else {
            return;
        }
        cx.notify();
    }

    /// Ends polling and log following.
    fn stop_reads(&mut self) -> Vec<async_channel::Receiver<()>> {
        self.reads += 1;
        let jobs = [
            self.refresh.take(),
            self.sampling.take(),
            self.inspecting.take(),
            self.page.job.take(),
        ];
        let mut waiting: Vec<_> = jobs.iter().flatten().map(ScanJob::finish).collect();
        self.refresh_timer = None;
        self.stats_timer = None;
        self.refresh_again = false;
        if let Overlay::Logs(logs) = &mut self.overlay {
            waiting.extend(logs.stop());
        }
        waiting
    }

    /// Cancels every child process and returns what signals that each is gone.
    pub(super) fn stop_work(&mut self) -> Vec<async_channel::Receiver<()>> {
        self.generation += 1;
        let mut waiting = self.stop_reads();
        let jobs = [
            self.action.take().map(|(job, _)| job),
            self.pull.take().map(|(job, ..)| job),
        ];
        waiting.extend(jobs.iter().flatten().map(ScanJob::finish));
        self.pull_status = None;
        waiting
    }

    pub(super) fn choose_context(&mut self, name: String, cx: &mut Context<Self>) {
        if self.context.as_ref().is_some_and(|c| c.name == name) && self.data.is_some() {
            return;
        }
        self.stop_work();
        self.collapsed_projects.clear();
        self.compose_filter = 0;
        self.dashboard_filter = 0;
        self.menu = None;
        self.picked.clear();
        self.image_filter = 0;
        self.folded_repositories.clear();
        self.selected_context = Some(name);
        self.docker = None;
        self.context = None;
        self.data = None;
        self.problem = None;
        self.notice = None;
        self.stats.clear();
        self.leave_page();
        self.refresh(cx);
        cx.notify();
    }
}
