use super::{DataDir, Prefs, Snapshot, Status, Tunnel, TunnelsView};
use gpui::{AppContext, TestAppContext, px, size};

#[gpui::test]
fn tunnel_cards_wrap_when_the_window_narrows(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(root.path())).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(rakit_core::settings::Settings::default()));
    });
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| {
            let mut view = TunnelsView::new(data, window, cx);
            view.ready = true;
            view.rows = (1..=3)
                .map(|id| Snapshot {
                    tunnel: Tunnel {
                        id,
                        ..Tunnel::default()
                    },
                    status: Status::Stopped,
                    error: None,
                })
                .collect();
            view
        });
        gpui_kit::base::Root::new(view, window, cx)
    });
    for (width, same_row) in [(825., true), (490., false)] {
        cx.simulate_resize(size(px(width), px(640.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let first = cx.debug_bounds("ssh-tunnel-1").unwrap();
        let second = cx.debug_bounds("ssh-tunnel-2").unwrap();
        if same_row {
            assert_eq!(first.top(), second.top());
            assert!(first.left() < second.left());
        } else {
            assert_eq!(first.left(), second.left());
            assert!(first.top() < second.top());
        }
    }
}

#[gpui::test]
fn removing_a_stopped_tunnel_requires_confirmation(cx: &mut TestAppContext) {
    use crate::ssh_passwords::PasswordFiles;
    use rakit_core::ssh::{self, Host};
    use std::sync::Arc;
    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(root.path())).unwrap();
    let passwords = Arc::new(PasswordFiles::new(&data));
    let hosts = ssh::save(
        &data,
        Host {
            address: "fixture.invalid".into(),
            label: "Example".into(),
            ..Host::default()
        },
        &[],
        false,
        passwords.as_ref(),
    )
    .unwrap();
    let backend = super::Tunnels::new(data.clone(), passwords);
    backend
        .save(Tunnel {
            host_id: hosts[0].id,
            label: "Database".into(),
            local_port: 15432,
            remote_host: "localhost".into(),
            remote_port: 5432,
            ..Tunnel::default()
        })
        .unwrap();
    let rows = backend.snapshot().unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Default::default()));
    });
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| {
            let mut view = TunnelsView::new(data, window, cx);
            view.ready = true;
            view.writable = true;
            view.hosts = hosts;
            view.rows = rows;
            view
        });
        gpui_kit::base::Root::new(view, window, cx)
    });
    cx.executor().allow_parking();
    cx.run_until_parked();
    for (answer, remaining) in [("Cancel", 1), ("Remove tunnel", 0)] {
        let button = cx.debug_bounds("ssh-tunnel-remove-1").unwrap();
        cx.simulate_click(button.center(), Default::default());
        cx.run_until_parked();
        assert!(cx.pending_prompt().unwrap().1.contains("Database"));
        cx.simulate_prompt_answer(answer);
        cx.run_until_parked();
        assert_eq!(backend.snapshot().unwrap().len(), remaining);
    }
}
