use super::*;

impl TraceroutePane {
    pub(super) fn hop_row(
        &self,
        snapshot: &Snapshot,
        hop: &Hop,
        largest: f64,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let ttl = hop.ttl;
        let open = self.expanded == Some(ttl);
        let target = hop.probes.iter().any(|probe| target_reply(probe, snapshot));
        let replies = hop
            .probes
            .iter()
            .filter(|probe| probe.rtt_ms.is_some())
            .count();
        let ms = average(hop.probes.iter().filter_map(|probe| probe.rtt_ms));
        let codes = hop
            .probes
            .iter()
            .filter_map(|probe| probe.annotation.as_deref())
            .filter_map(annotation)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(" · ");
        let answered = hop.probes.iter().any(|probe| probe.address.is_some());
        let secondary = rgb(theme.secondary);
        let row = ui::table_row(("trace-hop", usize::from(ttl)), theme)
            .tab_index(0)
            .cursor_pointer()
            .on_click(cx.listener(move |pane, _, _, cx| {
                pane.expanded = (pane.expanded != Some(ttl)).then_some(ttl);
                cx.notify();
            }))
            .child(
                ui::cell(HOPS[0].1)
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_color(secondary)
                    .child(icon(
                        if open {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        12.,
                        theme.secondary,
                    ))
                    .child(ttl.to_string()),
            )
            .child(
                ui::cell(HOPS[1].1)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(5.))
                                    .rounded_full()
                                    .bg(rgb(if target { theme.accent } else { theme.muted })),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .when(!answered, |name| name.text_color(secondary))
                                    .child(router(hop)),
                            )
                            .when(target, |router| {
                                router.child(
                                    div()
                                        .text_size(ui_text(11.))
                                        .text_color(rgb(theme.accent))
                                        .child(t("Target")),
                                )
                            }),
                    )
                    .when(!codes.is_empty(), |cell| {
                        cell.child(
                            div()
                                .truncate()
                                .ml(px(12.))
                                .mt(px(3.))
                                .text_size(ui_text(11.))
                                .text_color(rgb(theme.warning))
                                .child(codes),
                        )
                    }),
            )
            .child(
                ui::cell(HOPS[2].1)
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(div().flex_none().w(px(68.)).child(latency(ms)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(12.))
                            .h(px(4.))
                            .rounded(px(2.))
                            .overflow_hidden()
                            .bg(rgb(theme.raised))
                            .when_some(ms.filter(|_| largest > 0.), |track, ms| {
                                track.child(div().h_full().w(relative((ms / largest) as f32)).bg(
                                    if target {
                                        ui::alpha(theme.accent, 0xcc)
                                    } else {
                                        ui::alpha(theme.secondary, 0x80)
                                    },
                                ))
                            }),
                    ),
            )
            .child(
                ui::cell(HOPS[3].1)
                    .text_size(ui_text(11.))
                    .text_color(secondary)
                    .child(format!("{replies}/{}", hop.probes.len())),
            );
        // An open hop and its probes read as one card.
        div()
            .flex_none()
            .mb(px(2.))
            .rounded(px(crate::ui::CARD_RADIUS))
            .when(open, |card| {
                card.mb(px(6.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(ui::alpha(theme.heading, 0x08))
            })
            .child(row)
            .when(open, |card| {
                card.child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .px(px(12.))
                        .pt(px(4.))
                        .pb(px(12.))
                        .children(hop.probes.iter().enumerate().map(|(index, probe)| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .px(px(12.))
                                .py(px(10.))
                                .rounded(px(crate::ui::CARD_RADIUS))
                                .border_1()
                                .border_color(rgb(theme.line))
                                .bg(rgb(theme.surface))
                                .child(
                                    div()
                                        .text_size(ui_text(11.))
                                        .text_color(rgb(theme.muted))
                                        .child(format!("{} {}", t("Probe"), index + 1)),
                                )
                                .child(
                                    div()
                                        .text_size(ui_text(14.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.heading))
                                        .child(latency(probe.rtt_ms)),
                                )
                                .child(div().truncate().text_color(secondary).child(
                                    probe.address.map_or_else(
                                        || t("No response").to_owned(),
                                        |ip| ip.to_string(),
                                    ),
                                ))
                                .children(
                                    probe.annotation.clone().map(|code| {
                                        div().text_color(rgb(theme.warning)).child(code)
                                    }),
                                )
                        })),
                )
            })
    }

    pub(super) fn history_row(
        &self,
        entry: &HistoryEntry,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = entry.id;
        let secondary = rgb(theme.secondary);
        let reached = entry.result.status == "reached";
        ui::table_row(("trace-history", id as usize), theme)
            .tab_index(0)
            .cursor_pointer()
            .on_click(cx.listener(move |pane, _, _, cx| pane.show(Page::Saved(id), cx)))
            .child(
                ui::cell(HISTORY[0].1)
                    .child(div().truncate().child(entry.result.host.clone()))
                    .children(entry.result.address.map(|address| {
                        div()
                            .mt(px(3.))
                            .text_size(ui_text(11.))
                            .text_color(secondary)
                            .child(address.to_string())
                    })),
            )
            .child(ui::cell(HISTORY[1].1).child(date(entry.completed_at)))
            .child(
                ui::cell(HISTORY[2].1)
                    .text_size(ui_text(11.))
                    .text_color(secondary)
                    .child(entry.result.hops.len().to_string()),
            )
            .child(
                ui::cell(HISTORY[3].1)
                    .text_color(if reached {
                        rgb(theme.success)
                    } else {
                        secondary
                    })
                    .child(outcome(&entry.result)),
            )
            .child(
                ui::cell(HISTORY[4].1).child(ui::row_actions().child(ui::icon_button(
                    ("trace-delete", id as usize),
                    "x",
                    t("Delete from history"),
                    !self.busy && self.data.is_writable(),
                    theme,
                    cx.listener(move |pane, _, _, cx| {
                        cx.stop_propagation();
                        pane.deleting = Some(id);
                        pane.error = None;
                        cx.notify();
                    }),
                ))),
            )
    }
}
