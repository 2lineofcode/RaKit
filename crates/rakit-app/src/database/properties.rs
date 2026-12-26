//! A table's Properties, ported from RaKit's `PropertiesPane.tsx` (3cab6227).

use super::{Content, DatabaseView, Tab, schema::Area};
use crate::icons::{icon, icon_button};
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use gpui_kit::base::SelectableText;
use gpui_kit::component::{Sizable, button::Button, tooltip::Tooltip};
use rakit_core::{
    database::sqlite,
    i18n::{t, tf},
    theme::Theme,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Section {
    Ddl,
    #[default]
    Columns,
    Keys,
    Indexes,
    Triggers,
}

pub(super) const SECTIONS: [(Section, &str, &str); 5] = [
    (Section::Ddl, "DDL", "code"),
    (Section::Columns, "Columns", "symbol-field"),
    (Section::Keys, "Foreign Keys", "key"),
    (Section::Indexes, "Indexes", "list-flat"),
    (Section::Triggers, "Triggers", "flame"),
];

type Grid = (&'static [&'static str], Vec<Vec<String>>, &'static str);

fn grid_of(structure: &sqlite::Structure, section: Section, postgres: bool) -> Grid {
    let dash = || "—".to_owned();
    let or_dash = |value: &str| {
        if value.is_empty() {
            dash()
        } else {
            value.to_owned()
        }
    };
    let flag = |value: bool| t(if value { "Yes" } else { "No" }).to_owned();
    match section {
        Section::Columns | Section::Ddl => (
            &[
                "Name",
                "Data type",
                "Default",
                "Not Null",
                "Primary key",
                "Comment",
            ],
            structure
                .columns
                .iter()
                .map(|column| {
                    vec![
                        column.name.clone(),
                        if column.data_type.is_empty() {
                            t("Not declared").to_owned()
                        } else {
                            column.data_type.clone()
                        },
                        column.default_value.clone().unwrap_or_else(dash),
                        flag(column.not_null),
                        flag(column.primary_key),
                        column.comment.clone().unwrap_or_else(dash),
                    ]
                })
                .collect(),
            "No columns",
        ),
        Section::Keys => {
            const HEADINGS: &[&str] = &[
                "Constraint name",
                "Column",
                "Referenced table",
                "Referenced column",
                "Update rule",
                "Delete rule",
            ];
            (
                if postgres { HEADINGS } else { &HEADINGS[1..] },
                structure
                    .foreign_keys
                    .iter()
                    .map(|key| {
                        let mut row = Vec::with_capacity(if postgres { 6 } else { 5 });
                        if postgres {
                            row.push(key.name.clone().unwrap_or_else(dash));
                        }
                        row.extend([
                            key.column.clone(),
                            key.target_table.clone(),
                            key.target_column.clone().unwrap_or_else(dash),
                            key.update_rule.clone(),
                            key.delete_rule.clone(),
                        ]);
                        row
                    })
                    .collect(),
                "No foreign keys",
            )
        }
        Section::Indexes => (
            &["Index name", "Columns", "Unique", "Type", "Definition"],
            structure
                .indexes
                .iter()
                .map(|index| {
                    vec![
                        index.name.clone(),
                        or_dash(&index.columns),
                        flag(index.unique),
                        index.method.clone().unwrap_or_else(|| {
                            t(match index.origin.as_str() {
                                "pk" => "Primary key",
                                "u" => "Unique constraint",
                                _ => "Explicit index",
                            })
                            .to_owned()
                        }),
                        index.definition.clone().unwrap_or_else(dash),
                    ]
                })
                .collect(),
            "No indexes",
        ),
        Section::Triggers => (
            &["Trigger name", "Definition"],
            structure
                .triggers
                .iter()
                .map(|trigger| vec![trigger.name.clone(), trigger.definition.clone()])
                .collect(),
            "No triggers",
        ),
    }
}

fn property_grid((headings, rows, empty): Grid, theme: Theme) -> Stateful<Div> {
    let line = rgb(theme.line);
    let cell = move || {
        div()
            .flex_none()
            .w(px(180.))
            .px(px(8.))
            .py(px(4.))
            .truncate()
            .border_r_1()
            .border_color(line)
    };
    let width = px(180. * headings.len() as f32);
    let mut head = div()
        .flex()
        .flex_none()
        .bg(rgb(theme.panel))
        .border_b_1()
        .border_color(line)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.heading));
    for heading in headings {
        head = head.child(cell().child(t(heading)));
    }
    let none = rows.is_empty();
    let mut table = div()
        .id("database-property-rows")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll();
    for (index, row) in rows.into_iter().enumerate() {
        let mut entry = div()
            .id(("database-property-row", index))
            .flex()
            .flex_none()
            .border_b_1()
            .border_color(line)
            .when(index % 2 == 1, |row| row.bg(rgb(theme.panel)));
        for (column, value) in row.into_iter().enumerate() {
            entry = entry.child(
                cell()
                    .id(("database-property-cell", column))
                    .when(column == 0, |cell| cell.text_color(rgb(theme.muted)))
                    .child(
                        SelectableText::new("property-value", value.replace('\n', " "))
                            .in_paint_order(),
                    )
                    .tooltip(move |window, cx| Tooltip::new(value.clone()).build(window, cx)),
            );
        }
        table = table.child(entry);
    }
    let table = table.when(none, |grid| {
        grid.child(
            div()
                .px(px(12.))
                .py(px(12.))
                .text_color(rgb(theme.muted))
                .child(t(empty)),
        )
    });
    div()
        .id("database-property-grid")
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_x_scroll()
        .child(
            div()
                .flex()
                .flex_col()
                .h_full()
                .w(width)
                .child(head)
                .child(table),
        )
}

