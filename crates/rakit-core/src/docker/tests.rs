use super::*;
use std::{process::Stdio, sync::atomic::AtomicBool};

#[test]
#[ignore = "requires Kiri and a desktop PATH without another Docker CLI"]
fn discover_kiri_from_desktop() {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    assert_eq!(find_executable().unwrap(), home.join(".kiri/bin/docker"));
}

const CONTAINERS: &str = include_str!("fixtures/containers.jsonl");
const STATS: &str = include_str!("fixtures/stats.jsonl");
const IMAGES: &str = include_str!("fixtures/images.jsonl");
const INSPECT: &str = include_str!("fixtures/inspect.json");

/// A stand-in CLI. `$1 $2` are `--context test`, so scripts match on the rest.
pub(super) fn fake(directory: &Path, body: &str) -> Docker {
    let path = directory.join("docker");
    std::fs::write(&path, format!("#!/bin/sh\nshift 2\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    Docker::new(path).with_context("test").unwrap()
}

fn idle() -> AtomicBool {
    AtomicBool::new(false)
}

#[test]
fn parses_containers_stats_and_images() {
    let containers = parse::containers(CONTAINERS.as_bytes()).unwrap();
    let web = &containers[0];
    assert_eq!(web.name, "shop-web-1");
    assert_eq!(web.state, State::Running);
    assert_eq!(web.health, "healthy");
    // IPv4 and IPv6 publications collapse; the unpublished port stays last.
    assert_eq!(web.ports.len(), 2);
    assert_eq!(web.ports[0].url().as_deref(), Some("http://localhost:5173"));
    assert_eq!(web.ports[1].url(), None);
    assert_eq!(web.networks, ["shopnet"]);
    assert_eq!(web.mounts[0].source, "shop_data");
    assert!(web.mounts[0].volume && !web.mounts[1].volume);
    let project = web.project.as_ref().unwrap();
    assert_eq!(project.files.len(), 2);
    assert!(project.env_files.is_empty());
    assert_eq!(web.started, parse::timestamp("2026-12-28T08:33:26Z"));

    let stopped = &containers[1];
    assert_eq!(stopped.state, State::Stopped);
    assert_eq!((stopped.exit_code, stopped.project.is_none()), (137, true));
    assert_eq!(stopped.age(stopped.finished.unwrap() + 90), Some(90));

    let stats = parse::stats(STATS.as_bytes()).unwrap();
    assert_eq!(stats.len(), 1, "a stopped container has no sample");
    assert_eq!(stats[0].cpu, 12.5);
    assert_eq!(stats[0].memory, (14.89 * 1024. * 1024.) as u64);

    let images = parse::images(IMAGES.as_bytes()).unwrap();
    assert_eq!(images[0].reference(), "shop-web:dev");
    assert_eq!(images[1].reference(), images[1].id);
}

#[test]
fn timestamps_cover_zones_and_zero() {
    assert_eq!(parse::timestamp("1971-01-01T00:00:00Z"), Some(31_536_000));
    assert_eq!(
        parse::timestamp("2024-03-01T00:00:00Z"),
        Some(1_709_251_200)
    );
    assert_eq!(
        parse::timestamp("2024-03-01T07:00:00.5+07:00"),
        parse::timestamp("2024-03-01T00:00:00Z")
    );
    assert_eq!(parse::timestamp("0001-01-01T00:00:00Z"), None);
    assert_eq!(parse::timestamp("not a time"), None);
}

#[test]
fn rejects_malformed_output() {
    for bad in ["{", "[1]", "{\"id\":1}", "warning: nope"] {
        assert_eq!(
            parse::containers(bad.as_bytes()),
            Err(Error::Malformed),
            "{bad}"
        );
        assert_eq!(
            parse::images(bad.as_bytes()),
            Err(Error::Malformed),
            "{bad}"
        );
    }
    assert_eq!(redact_inspect(b"nope"), Err(Error::Malformed));
    assert_eq!(parse::version(b"{}"), Err(Error::Malformed));
}

#[test]
fn inspect_hides_every_secret() {
    let text = redact_inspect(INSPECT.as_bytes()).unwrap();
    assert!(!text.contains("hunter2"), "{text}");
    for kept in [
        "POSTGRES_PASSWORD=",
        "PATH=",
        "postgres:18",
        "\"shop\"",
        "10m",
        "/srv:/data",
        "proxy.local:3128/path",
    ] {
        assert!(text.contains(kept), "{kept} missing: {text}");
    }
}

#[test]
fn classifies_the_ways_docker_is_unavailable() {
    let kind = |text: &str| classify(text.as_bytes());
    assert!(matches!(
        kind("Cannot connect to the Docker daemon at unix:///x. Is the docker daemon running?"),
        Error::DaemonDown(_)
    ));
    assert!(matches!(
        kind("failed to connect to the docker API at unix:///x; check"),
        Error::DaemonDown(_)
    ));
    assert!(matches!(
        kind("permission denied while trying to connect to the Docker daemon socket"),
        Error::PermissionDenied(_)
    ));
    assert!(matches!(
        kind(
            "Failed to initialize: unable to resolve docker endpoint: context \"x\": context not found"
        ),
        Error::Context(_)
    ));
    assert!(matches!(
        kind("conflict: image is in use"),
        Error::Failed(_)
    ));
    assert!(
        !kind("error from https://u:pw@host/x")
            .detail()
            .contains("pw@")
    );
}

#[test]
fn names_never_pass_as_options() {
    for bad in ["", "-f", "--all", "a b", "a;rm", "$(x)", "../x"] {
        assert!(!valid_name(bad), "{bad}");
        assert!(!valid_reference(bad), "{bad}");
        assert!(!valid_id(bad), "{bad}");
    }
    assert!(valid_reference("ghcr.io/o/app:1.2@sha256:abc"));
    assert!(valid_context("desktop-linux"));
    assert!(!valid_context("-H"));
}

#[test]
fn reports_missing_executable_and_daemon() {
    let directory = tempfile::tempdir().unwrap();
    let missing = Docker::new(directory.path().join("none"));
    assert_eq!(missing.version(&idle()), Err(Error::NotInstalled));

    let down = fake(
        directory.path(),
        r#"echo '{"Client":{"Version":"1"},"Server":null}'
echo 'Cannot connect to the Docker daemon at unix:///x' >&2
exit 1"#,
    );
    assert!(matches!(down.version(&idle()), Err(Error::DaemonDown(_))));
}

#[test]
fn lists_containers_even_when_one_vanished() {
    let directory = tempfile::tempdir().unwrap();
    let fixture = directory.path().join("containers");
    std::fs::write(&fixture, CONTAINERS).unwrap();
    let docker = fake(
        directory.path(),
        &format!(
            r#"case "$1" in
ps) printf '%064d\n' 1 ;;
inspect) cat '{}'; echo 'Error: No such container: x' >&2; exit 1 ;;
esac"#,
            fixture.display()
        ),
    );
    assert_eq!(docker.containers(&idle()).unwrap().len(), 2);
}

