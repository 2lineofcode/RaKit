use super::*;

impl Wizard {
    pub(super) fn review(&self, theme: Theme, cx: &App) -> AnyElement {
        let fact = |label: &'static str, value: String| {
            div()
                .flex()
                .gap(px(10.))
                .py(px(6.))
                .child(
                    div()
                        .w(relative(0.32))
                        .flex_none()
                        .text_color(rgb(theme.secondary))
                        .child(t(label)),
                )
                .child(div().flex_1().min_w_0().child(value))
        };
        div()
            .flex()
            .flex_col()
            .px(px(12.))
            .py(px(4.))
            .rounded(px(ui::CARD_RADIUS))
            .bg(rgb(theme.panel))
            .text_size(ui_text(12.))
            .child(fact("Connection name", self.label(cx)))
            .when_some(self.server_target(cx).ok(), |review, target| {
                let tls = t(if target.tls {
                    "Verify server certificate and hostname"
                } else {
                    "TLS disabled"
                });
                review.children(
                    [
                        fact("Host", target.host),
                        fact("Port", target.port.to_string()),
                        fact("Database", target.database),
                        fact("Username", target.username),
                        fact("TLS", tls.into()),
                    ]
                    .into_iter()
                    .map(|row| row.border_t_1().border_color(rgb(theme.line))),
                )
            })
            .when(self.engine().is_none(), |review| {
                let file = self
                    .path
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_default();
                review.child(
                    fact("Database file", file)
                        .border_t_1()
                        .border_color(rgb(theme.line)),
                )
            })
            .child(
                div()
                    .py(px(6.))
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .text_color(rgb(if self.tested {
                        theme.success
                    } else {
                        theme.muted
                    }))
                    .child(t(if self.tested {
                        "Connection successful."
                    } else {
                        "Connection not verified."
                    })),
            )
            .into_any_element()
    }
}
