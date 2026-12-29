use super::{
    Container, Context, Detail, Error, ITEM_LIMIT, Image, Mount, MountPoint, Network, Port,
    Project, Result, State, Stats, Version, Volume, valid_id,
};
use serde::{Deserialize, de::DeserializeOwned};
use std::collections::{BTreeMap, HashMap};

/// Only what the UI shows; `Config.Env` and `Cmd` never leave the daemon.
pub(super) const CONTAINER_TEMPLATE: &str = concat!(
    r#"{"id":{{json .Id}},"name":{{json .Name}},"image":{{json .Config.Image}},"#,
    r#""image_id":{{json .Image}},"created":{{json .Created}},"state":{{json .State.Status}},"#,
    r#""started":{{json .State.StartedAt}},"finished":{{json .State.FinishedAt}},"#,
    r#""exit":{{json .State.ExitCode}},"#,
    r#""health":{{with .State}}{{with index . "Health"}}{{json .Status}}{{else}}""{{end}}{{end}},"#,
    r#""ports":{{json .NetworkSettings.Ports}},"#,
    r#""networks":[{{range $k,$v := .NetworkSettings.Networks}}{{json $k}},{{end}}""],"#,
    r#""mounts":{{json .Mounts}},"#,
    r#""project":{{json (index .Config.Labels "com.docker.compose.project")}},"#,
    r#""service":{{json (index .Config.Labels "com.docker.compose.service")}},"#,
    r#""workdir":{{json (index .Config.Labels "com.docker.compose.project.working_dir")}},"#,
    r#""files":{{json (index .Config.Labels "com.docker.compose.project.config_files")}},"#,
    r#""env_file":{{json (index .Config.Labels "com.docker.compose.project.environment_file")}},"#,
    r#""builder":{{json (index .Config.Labels "dev.kiri.builder")}},"#,
    r#""depends":{{json (index .Config.Labels "com.docker.compose.depends_on")}}}"#,
);
pub(super) const VOLUME_TEMPLATE: &str = r#"{"name":{{json .Name}},"driver":{{json .Driver}},"project":{{json (.Label "com.docker.compose.project")}}}"#;
pub(super) const NETWORK_TEMPLATE: &str = r#"{"id":{{json .ID}},"name":{{json .Name}},"driver":{{json .Driver}},"scope":{{json .Scope}},"project":{{json (.Label "com.docker.compose.project")}}}"#;

/// One JSON document per line.
fn lines<T: DeserializeOwned>(bytes: &[u8]) -> Result<Vec<T>> {
    let text = std::str::from_utf8(bytes).map_err(|_| Error::Malformed)?;
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .take(ITEM_LIMIT)
        .map(|line| serde_json::from_str(line).map_err(|_| Error::Malformed))
        .collect()
}

pub(super) fn contexts(bytes: &[u8]) -> Result<Vec<Context>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Raw {
        name: String,
        #[serde(default)]
        docker_endpoint: String,
        #[serde(default)]
        current: bool,
    }
    Ok(lines::<Raw>(bytes)?
        .into_iter()
        .map(|raw| Context {
            name: raw.name,
            endpoint: super::redact::url_credentials(&raw.docker_endpoint),
            current: raw.current,
        })
        .collect())
}

pub(super) fn version(bytes: &[u8]) -> Result<Version> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Side {
        version: String,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Raw {
        client: Side,
        server: Option<Side>,
    }
    let raw: Raw = serde_json::from_slice(bytes).map_err(|_| Error::Malformed)?;
    Ok(Version {
        client: raw.client.version,
        server: raw
            .server
            .ok_or_else(|| Error::DaemonDown(String::new()))?
            .version,
    })
}

/// `2026-12-28T08:33:26.639Z` as seconds since the epoch; `None` for Go's zero time.
pub(super) fn timestamp(text: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if year < 1971 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Howard Hinnant's days-from-civil.
    let shifted = if month <= 2 { year - 1 } else { year };
    let era = shifted / 400;
    let of_era = shifted - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719468;
    let zone = text
        .get(19..)?
        .trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match zone.get(..1) {
        Some("+" | "-") => {
            let part = |range| zone.get(range).and_then(|v: &str| v.parse::<i64>().ok());
            let seconds = part(1..3)? * 3600 + part(4..6)? * 60;
            if zone.starts_with('+') {
                seconds
            } else {
                -seconds
            }
        }
        _ => 0,
    };
    Some(days * 86400 + hour * 3600 + minute * 60 + second - offset)
}