#[test]
fn cancels_a_running_command_and_its_children() {
    let directory = tempfile::tempdir().unwrap();
    let marker = directory.path().join("survived");
    let docker = fake(
        directory.path(),
        &format!("(sleep 1; : > '{}') & sleep 30", marker.display()),
    );
    let cancelled = std::sync::Arc::new(AtomicBool::new(false));
    let stop = cancelled.clone();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        stop.store(true, Ordering::Release);
    });
    let started = std::time::Instant::now();
    assert_eq!(docker.images(&cancelled), Err(Error::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(5));
    canceller.join().unwrap();
    std::thread::sleep(Duration::from_millis(1300));
    assert!(!marker.exists(), "a grandchild outlived the cancellation");
}

#[test]
fn refuses_changes_when_the_context_moved() {
    let directory = tempfile::tempdir().unwrap();
    let ran = directory.path().join("ran");
    let docker = fake(directory.path(), "");
    // `context ls` runs unpinned, so this script sees it without the two shifted words.
    std::fs::write(
        docker.program(),
        format!(
            r#"#!/bin/sh
if [ "$1 $2" = "context ls" ]; then
  echo '{{"Name":"test","DockerEndpoint":"ssh://elsewhere","Current":true}}'
else
  echo "$@" >> '{}'
fi
"#,
            ran.display()
        ),
    )
    .unwrap();
    let id = "a".repeat(64);
    let stop = Action::Container(Verb::Stop, id.clone());
    let error = docker.act("unix:///var/run/docker.sock", &stop, &idle());
    assert!(matches!(error, Err(Error::Context(_))), "{error:?}");
    assert!(!ran.exists());
    docker.act("ssh://elsewhere", &stop, &idle()).unwrap();
    let remove = Action::Container(Verb::Remove, id.clone());
    docker.act("ssh://elsewhere", &remove, &idle()).unwrap();
    assert_eq!(
        std::fs::read_to_string(&ran).unwrap(),
        format!("--context test stop {id}\n--context test rm {id}\n")
    );
}

