//! The page against a stand-in `docker`, so no real daemon is touched.

// Named: gpui's own `test` macro must not shadow the built-in one.
use super::{DockerView, OpenShell, Overlay, TABS, Tab};
use crate::prefs::Prefs;
use gpui::{Entity, TestAppContext, VisualTestContext};
use rakit_core::docker::{self, Action, Verb};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const CONTAINERS: &str = include_str!("../../../rakit-core/src/docker/fixtures/containers.jsonl");
const STATS: &str = include_str!("../../../rakit-core/src/docker/fixtures/stats.jsonl");
const IMAGES: &str = include_str!("../../../rakit-core/src/docker/fixtures/images.jsonl");

/// Records every call and answers from files beside it.
const SCRIPT: &str = r#"#!/bin/sh
dir=$(dirname "$0")
echo "$@" >> "$dir/calls"
[ "$1" = "--context" ] && shift 2
case "$1" in
context) echo '{"Name":"test","DockerEndpoint":"unix:///var/run/docker.sock","Current":true}' ;;
version)
  if [ -f "$dir/down" ]; then echo 'Cannot connect to the Docker daemon at unix:///x' >&2; exit 1; fi
  echo '{"Client":{"Version":"1.0"},"Server":{"Version":"2.0"}}' ;;
info) echo '4 8589934592' ;;
ps) case "$*" in *--filter*) ;; *) echo aaaaaaaaaaaa; echo bbbbbbbbbbbb ;; esac ;;
inspect) case "$*" in
  *entrypoint*) echo '{"entrypoint":null,"command":["serve"],"workdir":"/app","user":"1000","env":["TOKEN=hunter2"],"mounts":[]}' ;;
  *--format*) cat "$dir/containers" ;;
  *) echo '[{"Name":"fixture"}]' ;;
  esac ;;
stats) cat "$dir/stats" ;;
images) cat "$dir/images" ;;
volume) case "$2" in
  ls) echo '{"name":"data","driver":"local","project":""}' ;;
  esac ;;
logs) echo $$ > "$dir/pid"
  echo '2026-12-29T10:00:00Z first'
  echo '2026-12-29T10:00:01Z second error' >&2
  exec sleep 30 ;;
exec) echo inside-container ;;
esac
"#;

pub(crate) fn fake(directory: &Path) -> PathBuf {
    for (name, body) in [
        ("docker", SCRIPT),
        ("containers", CONTAINERS),
        ("stats", STATS),
        ("images", IMAGES),
        ("calls", ""),
    ] {
        std::fs::write(directory.join(name), body).unwrap();
    }
    let program = directory.join("docker");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    program
}

pub(crate) fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Default::default()));
    });
    cx.executor().allow_parking();
}

pub(crate) fn wait(
    cx: &mut VisualTestContext,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        if done(cx) {
            break;
        }
        assert!(Instant::now() < deadline, "timed out");
        cx.executor().advance_clock(Duration::from_millis(120));
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn calls(directory: &Path) -> String {
    std::fs::read_to_string(directory.join("calls")).unwrap()
}

pub(super) fn open<'a>(
    directory: &Path,
    cx: &'a mut TestAppContext,
) -> (Entity<DockerView>, &'a mut VisualTestContext) {
    setup(cx);
    let program = fake(directory);
    let (view, cx) = cx.add_window_view(|_, cx| DockerView::new(Some(program), cx));
    view.update(cx, |view, cx| view.set_state(true, true, cx));
    cx.run_until_parked();
    (view, cx)
}

fn alive(pid: &str) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid.trim().parse().unwrap(), 0) == 0 }
}

#[gpui::test]
fn lists_filters_and_shows_every_tab(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (view, cx) = open(directory.path(), cx);
    view.read_with(cx, |view, cx| {
        assert_eq!(view.problem, None);
        assert_eq!(view.context_name(), "test");
        assert_eq!(view.data.as_ref().unwrap().host, Some((4, 8589934592)));
        assert_eq!(view.visible_containers(cx).len(), 2);
        assert_eq!(view.stats.len(), 1);
    });
    for tab in TABS.map(|tab| tab.0) {
        cx.update(|window, cx| view.update(cx, |view, cx| view.show_tab(tab, window, cx)));
        cx.run_until_parked();
    }
    cx.update(|window, cx| view.update(cx, |view, cx| view.show_tab(Tab::Containers, window, cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.filter.update(cx, |filter, _| filter.selected = 3);
            let stopped = view.visible_containers(cx);
            assert_eq!(stopped.len(), 1);
            assert_eq!(stopped[0].name, "lonely");
        })
    });
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.filter.update(cx, |filter, _| filter.selected = 0);
            let (search, _) = view.search.as_ref().unwrap();
            search.update(cx, |search, cx| search.set_value("SHOP", window, cx));
            assert_eq!(view.visible_containers(cx).len(), 1);
        })
    });
}

