//! Context menu shared by Notes and SFTP in the main workspace.
use crate::{prefs::Prefs, ui};
use gpui::{
    AnyElement, App, AsyncWindowContext, Global, Pixels, Point, SharedString, anchored, deferred,
    div, prelude::*, px, rgb,
};

#[derive(Clone)]
pub(crate) enum Item {
    Separator,
    Action(SharedString, bool, usize),
    Submenu(SharedString, bool, Vec<Item>),
}
struct Menu {
    position: Point<Pixels>,
    entries: Vec<Item>,
    parents: Vec<(Vec<Item>, usize)>,
    selected: Option<usize>,
    reply: async_channel::Sender<usize>,
}
impl Global for Menu {}

pub(crate) async fn popup(
    cx: &mut AsyncWindowContext,
    position: Point<Pixels>,
    items: &[Item],
) -> Option<usize> {
    let (reply, answer) = async_channel::bounded(1);
    cx.update(|window, cx| {
        cx.set_global(Menu {
            position,
            parents: Vec::new(),
            selected: None,
            entries: items.to_vec(),
            reply,
        });
        window.refresh();
    })
    .ok()?;
    answer.recv().await.ok()
}

pub(crate) fn dismiss(cx: &mut App) -> bool {
    if !cx.has_global::<Menu>() {
        return false;
    }
    cx.remove_global::<Menu>();
    cx.refresh_windows();
    true
}

fn choose(index: usize, cx: &mut App) {
    let Some(menu) = cx.try_global::<Menu>() else {
        return;
    };
    match menu.entries.get(index) {
        Some(Item::Action(_, true, id)) => {
            let _ = menu.reply.try_send(*id);
            dismiss(cx);
        }
        Some(Item::Submenu(_, true, children)) => {
            let entries = children.clone();
            let menu = cx.global_mut::<Menu>();
            let parent = std::mem::replace(&mut menu.entries, entries);
            menu.parents.push((parent, index));
            menu.selected = None;
            cx.refresh_windows();
        }
        _ => {}
    }
}

fn back(cx: &mut App) {
    let menu = cx.global_mut::<Menu>();
    if let Some((entries, index)) = menu.parents.pop() {
        menu.entries = entries;
        menu.selected = Some(index);
        cx.refresh_windows();
    } else {
        dismiss(cx);
    }
}

pub(crate) fn key(key: &str, cx: &mut App) -> bool {
    let Some(menu) = cx.try_global::<Menu>() else {
        return false;
    };
    match key {
        "left" | "escape" => back(cx),
        "enter" | "right" => {
            if let Some(i) = menu.selected
                && (key == "enter" || matches!(menu.entries[i], Item::Submenu(..)))
            {
                choose(i, cx);
            }
        }
        "up" | "down" => {
            let n = menu.entries.len();
            let down = key == "down";
            let first = menu
                .selected
                .unwrap_or(if down { n.saturating_sub(1) } else { 0 });
            let next = (1..=n)
                .map(|step| {
                    if down {
                        (first + step) % n
                    } else {
                        (first + n - step) % n
                    }
                })
                .find(|i| {
                    matches!(
                        menu.entries[*i],
                        Item::Action(_, true, _) | Item::Submenu(_, true, _)
                    )
                });
            cx.global_mut::<Menu>().selected = next;
            cx.refresh_windows();
        }
        _ => {
            dismiss(cx);
            return false;
        }
    }
    true
}

pub(crate) fn render(cx: &App) -> Option<AnyElement> {
    let menu = cx.try_global::<Menu>()?;
    let theme = Prefs::get(cx).theme;
    let mut panel = ui::menu(theme).on_mouse_down_out(|_, _, cx| {
        dismiss(cx);
    });
    if !menu.parents.is_empty() {
        panel = panel.child(
            ui::menu_item(
                "linux-menu-back",
                format!("‹  {}", rakit_core::i18n::t("Back")),
                false,
                false,
                theme,
            )
            .on_click(|_, _, cx| back(cx)),
        );
    }
    for (i, item) in menu.entries.iter().enumerate() {
        let (label, enabled) = match item {
            Item::Separator => {
                panel = panel.child(div().h(px(1.)).bg(rgb(theme.raised)));
                continue;
            }
            Item::Action(label, on, _) => (label.clone(), *on),
            Item::Submenu(label, on, _) => (format!("{label}  ›").into(), *on),
        };
        panel = panel.child(
            ui::menu_item(
                ("linux-menu", i),
                label,
                false,
                menu.selected == Some(i),
                theme,
            )
            .when(!enabled, |row| row.opacity(0.45))
            .when(enabled, |row| {
                row.hover(move |row| row.bg(rgb(theme.raised)))
                    .on_click(move |_, _, cx| choose(i, cx))
            }),
        );
    }
    Some(
        deferred(
            anchored()
                .position(menu.position)
                .snap_to_window_with_margin(px(4.))
                .child(panel),
        )
        .with_priority(3)
        .into_any_element(),
    )
}

#[gpui::test]
fn submenu_only_dispatches_enabled_actions_once(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let (reply, answer) = async_channel::bounded(1);
        cx.set_global(Menu {
            position: Default::default(),
            parents: Vec::new(),
            selected: None,
            entries: vec![
                Item::Action("Disabled".into(), false, 0),
                Item::Submenu(
                    "Submenu".into(),
                    true,
                    vec![Item::Action("Open".into(), true, 42)],
                ),
            ],
            reply,
        });
        choose(0, cx);
        assert!(answer.is_empty());
        assert!(key("down", cx));
        assert!(key("right", cx));
        assert!(key("left", cx));
        assert!(key("enter", cx));
        assert!(key("down", cx));
        assert!(key("enter", cx));
        assert_eq!(answer.try_recv(), Ok(42));
        assert!(!cx.has_global::<Menu>());
    });
}
