<p align="center">
  <img src="crates/rakit-app/assets/app-icon.png" width="80" alt="">
</p>
<h1 align="center">RaKit</h1>
<p align="center"><strong>A native macOS terminal built with Rust and GPUI.</strong></p>
<p align="center">
  <a href="https://github.com/2lineofcode/RaKit/releases/latest">Download for Mac</a> ·
  <a href="#your-first-session">Keyboard shortcuts</a> ·
  <a href="#build-and-install">Build from source</a> ·
  <a href="docs/features.md">Feature guide</a>
</p>

Run a local shell beside an SSH session, review a Git diff, or query a database in the same window. Press **⌘P** to find a command, or open the menu in the top-right corner to switch tools.

![RaKit on macOS with the workspace menu open above the terminal command editor](docs/images/macos-workspace.png)

## Get started

1. On an **Apple Silicon Mac**, download the `macos-arm64.dmg` file from [GitHub Releases](https://github.com/2lineofcode/RaKit/releases/latest).
2. Open the disk image, drag **RaKit.app** into **Applications**, then launch RaKit. The macOS build is ad hoc signed and has not been notarized by Apple.
3. Type `pwd` in the command editor and press **Return**. Local shells use `/bin/zsh`. Press **⌘D** to open a second shell alongside the first.

Release builds check for updates at startup in the normal profile. You can also open **Settings → Check for Updates**. Review the release notes, download the new package, then quit RaKit and replace the app manually.

[Linux support is experimental](#linux-experimental).

### Your first session

| In the terminal | Shortcut | Switch tools | Shortcut |
| --- | --- | --- | --- |
| New tab | ⌘T | [Network Tools](docs/features.md#network-tools) | ⌥1 |
| Split right / below | ⌘D / ⌘⇧D | Notes | ⌥2 |
| Toggle Explorer | ⌘B | [SSH and SFTP](docs/features.md#port-forwarding-and-sftp) | ⌥3 |
| Find a file | ⌘⌥P | [Database](docs/features.md#workspace-and-navigation) | ⌥4 |
| Search saved commands | ⌘⇧P | [Docker Manager](docs/features.md#docker-manager) | ⌥5 |
| Scroll split panes together | ⌘⌥L | System Monitor | ⌥S |
| Toggle Zen Mode | ⌘⌥Z | Agent Inbox | ⌥A |
| Open the floating terminal | ⌘⌥T | Command Palette | ⌘P |
| Close the active view, preview, or pane | ⌘W | Settings | ⌘, |

**Connect to a server.** Open SSH with **⌥3** and add a host, or run `ssh user@host` in a local shell. Verify the host key fingerprint before accepting a new host. You can save an eligible connection after login.

**Find an agent waiting for input.** Type `agents:` in the Command Palette. Waiting sessions appear first. The Agent Inbox badge in the command editor shows how many need a reply. To include [agents in other local apps](docs/data.md#external-agent-sessions), enable **Settings → Terminal → Agents → Track agents outside RaKit** and install the updated hooks.

**Inspect containers.** Docker Manager needs the Docker CLI and a running compatible daemon. When Finder launches RaKit with a limited `PATH`, RaKit also checks `~/.kiri/bin/docker`.

### Make the terminal yours

| [![Dark themes and ANSI palette previews on macOS](docs/images/macos-themes.png)](docs/images/macos-themes.png) | [![Searchable keyboard shortcuts on macOS](docs/images/macos-shortcuts.png)](docs/images/macos-shortcuts.png) |
| :---: | :---: |
| **General → Appearance** | **Keyboard Shortcuts** |

Open **Settings** with **⌘,** to change the theme or reassign a shortcut. New profiles use Catppuccin Macchiato in dark mode and Alabaster in light mode. RaKit themes let you choose an accent. Community themes keep their [original terminal palettes](docs/reuse.md#community-terminal-palettes), so some light colors may have low contrast.

Under **Terminal → Input**, choose how new tabs and SSH sessions handle typing.

- **RaKit** (default) gives you a separate command editor.
- **Shell (PS1)** places the editor beside your shell prompt when shell integration reports it is ready.
- **Shell (Raw)** sends keystrokes straight to the terminal for shell-specific editing shortcuts.

Search Settings for **Terminal Background** to add a photo or an ASCII animation. Backgrounds are off by default. To restore the welcome guide after hiding it, enable **Terminal → Show shortcut hints in empty terminals**.

### Where your data goes

RaKit stores its normal profile in `~/Documents/RaKit`. Click the folder icon beside the version in the Settings sidebar to open the active profile.

**Saved SSH and PostgreSQL passwords and AI API keys are plain text in local files.** They can be included in backups or synced with Documents. Check [data and credentials](docs/data.md) before sharing a profile or moving to another computer.

See the [feature guide](docs/features.md) for supported workflows, platform differences, and known limitations.

---

## For developers

[Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [License](#license)

The [workspace](Cargo.toml) contains six crates. Start with the [architecture](docs/architecture.md) for the terminal data flow and crate boundaries.

### Build and install

On macOS, install the Xcode developer tools and macOS SDK. For [Linux](#linux-experimental), install the packages below first. Both platforms use Git, Make, and [rustup](https://rustup.rs/) with the [pinned Rust toolchain](rust-toolchain.toml) (1.100.0, rustfmt, Clippy). Start from a Git checkout so the build scripts can locate the shared build lock.

```sh
git clone https://github.com/2lineofcode/RaKit.git
cd RaKit
```

```sh
make doctor
make deps
make run-isolated
```

The development watcher checks for changes every two seconds and relaunches after a successful build. A failed build leaves the previous app running. Press **Ctrl+C** to stop both before launching another copy. The isolated profile lives in `target/dev-profile`. On macOS the watcher seeds missing settings and shortcuts from your normal profile. **`make run` uses your normal profile.**

To [test Agent Inbox in the isolated profile](docs/data.md#testing-external-agents), enable **Track agents outside RaKit**, then run `scripts/dev-agent claude` or `scripts/dev-agent codex` from another terminal in the checkout. Each launch gets a temporary CLI configuration.

Run `make install` to build and install a release. Override the destination with an absolute path, for example `make install INSTALL_DIR="$HOME/Applications"` on macOS.

| Target | macOS | Linux |
| --- | --- | --- |
| `make build` | `target/release/bundle/RaKit.app` | `target/agent/release/rakit-app` |
| `make install` | `/Applications/RaKit.app` | `~/.local/bin/rakit-app`, icon, and desktop entry |
| Package | `make bundle-macos` creates `target/release/bundle/RaKit.dmg` | `make bundle-linux` creates a Debian package in `target/agent/release/bundle/` |

### Updates and releases

The app checks GitHub without authentication. Startup failures are silent. Manual checks show the result. **View release** opens the full notes. **Download update** opens the matching package in your browser when available. For source installations, update the checkout and repeat `make install` to keep the same install location.

For maintainers, set the stable `MAJOR.MINOR.PATCH` version in [rakit-app](crates/rakit-app/Cargo.toml) and refresh the app entry in `Cargo.lock`. Pushing a `v*` tag skips formatting, Clippy and tests. The [release workflow](.github/workflows/check.yml) verifies that the tag matches the app version (for example `v0.1.0`), builds both packages and publishes a GitHub Release with generated notes. Keep the tagged source publicly accessible. macOS builds are ad hoc signed and lack notarization.

### Development checks

- GitHub Actions caches Cargo downloads and the compiled dependencies from `target/agent` separately for Linux and macOS. Only successful runs on the default branch save caches. Branch pushes and pull requests run all checks even when a cache is available.
- `make help` lists platform targets. Both platforms run `make test` with temporary data and shell configuration directories. `make check` runs formatting checks and Clippy. `make test` runs workspace tests and, on Linux, installation and cleanup tests.
- For a focused test, use `scripts/cargo-agent test --locked -p rakit-app background::tests`. The wrapper serializes builds across worktrees and uses `target/agent`. Follow [AGENTS.md](AGENTS.md) for shared-machine builds.
- `make clean` removes build outputs and keeps the development profile.
### Linux (experimental)

Install the x86-64 `.deb` from [GitHub Releases](https://github.com/2lineofcode/RaKit/releases/latest) with your package manager. Open **RaKit** from the application menu in an X11 or Wayland session with Vulkan support. Use **Super** for **⌘** and **Alt** for **⌥**.

<details>
<summary>Ubuntu build dependencies and desktop setup</summary>

On Ubuntu, install the following packages for building, packaging, and common runtime features.

```sh
sudo apt install build-essential python3 dpkg-dev procps pkg-config libssl-dev libbsd-dev libfontconfig1-dev \
  libxkbcommon-x11-dev libwayland-dev libx11-dev libxcb1-dev libvulkan1 \
  zsh git openssh-client openssh-sftp-server x11-utils xdg-utils libglib2.0-bin \
  iproute2 iputils-ping traceroute lsof libnotify-bin netcat-openbsd
```

When neither `DISPLAY` nor `WAYLAND_DISPLAY` is set, the watcher looks for an accessible X11 session. It prefers the only session with an active window. If the choice is ambiguous, select a desktop interactively or set `DISPLAY` explicitly, for example `DISPLAY=:10 make run-isolated`. Check [Linux support](docs/features.md#linux) for desktop integration limits.

[View the Linux workspace](docs/images/workspace.png)

</details>

### Project documentation

| Guide | What it covers |
| --- | --- |
| [Features](docs/features.md) and [roadmap](docs/roadmap.md) | Implementation status, validation, and remaining work |
| [Architecture](docs/architecture.md) and [design](docs/design.md) | Runtime ownership, UI conventions, and shared components |
| [Data](docs/data.md) | Profile layout, compatibility, and credentials |
| [External agent sessions](docs/data.md#external-agent-sessions) | Setup, privacy and focus for agents launched outside RaKit |
| [Benchmarks](docs/benchmark.md) | Release measurements and historical pilots |
| [Decisions](docs/decisions.md) | Design choices, rationale, and superseded decisions |
| [Code provenance](docs/reuse.md) | Source credits and licenses |

## License

RaKit is licensed under the [GNU Affero General Public License v3.0 only](LICENSE) (`AGPL-3.0-only`). It includes adaptations of Warp by Denver Technologies, Inc. See [source credits and third-party licenses](docs/reuse.md) for attribution and the [distribution decision](docs/decisions.md#d65-publish-rakit-under-agpl-30-only) for release requirements.

The macOS app includes `Contents/Resources/NOTICE.txt`. The Linux installer includes `share/doc/rakit/copyright` under the installation prefix.