#[gpui::test]
fn confirms_removal_and_leaves_alone_on_cancel(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (view, cx) = open(directory.path(), cx);
    let id = "b".repeat(64);
    let ask = |verb, cx: &mut VisualTestContext| {
        let id = id.clone();
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                let action = Action::Container(verb, id);
                view.request(action, "Remove lonely?".into(), "Remove", window, cx);
            })
        });
        cx.run_until_parked();
    };
    ask(Verb::Remove, cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!calls(directory.path()).contains(" rm "));

    ask(Verb::Remove, cx);
    cx.simulate_prompt_answer("Remove Container");
    cx.run_until_parked();
    let id = "b".repeat(64);
    assert!(calls(directory.path()).contains(&format!("--context test rm {id}\n")));

    // Starting a container on this computer needs no question.
    ask(Verb::Start, cx);
    assert!(!cx.has_pending_prompt());
    assert!(calls(directory.path()).contains(&format!("--context test start {id}\n")));
    view.read_with(cx, |view, _| {
        assert!(view.action.is_none() && view.notice.is_none())
    });
}

#[gpui::test]
fn images_are_selected_and_only_unused_ones_removed(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (view, cx) = open(directory.path(), cx);
    cx.update(|window, cx| view.update(cx, |view, cx| view.show_tab(Tab::Images, window, cx)));
    cx.run_until_parked();
    let filter = cx
        .debug_bounds("docker-image-filter-2")
        .expect("the filters");
    cx.simulate_click(filter.center(), Default::default());
    cx.run_until_parked();
    view.read_with(cx, |view, _| assert_eq!(view.image_filter, 2));
    let filter = cx
        .debug_bounds("docker-image-filter-0")
        .expect("the filters");
    cx.simulate_click(filter.center(), Default::default());
    cx.run_until_parked();
    let bounds = cx.debug_bounds("docker-image-0").expect("an image row");
    cx.simulate_click(bounds.center(), Default::default());
    cx.run_until_parked();
    view.read_with(cx, |view, _| assert_eq!(view.picked.len(), 1));
    let picked = view.read_with(cx, |view, _| view.picked.clone());
    let reference = picked.iter().next().unwrap().clone();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let action = Action::RunImage(reference.clone());
            view.request(action, "Run?".into(), "Run", window, cx);
        })
    });
    cx.simulate_prompt_answer("Run");
    cx.run_until_parked();
    assert!(calls(directory.path()).contains(&format!("run --detach --pull never {reference}\n")));
}

#[gpui::test]
fn unused_volumes_are_selected_and_removed(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (view, cx) = open(directory.path(), cx);
    cx.update(|window, cx| view.update(cx, |view, cx| view.show_tab(Tab::Volumes, window, cx)));
    cx.run_until_parked();
    let row = cx.debug_bounds("docker-resource-0").expect("a volume row");
    cx.simulate_click(row.center(), Default::default());
    cx.run_until_parked();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            assert!(view.picked.contains("data"));
            let action = Action::RemoveVolumes(view.picked.iter().cloned().collect());
            view.request(action, "Remove data?".into(), "Remove", window, cx);
        })
    });
    cx.simulate_prompt_answer("Remove Volume");
    cx.run_until_parked();
    assert!(calls(directory.path()).contains("--context test volume rm data\n"));
}

#[gpui::test]
fn shows_why_docker_is_unavailable_and_recovers(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    setup(cx);
    let program = fake(directory.path());
    std::fs::write(directory.path().join("down"), "").unwrap();
    let (view, cx) = cx.add_window_view(|_, cx| DockerView::new(Some(program), cx));
    view.update(cx, |view, cx| view.set_state(true, true, cx));
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(matches!(view.problem, Some(docker::Error::DaemonDown(_))));
        assert!(view.data.is_none());
    });
    std::fs::remove_file(directory.path().join("down")).unwrap();
    std::fs::write(directory.path().join("containers"), "not json\n").unwrap();
    view.update(cx, |view, cx| view.refresh(cx));
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.problem, Some(docker::Error::Malformed))
    });
    std::fs::write(directory.path().join("containers"), CONTAINERS).unwrap();
    view.update(cx, |view, cx| view.refresh(cx));
    cx.run_until_parked();
    view.read_with(cx, |view, _| assert!(view.data.is_some()));
}

