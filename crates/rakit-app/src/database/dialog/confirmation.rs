use super::*;

impl DatabaseView {
    pub(in crate::database) fn confirm_write(
        &mut self,
        tab: u64,
        path: Option<PathBuf>,
        sql: String,
        flag: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = self
            .tabs
            .iter()
            .find(|entry| entry.id == tab)
            .and_then(|entry| self.label(entry.profile));
        let Some(label) = label else {
            return self.abandon(tab, &flag);
        };
        // Another dialog is open: the run is dropped rather than replacing it.
        if self.dialog.is_some() {
            return self.abandon(tab, &flag);
        }
        let dialog = Dialog::Write {
            tab,
            path,
            sql,
            label,
            flag,
        };
        self.show_focused(dialog, window, cx);
    }

    pub(super) fn write_preview(
        &self,
        tab: u64,
        path: Option<&std::path::Path>,
        label: &str,
        sql: &str,
        theme: Theme,
    ) -> AnyElement {
        let location = path.map(|path| path.display().to_string()).or_else(|| {
            let tab = self.tabs.iter().find(|entry| entry.id == tab)?;
            let profile = self.profiles.iter().find(|entry| entry.id == tab.profile)?;
            let target = profile.postgres.as_ref()?;
            Some(format!(
                "{}:{} / {}",
                target.host, target.port, target.database
            ))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(note(tf("Apply this statement to {0}?", &[label]), theme))
            .children(location.map(|location| note(location, theme)))
            .child(
                div()
                    .id("database-write-preview")
                    .max_h(px(160.))
                    .overflow_y_scroll()
                    .p(px(8.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.surface))
                    .font_family("Menlo")
                    .child(sql.to_owned()),
            )
            .into_any_element()
    }

    pub(super) fn delete_preview(
        &self,
        table: &str,
        count: usize,
        numbers: &[usize],
        theme: Theme,
    ) -> AnyElement {
        let question = if count == 1 {
            tf("Delete the selected row from {0}?", &[table])
        } else {
            tf(
                "Delete {0} selected rows from {1}?",
                &[&count.to_string(), table],
            )
        };
        let numbers: Vec<_> = numbers.iter().map(usize::to_string).collect();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(note(question, theme))
            .child(note(tf("Grid rows: {0}", &[&numbers.join(", ")]), theme))
            .into_any_element()
    }
}