#[test]
fn compose_needs_the_project_files() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("compose.yml");
    let mut project = Project {
        name: "shop".into(),
        directory: directory.path().display().to_string(),
        files: vec![file.display().to_string()],
        env_files: vec![],
    };
    assert!(project.validate().is_err());
    std::fs::write(&file, "services: {}").unwrap();
    assert!(project.validate().is_ok());
    project.env_files = vec!["/dev/null".into()];
    assert!(project.validate().is_ok());
    project.env_files = vec!["/nonexistent.env".into()];
    assert!(project.validate().is_err());
    project.env_files = vec![];
    project.directory = "relative".into();
    assert!(project.validate().is_err());
    project.directory = directory.path().display().to_string();
    project.name = "-p".into();
    assert!(project.validate().is_err());
}

#[test]
fn compose_without_a_service_covers_the_whole_project() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("compose.yml");
    std::fs::write(&file, "services: {}").unwrap();
    let ran = directory.path().join("ran");
    let docker = fake(directory.path(), "");
    // `context ls` runs unpinned, without the two words `fake` shifts away.
    std::fs::write(
        docker.program(),
        format!(
            r#"#!/bin/sh
if [ "$1 $2" = "context ls" ]; then
  echo '{{"Name":"test","DockerEndpoint":"unix:///x","Current":true}}'
else
  echo "$@" >> '{}'
fi
"#,
            ran.display()
        ),
    )
    .unwrap();
    let project = Project {
        name: "shop".into(),
        directory: directory.path().display().to_string(),
        files: vec![file.display().to_string()],
        env_files: vec![],
    };
    let action = Action::Compose(ComposeVerb::Stop, project, String::new());
    docker.act("unix:///x", &action, &idle()).unwrap();
    let calls = std::fs::read_to_string(&ran).unwrap();
    assert!(
        calls.lines().last().unwrap().ends_with("compose.yml stop"),
        "{calls}"
    );
}