#[gpui::test]
fn reports_a_missing_cli(cx: &mut TestAppContext) {
    setup(cx);
    let (view, cx) =
        cx.add_window_view(|_, cx| DockerView::new(Some("/nonexistent/docker".into()), cx));
    view.update(cx, |view, cx| view.set_state(true, true, cx));
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.problem, Some(docker::Error::NotInstalled))
    });
}

#[gpui::test]
fn logs_pause_copy_and_stop_with_the_page(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (view, cx) = open(directory.path(), cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let sources = vec![("a".repeat(64), "web".into())];
            view.open_logs("web".into(), sources, window, cx);
        })
    });
    let shown = |view: &DockerView| match &view.overlay {
        Overlay::Logs(logs) => logs.shown.clone(),
        _ => Default::default(),
    };
    wait(cx, |cx| {
        view.read_with(cx, |view, _| shown(view).len() == 2)
    });
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let lines = shown(view);
            let Overlay::Logs(logs) = &mut view.overlay else {
                panic!("logs closed");
            };
            logs.timestamps = false;
            logs.click(lines[0].number.min(lines[1].number), false);
            logs.click(lines[0].number.max(lines[1].number), true);
            let text = logs.selection_text().unwrap();
            assert!(
                text.contains("first") && text.contains("second error"),
                "{text}"
            );
            logs.toggle_pause();
            let (search, _) = logs.search.as_ref().unwrap();
            search.update(cx, |search, cx| search.set_value("SECOND", window, cx));
        })
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(shown(view).len(), 1);
        assert_eq!(shown(view)[0].text, "second error");
        assert!(shown(view)[0].stderr);
    });

    let pid_file = directory.path().join("pid");
    let pid = std::fs::read_to_string(&pid_file).unwrap();
    assert!(alive(&pid));
    let finished = view.update(cx, |view, _| view.stop_work());
    for done in finished {
        assert!(done.recv_blocking().is_err());
    }
    assert!(!alive(&pid), "the follower outlived the page");
}

#[gpui::test]
fn leaving_the_page_stops_polling(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (view, cx) = open(directory.path(), cx);
    view.update(cx, |view, cx| view.set_state(true, false, cx));
    cx.run_until_parked();
    let before = calls(directory.path());
    cx.executor().advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    assert_eq!(calls(directory.path()), before);
    view.read_with(cx, |view, _| {
        assert!(view.refresh.is_none() && view.sampling.is_none());
    });
}

#[gpui::test]
fn offers_a_shell_with_separate_arguments(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (view, cx) = open(directory.path(), cx);
    let opened = std::rc::Rc::new(std::cell::RefCell::new(None));
    let sink = opened.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, event: &OpenShell, _| {
            *sink.borrow_mut() = Some((event.args.clone(), event.title.clone()));
        })
        .detach();
    });
    let id = "a".repeat(64);
    view.update(cx, |view, cx| view.open_shell(&id, "web", cx));
    cx.run_until_parked();
    let (args, title) = opened.borrow().clone().unwrap();
    assert_eq!(
        args[..6],
        ["--context", "test", "exec", "--interactive", "--tty", &id]
    );
    assert_eq!(args[6..8], ["sh", "-c"]);
    assert_eq!(title, "web · test");
}

#[gpui::test]
fn a_hidden_window_keeps_the_change_but_closing_cancels_it(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (view, cx) = open(directory.path(), cx);
    let start = |cx: &mut VisualTestContext| {
        view.update(cx, |view, cx| {
            let action = Action::Container(Verb::Start, "b".repeat(64));
            view.perform(action, "Start".into(), cx);
        })
    };
    start(cx);
    view.update(cx, |view, cx| {
        view.set_state(true, false, cx);
        assert!(view.action.is_some(), "minimizing must not cancel");
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(view.action.is_none() && view.notice.is_none())
    });

    let before = calls(directory.path()).matches(" start ").count();
    view.update(cx, |view, cx| view.set_state(true, true, cx));
    start(cx);
    view.update(cx, |view, cx| view.set_state(false, true, cx));
    cx.run_until_parked();
    assert_eq!(calls(directory.path()).matches(" start ").count(), before);
}