impl DatabaseView {
    pub(super) fn properties(&self, id: u64, theme: Theme, cx: &mut Context<Self>) -> Div {
        let pane = div().flex().flex_col().flex_1().min_h_0().min_w_0();
        let Some(Tab {
            content: Content::Table(table),
            error,
            profile,
            ..
        }) = self.tabs.iter().find(|tab| tab.id == id)
        else {
            return pane;
        };
        let Some(structure) = &table.structure else {
            return pane.child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(theme.muted))
                    .child(t(error.unwrap_or("Loading table structure…"))),
            );
        };
        let fact = |label: &'static str, value: String| {
            div()
                .min_w_0()
                .w(px(175.))
                .child(div().text_color(rgb(theme.muted)).child(t(label)))
                .child(div().mt(px(4.)).truncate().child(value))
        };
        let editable = self.can_edit_schema(*profile, &table.name);
        let edit = |id_key, text, area, cx: &mut Context<Self>| {
            Button::new(id_key).small().label(t(text)).on_click(
                cx.listener(move |view, _, window, cx| view.edit_schema(id, area, window, cx)),
            )
        };
        let summary = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(20.))
            .px(px(12.))
            .py(px(10.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.surface))
            .child(fact("Name", table.name.clone()))
            .child(fact(
                "Comment",
                structure.comment.clone().unwrap_or_else(|| "—".into()),
            ))
            .child(
                icon_button("database-property-reload", "refresh", t("Reload"), theme)
                    .ml_auto()
                    .size(px(30.))
                    .border_1()
                    .border_color(rgb(theme.control_border))
                    .bg(rgb(theme.control))
                    .on_click(cx.listener(move |view, _, _, cx| view.reload(id, cx))),
            )
            .when(editable, |summary| {
                summary.child(edit("database-edit-table", "Edit table…", Area::Table, cx))
            });
        let postgres =
            self.server_engine(*profile) == Some(rakit_core::database::postgres::Engine::Postgres);
        let current = table.section;
        let mut tabs = div()
            .id("database-property-tabs")
            .flex()
            .flex_none()
            .overflow_x_scroll()
            .track_scroll(&table.property_scroll)
            .border_b_1()
            .border_color(rgb(theme.line));
        for (index, &(section, label, glyph)) in SECTIONS.iter().enumerate() {
            let selected = section == current;
            let color = if selected { theme.heading } else { theme.muted };
            tabs = tabs.child(
                div()
                    .id(("database-property-tab", index))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .px(px(11.))
                    .py(px(7.))
                    .border_b_2()
                    .border_color(if selected {
                        rgb(theme.accent).into()
                    } else {
                        gpui::transparent_black()
                    })
                    .text_size(ui_text(12.))
                    .text_color(rgb(color))
                    .cursor_pointer()
                    .track_focus(&table.property_focus[index])
                    .tab_index(0)
                    .tab_stop(selected)
                    .aria_selected(selected)
                    .when(!selected, |tab| tab.hover(|tab| tab.bg(rgb(theme.raised))))
                    .child(icon(glyph, 14., color))
                    .child(t(label))
                    .on_key_down({
                        let focus = table.property_focus.clone();
                        let scroll = table.property_scroll.clone();
                        cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                            let keys = &event.keystroke;
                            if keys.modifiers.modified() {
                                return;
                            }
                            let count = SECTIONS.len();
                            let next = match keys.key.as_str() {
                                "home" => 0,
                                "end" => count - 1,
                                "left" => (index + count - 1) % count,
                                "right" => (index + 1) % count,
                                _ => return,
                            };
                            view.change_section(id, SECTIONS[next].0, cx);
                            scroll.scroll_to_item(next);
                            focus[next].focus(window, cx);
                            cx.stop_propagation();
                        })
                    })
                    .on_click(
                        cx.listener(move |view, _, _, cx| view.change_section(id, section, cx)),
                    ),
            );
        }
        let body: AnyElement = if current != Section::Ddl {
            let area = match current {
                Section::Columns => Area::Columns,
                Section::Keys => Area::Keys,
                Section::Indexes => Area::Indexes,
                Section::Triggers => Area::Triggers,
                Section::Ddl => unreachable!(),
            };
            let grid = grid_of(structure, current, postgres);
            let count = grid.1.len();
            let truncated = match current {
                Section::Columns => structure.truncated.columns,
                Section::Keys => structure.truncated.foreign_keys,
                Section::Indexes => structure.truncated.indexes,
                Section::Triggers => structure.truncated.triggers,
                Section::Ddl => false,
            };
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .when(editable, |body| {
                    body.child(div().flex().items_center().p(px(8.)).child(edit(
                        "database-edit-schema",
                        "Edit schema…",
                        area,
                        cx,
                    )))
                })
                .child(property_grid(grid, theme))
                .when(truncated, |body| {
                    body.child(
                        div()
                            .px(px(12.))
                            .py(px(4.))
                            .text_color(rgb(theme.muted))
                            .child(tf("Showing the first {0} entries", &[&count.to_string()])),
                    )
                })
                .into_any_element()
        } else if structure.definition.is_empty() {
            div()
                .p(px(12.))
                .text_color(rgb(theme.muted))
                .child(t(if postgres {
                    "Full table DDL is unavailable for PostgreSQL."
                } else {
                    "No definition available"
                }))
                .into_any_element()
        } else {
            let definition = structure.definition.clone();
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(8.))
                        .p(px(8.))
                        .text_color(rgb(theme.muted))
                        .child(
                            icon_button(
                                "database-copy-definition",
                                "copy",
                                t("Copy definition"),
                                theme,
                            )
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        definition.clone(),
                                    ));
                                    if let Some(Tab {
                                        content: Content::Table(table),
                                        ..
                                    }) = view.tab(id)
                                    {
                                        table.copied = true;
                                        cx.notify();
                                    }
                                },
                            )),
                        )
                        .when(postgres, |actions| actions.child(t("View query")))
                        .when(table.copied, |actions| actions.child(t("Copied"))),
                )
                .child(
                    div()
                        .id("database-ddl")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(12.))
                        .py(px(8.))
                        .font_family("Menlo")
                        .line_height(relative(1.55))
                        .child(SelectableText::new(
                            "ddl-text",
                            structure.definition.clone(),
                        )),
                )
                .when(structure.definition_truncated, |pane| {
                    pane.child(
                        div()
                            .px(px(12.))
                            .py(px(4.))
                            .text_color(rgb(theme.muted))
                            .child(t("Definition truncated")),
                    )
                })
                .into_any_element()
        };
        pane.text_size(ui_text(12.))
            .child(summary)
            .child(tabs)
            .child(body)
    }

    fn change_section(&mut self, id: u64, section: Section, cx: &mut Context<Self>) {
        if let Some(Tab {
            content: Content::Table(table),
            ..
        }) = self.tab(id)
        {
            table.section = section;
            table.copied = false;
            cx.notify();
        }
    }
}