pub(super) fn containers(bytes: &[u8]) -> Result<Vec<Container>> {
    #[derive(Deserialize)]
    struct Binding {
        #[serde(rename = "HostIp", default)]
        ip: String,
        #[serde(rename = "HostPort", default)]
        port: String,
    }
    #[derive(Deserialize)]
    struct RawMount {
        #[serde(rename = "Type", default)]
        kind: String,
        #[serde(rename = "Name", default)]
        name: String,
        #[serde(rename = "Source", default)]
        source: String,
    }
    #[derive(Deserialize)]
    struct Raw {
        id: String,
        name: String,
        image: String,
        image_id: String,
        created: String,
        state: String,
        started: String,
        finished: String,
        exit: i64,
        health: String,
        ports: Option<BTreeMap<String, Option<Vec<Binding>>>>,
        networks: Vec<String>,
        mounts: Option<Vec<RawMount>>,
        project: Option<String>,
        service: Option<String>,
        workdir: Option<String>,
        files: Option<String>,
        env_file: Option<String>,
        #[serde(default)]
        builder: Option<String>,
        #[serde(default)]
        depends: Option<String>,
    }
    let list = |value: Option<String>| -> Vec<String> {
        value
            .unwrap_or_default()
            .split(',')
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect()
    };
    lines::<Raw>(bytes)?
        .into_iter()
        .map(|raw| {
            if !valid_id(&raw.id) {
                return Err(Error::Malformed);
            }
            let mut ports = Vec::new();
            for (key, bindings) in raw.ports.unwrap_or_default() {
                let (port, protocol) = key.split_once('/').ok_or(Error::Malformed)?;
                // Ranges are not listed per port; skip what is not a single number.
                let Ok(container) = port.parse() else {
                    continue;
                };
                let port = |host| Port {
                    container,
                    protocol: protocol.into(),
                    host,
                };
                let bindings = bindings.unwrap_or_default();
                if bindings.is_empty() {
                    ports.push(port(None));
                }
                for binding in bindings {
                    let Ok(number) = binding.port.parse() else {
                        continue;
                    };
                    ports.push(port(Some((binding.ip, number))));
                }
            }
            ports.sort_by_key(|port| (port.host.is_none(), port.container));
            // IPv4 and IPv6 bindings of one publication read as one.
            ports.dedup_by(|b, a| {
                a.container == b.container
                    && a.protocol == b.protocol
                    && a.host.as_ref().map(|h| h.1) == b.host.as_ref().map(|h| h.1)
            });
            let project = raw
                .project
                .filter(|name| !name.is_empty())
                .map(|name| Project {
                    name,
                    directory: raw.workdir.unwrap_or_default(),
                    files: list(raw.files),
                    env_files: list(raw.env_file),
                });
            Ok(Container {
                internal: raw.builder.as_deref() == Some("1"),
                // `service:condition:restart`, comma separated.
                depends_on: list(raw.depends)
                    .iter()
                    .filter_map(|need| need.split(':').next())
                    .map(str::to_owned)
                    .collect(),
                name: raw.name.trim_start_matches('/').into(),
                image: raw.image,
                image_id: raw.image_id,
                state: match raw.state.as_str() {
                    "running" => State::Running,
                    "paused" => State::Paused,
                    "restarting" => State::Restarting,
                    _ => State::Stopped,
                },
                status: raw.state,
                health: raw.health,
                exit_code: raw.exit,
                created: timestamp(&raw.created).unwrap_or(0),
                started: timestamp(&raw.started),
                finished: timestamp(&raw.finished),
                ports,
                networks: raw.networks.into_iter().filter(|n| !n.is_empty()).collect(),
                mounts: raw
                    .mounts
                    .unwrap_or_default()
                    .into_iter()
                    .map(|mount| {
                        let volume = mount.kind == "volume";
                        Mount {
                            source: if volume { mount.name } else { mount.source },
                            volume,
                        }
                    })
                    .collect(),
                project,
                service: raw.service.unwrap_or_default(),
                id: raw.id,
            })
        })
        .collect()
}

/// `14.89MiB`, `1.2kB` and the other units Docker prints.
pub(super) fn bytes(text: &str) -> Option<u64> {
    let split = text.find(|c: char| !c.is_ascii_digit() && c != '.')?;
    let (number, unit) = text.split_at(split);
    let number: f64 = number.parse().ok()?;
    let scale: f64 = match unit {
        "B" => 1.,
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        "KiB" => 1024.,
        "MiB" => 1024. * 1024.,
        "GiB" => 1024. * 1024. * 1024.,
        "TiB" => 1024. * 1024. * 1024. * 1024.,
        _ => return None,
    };
    Some((number * scale) as u64)
}

pub(super) fn stats(input: &[u8]) -> Result<Vec<Stats>> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(rename = "ID")]
        id: String,
        #[serde(rename = "CPUPerc")]
        cpu: String,
        #[serde(rename = "MemUsage")]
        memory: String,
    }
    // A container that just stopped reports `--`; it has no sample.
    Ok(lines::<Raw>(input)?
        .into_iter()
        .filter_map(|raw| {
            let cpu = raw.cpu.strip_suffix('%')?.parse().ok()?;
            let memory = bytes(raw.memory.split('/').next()?.trim())?;
            Some(Stats {
                id: raw.id,
                cpu,
                memory,
            })
        })
        .collect())
}