#[gpui::test]
fn dashboard_links_open_filtered_containers_and_logs(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (view, cx) = open(directory.path(), cx);
    let click = |selector: &'static str, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} missing"));
        cx.simulate_click(bounds.center(), Default::default());
        cx.run_until_parked();
    };
    cx.simulate_resize(gpui::size(gpui::px(1040.), gpui::px(720.)));
    click("docker-daemon", cx);
    view.read_with(cx, |view, _| assert!(view.daemon_folded));
    click("docker-daemon", cx);
    view.read_with(cx, |view, _| assert!(!view.daemon_folded));
    click("docker-filter-3", cx);
    view.read_with(cx, |view, _| {
        assert_eq!((view.tab, view.dashboard_filter), (Tab::Dashboard, 3));
    });
    click("docker-filter-0", cx);
    cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(540.)));
    click("docker-nav-0", cx);
    click("docker-more-0", cx);
    click("docker-menu-1", cx);
    view.read_with(cx, |view, _| {
        assert_eq!(view.tab, Tab::Dashboard);
        assert!(matches!(view.overlay, Overlay::Logs(_)));
    });
    cx.update(|window, cx| view.update(cx, |view, cx| view.back(window, cx)));
    // Containers lists only what is outside Compose.
    click("docker-nav-1", cx);
    view.read_with(cx, |view, _| assert_eq!(view.standalone(), 1));
    assert!(cx.debug_bounds("docker-project-0").is_none());
    // With everything in Compose it points there instead.
    view.update(cx, |view, cx| {
        let containers = &mut view.data.as_mut().unwrap().containers;
        containers.retain(|c| c.project.is_some());
        cx.notify();
    });
    click("docker-to-compose", cx);
    view.read_with(cx, |view, _| assert_eq!(view.tab, Tab::Compose));
    // A container opens its own page; Escape leaves that page, not Docker.
    let id = view.read_with(cx, |view, _| {
        view.data.as_ref().unwrap().containers[0].id.clone()
    });
    cx.update(|window, cx| view.update(cx, |view, cx| view.open_container(id, window, cx)));
    cx.run_until_parked();
    // Secrets are read for this page only and stay hidden until asked for.
    view.read_with(cx, |view, _| {
        let (_, read) = view.page.detail.as_ref().expect("details");
        assert!(read.as_ref().is_ok_and(|read| read.env[0].0 == "TOKEN"));
        assert!(!view.page.reveal_all && view.page.revealed.is_empty());
    });
    click("docker-secret-1", cx);
    view.read_with(cx, |view, _| assert!(view.page.revealed.contains(&1)));
    cx.update(|window, cx| view.update(cx, |view, cx| view.escape(window, cx)));
    view.read_with(cx, |view, _| {
        assert!(view.selected.is_none() && view.page.detail.is_none());
    });
    // A narrow window has no room to choose; a wide one can go small and back.
    assert!(cx.debug_bounds("docker-sidebar").is_none());
    cx.simulate_resize(gpui::size(gpui::px(1040.), gpui::px(720.)));
    click("docker-sidebar", cx);
    view.read_with(cx, |view, _| assert!(view.mini));
    assert!(cx.debug_bounds("docker-nav-0").is_some());
    cx.dispatch_action(super::ToggleSidebar);
    view.read_with(cx, |view, _| assert!(!view.mini));
    click("docker-nav-2", cx);
    assert!(cx.debug_bounds("docker-more-0").is_none());
    click("docker-fold-0", cx);
    view.read_with(cx, |view, _| {
        assert!(view.expanded_projects.contains("shop"))
    });
    assert!(cx.debug_bounds("docker-more-0").is_some());
    click("docker-fold-0", cx);
    view.read_with(cx, |view, _| assert!(view.expanded_projects.is_empty()));
    // The name opens the project's page and its tabs.
    click("docker-project-0", cx);
    view.read_with(cx, |view, _| {
        assert_eq!(view.page.project.as_deref(), Some("shop"))
    });
    // Structure comes first; a card in the diagram opens its container and the
    // breadcrumb returns.
    click("docker-node-0", cx);
    view.read_with(cx, |view, _| assert!(view.selected.is_some()));
    click("crumb-project", cx);
    view.read_with(cx, |view, _| assert!(view.selected.is_none()));
    click("project-tab-1", cx);
    view.read_with(cx, |view, _| assert_eq!(view.page.section, 1));
    // The services table takes the height left under the tabs.
    assert!(cx.debug_bounds("docker-more-0").is_some());
    click("project-show-2", cx);
    view.read_with(cx, |view, _| assert_eq!(view.page.show, 2));
    click("project-show-0", cx);
    click("project-tab-3", cx);
    view.read_with(cx, |view, _| {
        assert!(matches!(view.overlay, Overlay::Logs(_)))
    });
    click("crumb-root", cx);
    view.read_with(cx, |view, _| {
        assert!(view.page.project.is_none() && matches!(view.overlay, Overlay::None));
    });
    click("docker-compose-filter-2", cx);
    view.read_with(cx, |view, _| assert_eq!(view.compose_filter, 2));
    click("docker-compose-filter-0", cx);
    // The row menu acts on its project.
    click("docker-project-more-0", cx);
    view.read_with(cx, |view, _| assert!(view.expanded_projects.is_empty()));
    click("docker-menu-1", cx);
    view.read_with(cx, |view, _| {
        assert!(view.menu.is_none() && matches!(view.overlay, Overlay::Logs(_)));
    });
}

