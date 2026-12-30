//! GitHub Releases provides metadata only. The browser handles downloads.
use super::*;
use semver::Version;
use serde::Deserialize;

const REPO: &str = "https://github.com/2lineofcode/RaKit/releases";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const FAILED: &str = "Could not check for updates. Please try again.";
const INVALID: &str = "Invalid release information.";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

struct Update {
    version: Version,
    notes: String,
    download: Option<String>,
}

type Check = Result<Option<Update>, &'static str>;

fn parse(bytes: &[u8], current: &str, platform: (&str, &str)) -> Check {
    let release: Release = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let version =
        Version::parse(release.tag_name.strip_prefix('v').ok_or(INVALID)?).map_err(|_| INVALID)?;
    if !version.pre.is_empty()
        || !version.build.is_empty()
        || version <= Version::parse(current).map_err(|_| INVALID)?
    {
        return Ok(None);
    }
    let download = match platform {
        ("macos", "aarch64") => Some(format!("RaKit-{version}-macos-arm64.dmg")),
        ("linux", "x86_64") => Some(format!("rakit_{version}_amd64.deb")),
        _ => None,
    }
    .and_then(|name| {
        let url = format!("{REPO}/download/v{version}/{name}");
        release
            .assets
            .iter()
            .any(|a| a.name == name && a.browser_download_url == url)
            .then_some(url)
    });
    Ok(Some(Update {
        version,
        notes: release.body.unwrap_or_default(),
        download,
    }))
}

async fn latest() -> Check {
    let client = reqwest::Client::builder()
        .user_agent(concat!("RaKit/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| FAILED)?;
    let mut response = client
        .get("https://api.github.com/repos/2lineofcode/RaKit/releases/latest")
        .send()
        .await
        .map_err(|_| FAILED)?;
    match response.status().as_u16() {
        200 => {}
        404 => return Err("No public release found."),
        403 | 429 => return Err("GitHub denied the request. Try again later."),
        _ => return Err(FAILED),
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| FAILED)? {
        if bytes.len() + chunk.len() > 1024 * 1024 {
            return Err(INVALID);
        }
        bytes.extend_from_slice(&chunk);
    }
    parse(
        &bytes,
        CURRENT,
        (std::env::consts::OS, std::env::consts::ARCH),
    )
}

impl Workspace {
    pub(super) fn check_updates(
        &mut self,
        manual: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.manual_update |= manual;
        if manual && let Some((panel, _)) = &self.settings {
            panel.update(cx, |panel, cx| {
                panel.checking_updates = true;
                cx.notify();
            });
        }
        if self.update_check.is_some() {
            return;
        }
        let Some(runtime) = crate::runtime::get() else {
            return self.show_update(Err(FAILED), window, cx);
        };
        let task = runtime.spawn(latest());
        self.update_check = Some(task.abort_handle());
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await.unwrap_or(Err(FAILED));
            let _ = this.update_in(cx, |this, window, cx| this.show_update(result, window, cx));
        })
        .detach();
    }

    fn show_update(&mut self, result: Check, window: &mut Window, cx: &mut Context<Self>) {
        self.update_check = None;
        let manual = std::mem::take(&mut self.manual_update);
        if let Some((panel, _)) = &self.settings {
            panel.update(cx, |panel, cx| {
                panel.checking_updates = false;
                cx.notify();
            });
        }
        if self.closing || window.has_active_prompt() {
            return;
        }
        let update = match result {
            Ok(Some(update)) => update,
            other => {
                if manual {
                    let message = other.err().unwrap_or("RaKit is up to date.");
                    let _answer =
                        window.prompt(PromptLevel::Info, t(message), None, &[t("OK")], cx);
                }
                return;
            }
        };
        let version = update.version.to_string();
        let title = tf(
            "RaKit {0} is available (installed {1})",
            &[&version, CURRENT],
        );
        let mut actions = vec![t("Later"), t("View release")];
        if update.download.is_some() {
            actions.push(t("Download update"));
        }
        let mut notes: String = update.notes.chars().take(800).collect();
        if notes.len() < update.notes.len() {
            notes.push('…');
        }
        let answer = window.prompt(PromptLevel::Info, &title, Some(&notes), &actions, cx);
        cx.spawn_in(window, async move |_, cx| {
            let url = match answer.await {
                Ok(1) => Some(format!("{REPO}/tag/v{version}")),
                Ok(2) => update.download,
                _ => None,
            };
            if let Some(url) = url {
                let _ = cx.update(|_, cx| cx.open_url(&url));
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{FAILED, REPO, parse, t, test_support};
    use gpui::TestAppContext;

    const MAC: (&str, &str) = ("macos", "aarch64");
    const FILE: &str = "RaKit-0.10.0-macos-arm64.dmg";

    fn fixture(name: &str) -> serde_json::Value {
        serde_json::json!({
            "tag_name":"v0.10.0", "draft":false, "prerelease":false, "body":"Fixes",
            "assets":[{"name":name,"browser_download_url":format!("{REPO}/download/v0.10.0/{name}")}]
        })
    }

    #[test]
    fn stable_releases_only_and_exact_package_urls() {
        let mut data = fixture(FILE);
        let check =
            |data: &serde_json::Value, current| parse(data.to_string().as_bytes(), current, MAC);
        for current in ["0.10.0", "1.0.0"] {
            assert!(check(&data, current).unwrap().is_none());
        }
        let linux = ("linux", "x86_64");
        assert!(
            parse(data.to_string().as_bytes(), "0.9.0", linux)
                .unwrap()
                .unwrap()
                .download
                .is_none()
        );
        assert!(
            parse(
                fixture("rakit_0.10.0_amd64.deb").to_string().as_bytes(),
                "0.9.0",
                linux
            )
            .unwrap()
            .unwrap()
            .download
            .is_some()
        );
        data["assets"][0]["browser_download_url"] = "https://example.org/file".into();
        assert!(check(&data, "0.9.0").unwrap().unwrap().download.is_none());
        data["prerelease"] = true.into();
        assert!(check(&data, "0.9.0").unwrap().is_none());
        data["prerelease"] = false.into();
        data["tag_name"] = "v0.10.0/../other".into();
        assert!(check(&data, "0.9.0").is_err());
    }

    #[gpui::test]
    fn settings_joins_startup_check_and_opens_package(cx: &mut TestAppContext) {
        let (harness, view, cx) = test_support::open(cx);
        cx.update(|window, cx| {
            view.update(cx, |ws, cx| {
                ws.show_update(Err(FAILED), window, cx);
                // Simulate a pending startup response without contacting GitHub.
                ws.update_check = Some(
                    crate::runtime::get()
                        .unwrap()
                        .spawn(async {})
                        .abort_handle(),
                );
                ws.open_settings(window, cx);
            })
        });
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        let button = cx.debug_bounds("check-updates").unwrap();
        cx.simulate_click(button.center(), Default::default());
        cx.run_until_parked();
        cx.update(|window, cx| {
            view.update(cx, |ws, cx| {
                assert!(ws.manual_update);
                ws.show_update(
                    parse(fixture(FILE).to_string().as_bytes(), "0.9.0", MAC),
                    window,
                    cx,
                );
            })
        });
        assert!(cx.pending_prompt().unwrap().1.contains("Fixes"));
        cx.simulate_prompt_answer(t("Download update"));
        cx.run_until_parked();
        assert_eq!(
            cx.opened_url().unwrap(),
            format!("{REPO}/download/v0.10.0/{FILE}")
        );
        harness.close(cx);
    }
}
