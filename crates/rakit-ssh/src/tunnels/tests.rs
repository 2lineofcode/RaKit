use super::client::{Client, PrivateDirectory, forwarding_args, master_command, wait};
use super::*;
use portable_pty::CommandBuilder;
use std::{
    path::Path,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

struct NoCredentials;
impl Credentials for NoCredentials {
    fn get(&self, _: &str) -> Result<Option<Zeroizing<Vec<u8>>>, &'static str> {
        Ok(None)
    }
    fn set(&self, _: &str, _: &[u8]) -> Result<(), &'static str> {
        Err("unused")
    }
    fn remove(&self, _: &str) -> Result<(), &'static str> {
        Ok(())
    }
}

fn tunnel() -> Tunnel {
    Tunnel {
        id: 1,
        host_id: 1,
        label: "Database".into(),
        local_port: 15432,
        remote_host: "localhost".into(),
        remote_port: 5432,
    }
}

fn host() -> Host {
    Host {
        id: 1,
        label: "Fixture".into(),
        address: "fixture.invalid".into(),
        ..Host::default()
    }
}

fn argv(command: &CommandBuilder) -> Vec<String> {
    command
        .get_argv()
        .iter()
        .map(|value| value.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn validates_ports_labels_and_destination_without_shell_or_forward_options() {
    for value in ["localhost", "127.0.0.1", "db.internal", "my_host"] {
        let tunnel = Tunnel {
            remote_host: value.into(),
            ..tunnel()
        };
        assert!(tunnel.validate().is_ok());
    }
    for value in [
        "",
        "-R",
        "::1",
        "host:80",
        "host;id",
        "a..b",
        "$(id)",
        "host\nname",
    ] {
        let tunnel = Tunnel {
            remote_host: value.into(),
            ..tunnel()
        };
        assert!(tunnel.validate().is_err());
    }
    for invalid in [
        Tunnel {
            local_port: 80,
            ..tunnel()
        },
        Tunnel {
            remote_port: 0,
            ..tunnel()
        },
        Tunnel {
            label: "x".repeat(81),
            ..tunnel()
        },
    ] {
        assert!(invalid.validate().is_err());
    }
    assert_eq!(tunnel().forward(), "127.0.0.1:15432:localhost:5432");
    let args = forwarding_args(Path::new("/tmp/private/control"), &tunnel());
    assert!(args.windows(2).any(|p| p == ["-F", "/dev/null"]));
    assert!(args.windows(2).any(|p| p == ["-O", "forward"]));
}

#[test]
fn master_disables_inherited_forwards_and_unsafe_config_but_preserves_endpoint_defaults() {
    let command = master_command(&host(), Path::new("/tmp/private/control"), false).unwrap();
    let args = argv(&command);
    for option in [
        "StrictHostKeyChecking=yes",
        "ClearAllForwardings=yes",
        "GatewayPorts=no",
        "UpdateHostKeys=no",
        "VerifyHostKeyDNS=no",
        "BatchMode=yes",
        "ControlMaster=yes",
        "ControlPersist=no",
        "PermitLocalCommand=no",
        "RemoteCommand=none",
        "ForwardAgent=no",
        "ForwardX11=no",
        "Tunnel=no",
    ] {
        assert!(args.iter().any(|v| v.ends_with(option)), "{option}");
    }
    assert!(
        !args
            .iter()
            .any(|v| ["-tt", "-L", "-R", "-D", "-f", "-l", "-p"].contains(&v.as_str()))
    );
    assert_eq!(&args[args.len() - 2..], ["--", "fixture.invalid"]);
    let option_like = Host {
        address: "-oProxyCommand=id".into(),
        ..host()
    };
    assert!(master_command(&option_like, Path::new("/tmp/c"), false).is_err());
    let password = argv(&master_command(&host(), Path::new("/tmp/c"), true).unwrap());
    assert!(password.iter().any(|v| v == "-oBatchMode=no"));
    assert!(password.iter().any(|v| v == "-oPubkeyAuthentication=no"));
}

#[test]
fn openssh_effective_config_cannot_inherit_other_forwardings_or_detach() {
    let directory = PrivateDirectory::new().unwrap();
    let config = directory.0.join("fixture-config");
    std::fs::write(&config, "Host *\n LocalForward 0.0.0.0:18080 127.0.0.1:80\n RemoteForward 18081 127.0.0.1:81\n DynamicForward 0.0.0.0:18082\n ForkAfterAuthentication yes\n ControlPersist yes\n RequestTTY force\n").unwrap();
    let socket = directory.0.join("control");
    let command = master_command(&host(), &socket, false).unwrap();
    let output = std::process::Command::new("/usr/bin/ssh")
        .args(["-G", "-F"])
        .arg(&config)
        .args(command.get_argv().iter().skip(1))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!text.lines().any(|line| line.starts_with("localforward ")
        || line.starts_with("remoteforward ")
        || line.starts_with("dynamicforward ")));
    assert!(text.contains("forkafterauthentication no"));
    assert!(text.contains("controlpersist no"));
    assert!(text.contains("requesttty false") || text.contains("requesttty no"));
    assert!(text.contains(&format!("controlpath {}", socket.display())));
    std::fs::remove_file(config).unwrap();
}

fn sleeper(script: &str) -> Client {
    let mut command = CommandBuilder::new("/bin/sh");
    command.args(["-c", script]);
    Client::spawn_command(command, None).unwrap()
}

#[test]
fn private_channel_is_owner_only_and_removed() {
    use std::os::unix::fs::PermissionsExt;
    let directory = PrivateDirectory::new().unwrap();
    let root = directory.0.clone();
    let mode = std::fs::metadata(&root).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    let _socket = std::os::unix::net::UnixListener::bind(root.join("control.temp")).unwrap();
    drop(directory);
    assert!(!root.exists());
}

#[test]
fn synthetic_pty_is_nonblocking_and_dropped_clients_are_killed_and_reaped() {
    let mut client = sleeper("printf 'synthetic diagnostic'; exec /bin/sleep 30");
    let pid = client.pid;
    assert!(client.alive().unwrap());
    assert!(client.alive().unwrap());
    drop(client);
    assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
}

#[test]
fn detecting_an_exited_master_keeps_its_pid_until_cleanup() {
    let mut client = sleeper("exit 0");
    let pid = client.pid as i32;
    let deadline = Instant::now() + Duration::from_secs(2);
    while client.alive().unwrap() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
    drop(client);
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
}

#[test]
fn stop_wakes_a_waiting_worker_and_joins_it() {
    let mut client = sleeper("exec /bin/sleep 30");
    let pid = client.pid;
    let cancelled = Arc::new(AtomicBool::new(false));
    let signal = cancelled.clone();
    let (wake, woken) = UnixStream::pair().unwrap();
    let worker = thread::spawn(move || {
        let output = client.output_fd().unwrap();
        while !signal.load(Ordering::Acquire) {
            assert!(client.alive().unwrap());
            wait(output, &woken);
        }
    });
    let mut run = Run {
        local_port: 15432,
        cancelled,
        wake,
        progress: Arc::default(),
        worker: Some(worker),
    };
    thread::sleep(Duration::from_millis(50));
    assert!(run.active());
    let now = Instant::now();
    run.stop();
    assert!(now.elapsed() < Duration::from_millis(800));
    assert!(!run.active());
    assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
}

#[test]
fn closed_service_refuses_starts_and_the_shared_profile_refuses_writes() {
    let home = tempfile::tempdir().unwrap();
    let data = DataDir::new(home.path(), None).unwrap();
    let service = Tunnels::new(data, Arc::new(NoCredentials));
    assert!(service.snapshot().unwrap().is_empty());
    let new = Tunnel { id: 0, ..tunnel() };
    assert!(service.save(new).is_err());
    assert!(service.remove(1).is_err());
    assert!(service.reorder(&[]).is_err());
    assert!(!home.path().join("Documents").exists());
    service.close();
    assert_eq!(service.start(1), Err("SSH tunnels are shutting down."));
}