#[gpui::test]
fn a_failure_raises_one_toast_and_takes_it_back(cx: &mut TestAppContext) {
    use gpui::AppContext as _;
    use gpui_kit::component::WindowExt as _;
    let directory = tempfile::tempdir().unwrap();
    setup(cx);
    let program = fake(directory.path());
    let mut view = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let docker = cx.new(|cx| DockerView::new(Some(program), cx));
        view = Some(docker.clone());
        gpui_kit::base::Root::new(docker, window, cx)
    });
    let view = view.unwrap();
    let report = |cx: &mut VisualTestContext, notice: Option<&str>| {
        view.update(cx, |view, cx| {
            view.notice = notice.map(str::to_owned);
            cx.notify();
        });
        cx.run_until_parked();
    };
    report(cx, Some("Start shop: it failed"));
    report(cx, Some("Start shop: it failed"));
    let shown = cx.update(|window, cx| window.notifications(cx).len());
    assert_eq!(shown, 1);
    report(cx, None);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let shown = cx.update(|window, cx| window.notifications(cx).len());
    assert_eq!(shown, 0);
}

#[gpui::test]
fn toasts_leave_in_their_own_time(cx: &mut TestAppContext) {
    use crate::ui::Toast;
    use gpui::AppContext as _;
    use gpui_kit::component::WindowExt as _;
    setup(cx);
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| DockerView::new(None, cx));
        gpui_kit::base::Root::new(view, window, cx)
    });
    // Top right, clear of the window's 40 px title bar.
    cx.update(|_, cx| {
        let settings = &gpui_kit::component::Theme::global(cx).notification;
        assert_eq!(settings.placement, gpui::Anchor::TopRight);
        assert!(
            settings.margins.top >= gpui::px(40.),
            "{:?}",
            settings.margins
        );
    });
    // Closing is animated, so the list settles a moment later.
    let after = |cx: &mut VisualTestContext, seconds: u64| {
        cx.executor().advance_clock(Duration::from_secs(seconds));
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
        cx.update(|window, cx| window.notifications(cx).len())
    };
    cx.update(|window, cx| {
        Toast::success("Copied").show(window, cx);
        Toast::error("It failed")
            .title("Start shop")
            .show(window, cx);
    });
    assert_eq!(after(cx, 2), 2);
    // Raised again, it gets its full time; the first timer leaves it alone.
    cx.update(|window, cx| Toast::success("Copied").show(window, cx));
    assert_eq!(after(cx, 1), 2);
    assert_eq!(after(cx, 60), 1);
}

#[gpui::test]
fn toast_text_is_selected_by_dragging_and_a_click_closes_it(cx: &mut TestAppContext) {
    use gpui::{AppContext as _, Modifiers, MouseButton, point, px};
    use gpui_kit::component::WindowExt as _;
    setup(cx);
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| DockerView::new(None, cx));
        // A page holds the focus, as in the app.
        view.read(cx).focus_handle().focus(window, cx);
        gpui_kit::base::Root::new(view, window, cx)
    });
    cx.update(|window, cx| {
        crate::ui::Toast::error("Unexpected traceroute output.").show(window, cx);
    });
    let settle = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    };
    settle(cx);
    let card = cx.debug_bounds("toast").expect("toast");
    let from = card.origin + point(px(48.), px(22.));
    let to = from + point(px(120.), px(0.));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    settle(cx);
    let selected = cx.update(gpui_kit::base::TextSelection::selected_text);
    assert!(!selected.is_empty());
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    });
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(selected));
    assert_eq!(cx.update(|window, cx| window.notifications(cx).len()), 1);
    // On the icon, outside the text.
    cx.simulate_click(card.origin + point(px(22.), px(22.)), Modifiers::default());
    settle(cx);
    assert_eq!(cx.update(|window, cx| window.notifications(cx).len()), 0);
}