#[test]
fn reads_volume_sizes_and_network_details() {
    let sizes = parse::volume_sizes(br#"[{"Name":"data","Size":"8.2kB"}]"#).unwrap();
    assert_eq!(sizes["data"], "8.2kB");
    assert!(parse::volume_sizes(b"null").unwrap().is_empty());
    let dates =
        parse::volume_dates(br#"{"name":"data","created":"2026-12-24T10:00:00+07:00"}"#).unwrap();
    assert!(dates.contains_key("data"));
    let details = parse::network_details(
        br#"{"id":"n1","created":"2026-12-24T10:00:00.5+07:00","ipam":[{"Subnet":"172.18.0.0/16"}]}
{"id":"n2","created":"0001-01-01T00:00:00Z","ipam":null}"#,
    )
    .unwrap();
    assert_eq!(details["n1"].0, "172.18.0.0/16");
    assert_eq!(details["n2"], (String::new(), None));
}

#[test]
fn marks_the_builder_kiri_keeps_to_itself() {
    let plain = parse::containers(CONTAINERS.as_bytes()).unwrap();
    assert!(plain.iter().all(|c| !c.internal));
    let marked = CONTAINERS.replacen('{', r#"{"builder":"1","#, 1);
    assert!(parse::containers(marked.as_bytes()).unwrap()[0].internal);
}

#[test]
fn reads_dependencies_and_one_containers_detail() {
    let marked = CONTAINERS.replacen(
        '{',
        r#"{"depends":"db:service_healthy:false,migrate:service_completed_successfully:false","#,
        1,
    );
    let containers = parse::containers(marked.as_bytes()).unwrap();
    assert_eq!(containers[0].depends_on, ["db", "migrate"]);
    let detail = parse::detail(
        br#"{"entrypoint":["/bin/app"],"command":["serve"],"workdir":"/srv","user":"","env":["A=1=2","EMPTY"],"mounts":[{"Name":"data","Source":"/var/x","Destination":"/data","RW":false}]}"#,
    )
    .unwrap();
    assert_eq!(detail.command, "/bin/app serve");
    assert!(detail.env == [("A".into(), "1=2".into()), ("EMPTY".into(), String::new())]);
    assert_eq!(detail.mounts[0].source, "data");
    assert!(!detail.mounts[0].writable);
}

#[test]
fn follows_logs_into_a_bounded_buffer() {
    let directory = tempfile::tempdir().unwrap();
    let docker = fake(
        directory.path(),
        r#"echo '2026-12-29T10:00:00.1Z one'
printf '2026-12-29T10:00:01Z \033[31mred\033[0m\ttab\n' >&2
printf 'partial'"#,
    );
    let stream = logs::Stream::start(&docker, &["a".repeat(64)], 100).unwrap();
    assert!(stream.finished.recv_blocking().is_err());
    let buffer = stream.buffer.lock().unwrap();
    assert!(buffer.ended && buffer.error.is_none(), "{:?}", buffer.error);
    let mut texts: Vec<_> = buffer
        .lines
        .iter()
        .map(|l| (l.stderr, l.text.clone()))
        .collect();
    texts.sort();
    assert_eq!(
        texts,
        [
            (false, "one".into()),
            (false, "partial".into()),
            (true, "red    tab".into())
        ]
    );
    assert!(
        buffer
            .lines
            .iter()
            .any(|l| l.time == "2026-12-29T10:00:00.1Z")
    );
}

#[test]
fn stopping_a_log_stream_reaps_the_follower() {
    let directory = tempfile::tempdir().unwrap();
    let docker = fake(directory.path(), "while :; do echo line; done");
    let stream = logs::Stream::start(&docker, &["a".repeat(64)], 100).unwrap();
    for _ in 0..100 {
        if stream.buffer.lock().unwrap().dropped > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let buffer = stream.buffer.clone();
    let finished = stream.finished.clone();
    drop(stream);
    assert!(finished.recv_blocking().is_err());
    let buffer = buffer.lock().unwrap();
    assert_eq!(buffer.lines.len(), logs::LINE_LIMIT);
    assert!(buffer.dropped > 0, "the flood must have been trimmed");
}

#[test]
fn a_failed_follow_reports_why() {
    let directory = tempfile::tempdir().unwrap();
    let docker = fake(
        directory.path(),
        "echo 'Error response from daemon: No such container: x' >&2; exit 1",
    );
    let stream = logs::Stream::start(&docker, &["a".repeat(64)], 10).unwrap();
    assert!(stream.finished.recv_blocking().is_err());
    let error = stream.buffer.lock().unwrap().error.clone();
    assert!(matches!(error, Some(Error::Failed(_))), "{error:?}");
}

/// Runs against the real daemon and only touches objects it creates, all named
/// `rakit-test-<pid>`. Needs a local `alpine:latest`.
/// `scripts/cargo-agent test -p rakit-core docker:: -- --ignored`
#[test]
#[ignore = "needs a Docker daemon"]
fn real_daemon_lifecycle_on_disposable_resources() {
    let name = format!("rakit-test-{}", std::process::id());
    let docker = Docker::new(find_executable().unwrap());
    let contexts = docker.contexts(&idle()).unwrap();
    let context = contexts.iter().find(|c| c.current).unwrap();
    assert!(
        local_endpoint(&context.endpoint),
        "refusing a remote daemon"
    );
    let docker = docker.with_context(&context.name).unwrap();
    let endpoint = context.endpoint.clone();
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("compose.yml");
    std::fs::write(
        &file,
        "services:\n  web:\n    image: alpine:latest\n    pull_policy: never\n    \
         init: true\n    environment: [API_TOKEN=hunter2]\n    \
         command: [sh, -c, 'echo ready; sleep 600']\n    volumes: [data:/data]\n\
         volumes:\n  data: {}\n",
    )
    .unwrap();
    let compose = |args: &[&str]| {
        let status = std::process::Command::new(docker.program())
            .args([
                "--context",
                &context.name,
                "compose",
                "--project-name",
                &name,
            ])
            .arg("--file")
            .arg(&file)
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "compose {args:?}");
    };
    struct Cleanup<'a>(&'a dyn Fn(&[&str]));
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            (self.0)(&["down", "--volumes", "--timeout", "1"]);
        }
    }
    let _cleanup = Cleanup(&compose);
    compose(&["up", "--detach"]);

    assert!(!docker.version(&idle()).unwrap().server.is_empty());
    assert!(docker.host(&idle()).unwrap().0 > 0);
    let mine = || {
        docker
            .containers(&idle())
            .unwrap()
            .into_iter()
            .find(|c| c.project.as_ref().is_some_and(|p| p.name == name))
            .unwrap()
    };
    let container = mine();
    assert_eq!(container.state, State::Running);
    assert_eq!(container.service, "web");
    let project = container.project.clone().unwrap();
    project.validate().unwrap();
    assert!(
        docker
            .stats(&idle())
            .unwrap()
            .iter()
            .any(|s| s.id == container.id)
    );
    let inspect = docker.inspect(&container.id, &idle()).unwrap();
    assert!(inspect.contains("API_TOKEN=") && !inspect.contains("hunter2"));
    let images = docker.images(&idle()).unwrap();
    assert!(images.iter().any(|i| i.id == container.image_id));

    let stream = logs::Stream::start(&docker, std::slice::from_ref(&container.id), 100).unwrap();
    for _ in 0..100 {
        if !stream.buffer.lock().unwrap().lines.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(stream.buffer.lock().unwrap().lines[0].text, "ready");
    let finished = stream.finished.clone();
    drop(stream);
    assert!(finished.recv_blocking().is_err());

    let act = |action: Action| docker.act(&endpoint, &action, &idle());
    let change = |verb| act(Action::Container(verb, container.id.clone()));
    assert!(change(Verb::Remove).is_err(), "a running container stays");
    change(Verb::Pause).unwrap();
    assert_eq!(mine().state, State::Paused);
    change(Verb::Unpause).unwrap();
    change(Verb::Stop).unwrap();
    assert_eq!(mine().state, State::Stopped);
    change(Verb::Start).unwrap();
    change(Verb::Restart).unwrap();
    for (verb, expected) in [
        (ComposeVerb::Stop, State::Stopped),
        (ComposeVerb::Start, State::Running),
        (ComposeVerb::Restart, State::Running),
    ] {
        act(Action::Compose(verb, project.clone(), "web".into())).unwrap();
        assert_eq!(mine().state, expected);
    }

    let volume = format!("{name}_data");
    let volumes = docker.volumes(&idle()).unwrap();
    assert!(
        volumes
            .iter()
            .any(|v| v.name == volume && v.project == name)
    );
    let network = docker
        .networks(&idle())
        .unwrap()
        .into_iter()
        .find(|n| n.project == name)
        .unwrap();
    assert!(
        act(Action::RemoveVolumes(vec![volume.clone()])).is_err(),
        "in use"
    );
    assert!(
        act(Action::RemoveNetworks(vec![network.id.clone()])).is_err(),
        "in use"
    );
    change(Verb::Stop).unwrap();
    change(Verb::Remove).unwrap();
    act(Action::RemoveVolumes(vec![volume])).unwrap();
    act(Action::RemoveNetworks(vec![network.id])).unwrap();

    // A tag of our own, so removing it cannot touch the user's alpine.
    let tag = format!("{name}:latest");
    docker
        .run(&["tag", "alpine:latest", &tag], &idle(), QUERY_TIMEOUT)
        .unwrap();
    act(Action::RemoveImages(vec![tag])).unwrap();

    // A registry that refuses the connection, so nothing is downloaded.
    let refused = docker.pull(&endpoint, "127.0.0.1:1/rakit-test:none", &idle(), &|_| {});
    assert!(matches!(refused, Err(Error::Failed(_))), "{refused:?}");
}

#[test]
fn reads_the_level_a_log_line_declares() {
    use super::logs::{Level, level};
    for (line, expected) in [
        (r#"{"level":"ERROR","msg":"x"}"#, Level::Error),
        (r#"{"level":"info","msg":"error handled"}"#, Level::Plain),
        ("time=1 level=warn msg=slow", Level::Warning),
        (
            "2026-12-24 03:39:13 UTC [35] WARNING: no locales",
            Level::Warning,
        ),
        ("12:00 FATAL: could not start", Level::Error),
        ("0 errors found, no warning", Level::Plain),
        ("", Level::Plain),
    ] {
        assert_eq!(level(line), expected, "{line}");
    }
}
