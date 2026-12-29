//! Query plans use the same read-only worker, cancellation and result limits as Run.
use super::{DatabaseView, Prefs};
use crate::{prefs::ui_text, ui};
use gpui::{prelude::*, *};
use rakit_core::{
    database::{postgres::query::PLAN_PREFIX, sqlite::Rows},
    i18n::t,
    theme::Theme,
};
use std::collections::HashMap;

pub(super) const SQLITE_PREFIX: &str = "EXPLAIN QUERY PLAN ";

fn tree(data: &Rows, postgres: bool) -> Vec<(String, bool)> {
    let mut depths = HashMap::new();
    data.rows
        .iter()
        .filter_map(|row| {
            if postgres {
                // PostgreSQL's text format already indents child nodes and their details.
                let line = row.first()?.as_ref()?;
                let node = line.trim_start().trim_start_matches("->").trim_start();
                let scan =
                    node.starts_with("Seq Scan on ") || node.starts_with("Parallel Seq Scan on ");
                return Some((line.clone(), scan));
            }
            let id = row.first()?.as_deref()?;
            let parent = row.get(1)?.as_deref()?;
            let detail = row.get(3)?.as_deref()?;
            let depth = depths.get(parent).copied().unwrap_or(0);
            depths.insert(id, depth + 1);
            let scan = detail.starts_with("SCAN ")
                && !detail.contains(" USING ")
                && !detail.starts_with("SCAN CONSTANT ");
            Some((format!("{}↳ {detail}", "  ".repeat(depth)), scan))
        })
        .collect()
}

impl DatabaseView {
    pub(super) fn plan_view(&self, id: u64, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let query = self.query(id)?;
        let data = query.rows.as_ref()?;
        let pg = query.ran.starts_with(PLAN_PREFIX);
        if !pg && !query.ran.starts_with(SQLITE_PREFIX) {
            return None;
        }
        let lines = tree(data, pg);
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(t("Query plan"));
        if data.truncated {
            header = header.child(t("Result truncated"));
        }
        let settings = &Prefs::get(cx).settings;
        if settings.ai.enabled && settings.ai_features.sql {
            header = header.child(
                ui::button("plan-ai", t("Review in SQL AI"), theme)
                    .tab_index(0)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let Some(query) = view.query(id) else { return };
                        let Some(data) = &query.rows else { return };
                        let mut context = format!("{}\n\nQuery plan:\n", query.ran);
                        for (line, _) in tree(data, pg) {
                            context.push_str(&line);
                            context.push('\n');
                        }
                        if data.truncated {
                            context.push_str(t("Result truncated"));
                        }
                        view.review_sql(id, Some(context), window, cx);
                    })),
            );
        }
        Some(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .p(px(12.))
                .gap(px(8.))
                .text_size(ui_text(12.))
                .child(header)
                .child(
                    div()
                        .id(("plan-tree", id))
                        .flex_1()
                        .min_h_0()
                        .overflow_scroll()
                        .children(lines.into_iter().map(|(line, scan)| {
                            div()
                                .whitespace_nowrap()
                                .when(scan, |row| row.text_color(rgb(theme.warning)))
                                .child(line)
                                .when(scan, |row| row.child(format!("  ⚠ {}", t("Full scan"))))
                        })),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::tree;
    use rakit_core::database::sqlite::Rows;
    #[test]
    fn explain_plan_nests_children_and_marks_only_full_scans() {
        let mut data = Rows::default();
        for (id, parent, label) in [
            ("3", "0", "SUBQUERY"),
            ("8", "3", "SCAN t"),
            ("9", "0", "SEARCH a USING INDEX i"),
        ] {
            data.rows.push(vec![
                Some(id.into()),
                Some(parent.into()),
                None,
                Some(label.into()),
            ]);
        }
        let lines = tree(&data, false);
        assert_eq!(lines[1], ("  ↳ SCAN t".into(), true));
        assert_eq!(lines[2], ("↳ SEARCH a USING INDEX i".into(), false));
        data.rows = vec![vec![Some("  ->  Parallel Seq Scan on t".into())]];
        assert!(tree(&data, true)[0].1);
    }
}