#[gpui::test]
fn container_inspection_ends_with_its_page(cx: &mut TestAppContext) {
    use std::sync::atomic::Ordering;
    let directory = tempfile::tempdir().unwrap();
    let (view, cx) = open(directory.path(), cx);
    view.update_in(cx, |view, window, cx| {
        let containers = &view.data.as_ref().unwrap().containers;
        let id = containers[0].id.clone();
        view.open_container(containers[1].id.clone(), window, cx);
        let previous = view.page.job.as_ref().unwrap().cancel.clone();
        view.open_container(id.clone(), window, cx);
        assert!(previous.load(Ordering::Acquire));
        let pending = view.page.job.as_ref().unwrap().cancel.clone();
        view.close_container(window, cx);
        assert!(pending.load(Ordering::Acquire));
        view.open_container(id, window, cx);
    });
    cx.run_until_parked();
    std::fs::write(directory.path().join("containers"), "").unwrap();
    view.update(cx, |view, cx| {
        assert!(view.page.detail.is_some());
        view.page.revealed.insert(1);
        view.page.reveal_all = true;
        view.refresh(cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(view.selected.is_none() && view.page.detail.is_none());
        assert!(view.page.revealed.is_empty() && !view.page.reveal_all);
    });
}

#[gpui::test]
fn leaving_docker_or_losing_the_daemon_forgets_revealed_details(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (view, cx) = open(directory.path(), cx);
    let reveal = |cx: &mut VisualTestContext| {
        view.update_in(cx, |view, window, cx| {
            let id = view.data.as_ref().unwrap().containers[0].id.clone();
            view.open_container(id, window, cx);
        });
        cx.run_until_parked();
        view.update(cx, |view, _| {
            assert!(view.page.detail.is_some());
            view.page.reveal_all = true;
            view.page.revealed.insert(1);
        });
    };
    let forgotten = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| {
            assert!(view.page.detail.is_none() && view.selected.is_none());
            assert!(!view.page.reveal_all && view.page.revealed.is_empty());
        });
    };

    reveal(cx);
    view.update(cx, |view, cx| {
        view.set_state(true, false, cx);
        assert!(view.page.detail.is_some() && view.page.reveal_all);
        view.set_state(false, false, cx);
    });
    forgotten(cx);
    view.update(cx, |view, cx| view.set_state(true, true, cx));
    cx.run_until_parked();
    forgotten(cx);

    reveal(cx);
    let down = directory.path().join("down");
    std::fs::write(&down, "").unwrap();
    view.update(cx, |view, cx| view.refresh(cx));
    cx.run_until_parked();
    view.read_with(cx, |view, _| assert!(view.data.is_none()));
    forgotten(cx);
    std::fs::remove_file(down).unwrap();
    view.update(cx, |view, cx| view.refresh(cx));
    cx.run_until_parked();
    view.read_with(cx, |view, _| assert!(view.data.is_some()));
    forgotten(cx);
}

#[gpui::test]
fn inspect_cannot_follow_navigation_to_another_container(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (view, cx) = open(directory.path(), cx);
    view.update_in(cx, |view, window, cx| {
        let containers = &view.data.as_ref().unwrap().containers;
        let a = containers[0].id.clone();
        let b = containers[1].id.clone();
        view.open_container(a.clone(), window, cx);
        view.inspect(a.clone(), "A".into(), cx);
        view.escape(window, cx);
        assert!(view.inspecting.is_none());
        // A row menu can also start Inspect without opening details.
        view.inspect(a, "A".into(), cx);
        view.open_container(b, window, cx);
        assert!(view.inspecting.is_none());
    });
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        assert!(matches!(view.overlay, Overlay::None));
        view.inspect(view.selected.clone().unwrap(), "B".into(), cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(matches!(&view.overlay, Overlay::Inspect(info) if info.title == "B"));
    });
}