pub(super) fn images(input: &[u8]) -> Result<Vec<Image>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Raw {
        #[serde(rename = "ID")]
        id: String,
        repository: String,
        tag: String,
        size: String,
        #[serde(default)]
        created_since: String,
    }
    Ok(lines::<Raw>(input)?
        .into_iter()
        .map(|raw| Image {
            id: raw.id,
            repository: raw.repository,
            tag: raw.tag,
            size: raw.size,
            created: raw.created_since,
        })
        .collect())
}

pub(super) fn volumes(input: &[u8]) -> Result<Vec<Volume>> {
    #[derive(Deserialize)]
    struct Raw {
        name: String,
        driver: String,
        project: String,
    }
    Ok(lines::<Raw>(input)?
        .into_iter()
        .map(|raw| Volume {
            name: raw.name,
            driver: raw.driver,
            project: raw.project,
            created: None,
        })
        .collect())
}

/// Creation times by volume name.
pub(super) fn volume_dates(input: &[u8]) -> Result<HashMap<String, i64>> {
    #[derive(Deserialize)]
    struct Raw {
        name: String,
        created: String,
    }
    Ok(lines::<Raw>(input)?
        .into_iter()
        .filter_map(|raw| Some((raw.name, timestamp(&raw.created)?)))
        .collect())
}

/// `docker system df --verbose`, volumes only.
pub(super) fn volume_sizes(input: &[u8]) -> Result<HashMap<String, String>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Raw {
        name: String,
        size: String,
    }
    Ok(lines::<Option<Vec<Raw>>>(input)?
        .into_iter()
        .flatten()
        .flatten()
        .map(|raw| (raw.name, raw.size))
        .collect())
}

/// Subnets and creation time by network ID.
pub(super) fn network_details(input: &[u8]) -> Result<HashMap<String, (String, Option<i64>)>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Config {
        #[serde(default)]
        subnet: String,
    }
    #[derive(Deserialize)]
    struct Raw {
        id: String,
        created: String,
        ipam: Option<Vec<Config>>,
    }
    Ok(lines::<Raw>(input)?
        .into_iter()
        .map(|raw| {
            let subnets: Vec<String> = raw
                .ipam
                .unwrap_or_default()
                .into_iter()
                .map(|config| config.subnet)
                .filter(|subnet| !subnet.is_empty())
                .collect();
            (raw.id, (subnets.join(", "), timestamp(&raw.created)))
        })
        .collect())
}

pub(super) const DETAIL_TEMPLATE: &str = concat!(
    r#"{"entrypoint":{{json .Config.Entrypoint}},"command":{{json .Config.Cmd}},"#,
    r#""workdir":{{json .Config.WorkingDir}},"user":{{json .Config.User}},"#,
    r#""env":{{json .Config.Env}},"mounts":{{json .Mounts}}}"#,
);

pub(super) fn detail(input: &[u8]) -> Result<Detail> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Mount {
        #[serde(default)]
        name: String,
        #[serde(default)]
        source: String,
        #[serde(default)]
        destination: String,
        #[serde(rename = "RW", default)]
        writable: bool,
    }
    #[derive(Deserialize)]
    struct Raw {
        entrypoint: Option<Vec<String>>,
        command: Option<Vec<String>>,
        workdir: String,
        user: String,
        env: Option<Vec<String>>,
        mounts: Option<Vec<Mount>>,
    }
    let raw = lines::<Raw>(input)?.pop().ok_or(Error::Malformed)?;
    let mut command = raw.entrypoint.unwrap_or_default();
    command.extend(raw.command.unwrap_or_default());
    Ok(Detail {
        command: command.join(" "),
        working_dir: raw.workdir,
        user: raw.user,
        env: raw
            .env
            .unwrap_or_default()
            .into_iter()
            .map(|pair| match pair.split_once('=') {
                Some((key, value)) => (key.to_owned(), value.to_owned()),
                None => (pair, String::new()),
            })
            .collect(),
        mounts: raw
            .mounts
            .unwrap_or_default()
            .into_iter()
            .map(|mount| MountPoint {
                source: if mount.name.is_empty() {
                    mount.source
                } else {
                    mount.name
                },
                target: mount.destination,
                writable: mount.writable,
            })
            .collect(),
    })
}

pub(super) fn networks(input: &[u8]) -> Result<Vec<Network>> {
    #[derive(Deserialize)]
    struct Raw {
        id: String,
        name: String,
        driver: String,
        scope: String,
        project: String,
    }
    Ok(lines::<Raw>(input)?
        .into_iter()
        .map(|raw| Network {
            id: raw.id,
            name: raw.name,
            driver: raw.driver,
            scope: raw.scope,
            project: raw.project,
            subnet: String::new(),
            created: None,
        })
        .collect())
}
