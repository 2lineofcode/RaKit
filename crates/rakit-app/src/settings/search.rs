//! Search ranking, result rows and keyboard selection.

use super::*;

/// Destination, tab, and the matching rows with their rank.
type Matches = (&'static str, &'static str, Vec<(&'static str, u8)>);

pub(crate) fn visible(label: &str, cx: &App) -> bool {
    if label != "Accent color" {
        return true;
    }
    let prefs = Prefs::get(cx);
    if prefs.theme.dark {
        prefs.settings.appearance_dark == "rakit-dark"
    } else {
        prefs.settings.appearance_light == "rakit-light"
    }
}

/// Settings matching `query`, grouped by tab and ordered by how well they match.
fn matches(query: &str, cx: &App) -> Vec<Matches> {
    let query = query.trim().to_lowercase();
    let terms: Vec<_> = query.split_whitespace().collect();
    let mut groups: Vec<_> = SETTINGS
        .iter()
        .filter_map(|&(destination, tab, labels)| {
            let category = format!("{destination} {tab} {destination} › {tab}").to_lowercase();
            let mut found: Vec<_> = labels
                .iter()
                .filter(|label| visible(label, cx))
                .filter_map(|&label| {
                    let name = label.to_lowercase();
                    // The label as shown is searchable in any language, next to the English one.
                    let shown = t(label).to_lowercase();
                    let named = |term: &&str| name.contains(*term) || shown.contains(*term);
                    let hit = terms
                        .iter()
                        .all(|term| category.contains(term) || named(term));
                    hit.then(|| {
                        let rank = if name == query || shown == query {
                            0
                        } else if name.starts_with(&query) || shown.starts_with(&query) {
                            1
                        } else if terms.iter().any(named) {
                            2
                        } else {
                            3
                        };
                        (label, rank)
                    })
                })
                .collect();
            found.sort_by_key(|(_, rank)| *rank);
            (!found.is_empty()).then_some((destination, tab, found))
        })
        .collect();
    groups.sort_by_key(|(.., found)| found[0].1);
    groups
}

impl SettingsPanel {
    pub(super) fn open_result(&mut self, index: usize, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value();
        if query.trim().is_empty() {
            return;
        }
        let found = matches(&query, cx)
            .into_iter()
            .flat_map(|(destination, tab, labels)| {
                labels
                    .into_iter()
                    .map(move |(label, _)| (destination, tab, label))
            })
            .nth(index);
        if let Some((destination, tab, label)) = found {
            // Cleared on the next frame, where a window is at hand.
            self.show(destination, tab, Some(label), cx);
            self.result = usize::MAX;
        }
    }

    /// Settings whose name matches, linking to their tab.
    pub(super) fn results(&self, query: &str, theme: Theme, cx: &mut Context<Self>) -> Vec<Div> {
        let mut at = 0usize;
        matches(query, cx)
            .into_iter()
            .map(|(destination, tab, found)| {
                let rows: Vec<_> = found
                    .into_iter()
                    .map(|(label, _)| {
                        let index = at;
                        at += 1;
                        div()
                            .id(("setting-result", index))
                            .flex()
                            .items_center()
                            .justify_between()
                            .min_h(px(29.))
                            .px(px(12.))
                            .py(px(5.))
                            .border_t_1()
                            .border_color(rgb(theme.line))
                            .cursor_pointer()
                            .font_weight(FontWeight::MEDIUM)
                            .when(index == self.result, |row| row.bg(rgb(theme.accent_soft)))
                            .hover(move |row| row.bg(rgb(theme.raised)))
                            .child(t(label))
                            .child(icon("chevron-right", 13., theme.muted))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.open_result(index, cx)),
                            )
                    })
                    .collect();
                div()
                    .flex_none()
                    .overflow_hidden()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(theme.control_border))
                    .bg(rgb(theme.control))
                    .when(!tab.is_empty(), |group| {
                        group.child(
                            div()
                                .px(px(12.))
                                .py(px(6.))
                                .text_size(ui_text(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.heading))
                                .bg(rgba((theme.accent << 8) | 0x14))
                                .child(format!("{} › {}", t(destination), t(tab))),
                        )
                    })
                    .children(rows)
            })
            .collect()
    }

    pub(super) fn move_result(&mut self, forward: bool, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value();
        let count: usize = matches(&query, cx).iter().map(|group| group.2.len()).sum();
        if query.trim().is_empty() || count == 0 {
            return;
        }
        cx.stop_propagation();
        let at = self.result.min(count - 1);
        self.result = if forward {
            (at + 1).min(count - 1)
        } else {
            at.saturating_sub(1)
        };
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Prefs, SettingsPanel};
    use gpui::TestAppContext;

    #[gpui::test]
    fn search_opens_the_matching_tab_and_row(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Default::default()));
        });
        let (panel, cx) = cx.add_window_view(|window, cx| SettingsPanel::new(window, None, cx));
        for (query, destination, tab, label) in [
            ("ping interval", "Network Tools", "Ping", "Ping interval"),
            (
                "traceroute timeout",
                "Network Tools",
                "Traceroute",
                "Probe timeout",
            ),
            (
                "trace history",
                "Network Tools",
                "Traceroute",
                "Trace history",
            ),
            (
                "outside rakit",
                "Terminal",
                "Agents",
                "Track agents outside RaKit",
            ),
            (
                "external agent",
                "Terminal",
                "Agents",
                "External agent notifications",
            ),
        ] {
            panel.update_in(cx, |panel, window, cx| {
                panel
                    .search
                    .update(cx, |search, cx| search.set_value(query, window, cx));
                panel.open_result(0, cx);
                assert_eq!((panel.destination, panel.tab), (destination, tab));
                assert_eq!(panel.reveal, Some((label, true)));
            });
            cx.run_until_parked();
        }
    }
}
