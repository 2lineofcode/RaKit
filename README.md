# RaKit

RaKit is a desktop terminal for macOS with experimental Linux support. Run local shells and SSH sessions side by side, transfer files with SFTP, review Git changes, and query SQLite or PostgreSQL without leaving the window.

[Build from source](#build-and-install) · [Keyboard shortcuts](#your-first-session) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [License](#license)

![RaKit in dark mode on Linux, with shortcuts for splitting a pane, opening the Command Palette and toggling Explorer above the command composer](docs/images/workspace.png)

## Get started

- **macOS** — If you have a disk image, open it, copy **RaKit.app** to **Applications**, and launch RaKit.
- **Linux (experimental)** — If you have a Debian package, install it with your package manager and open **RaKit** from the application menu. You need an X11 or Wayland session and Vulkan support.

Local terminals use `/bin/zsh`.

To install from source, follow [Build and install](#build-and-install). The macOS build uses an ad hoc signature and has not been notarized.

### Your first session

1. Type `pwd` in the command box and press **Enter**. Use **⌘D** to open another shell to the right or **⌘⇧D** to split below.
2. Press **⌘P** to find a command or workspace. **⌘⇧P** opens saved commands. On Linux, use **Super** in place of **⌘** and **Alt** in place of **Option (⌥)**.
3. To connect to a server, open **SSH** with **Option+3** and add a host, or type `ssh user@host` in a local shell. Check the host key fingerprint before accepting a new host. You can save an eligible connection after a successful login.

| To do this | Default shortcut |
| --- | --- |
| Open a terminal tab | ⌘T |
| Close the active view, preview, or pane | ⌘W |
| Find a file | ⌘⌥P |
| Open [Network Tools](docs/features.md#network-tools) | Option+1 |
| Open Notes | Option+2 |
| Open [SSH and SFTP](docs/features.md#port-forwarding-and-sftp) | Option+3 |
| Open [Database](docs/features.md#workspace-and-navigation) | Option+4 |
| Open [Docker Manager](docs/features.md#docker-manager) | Option+5 |
| Toggle System Monitor | Option+S |
| Toggle Agent Inbox | Option+A |
| Open Settings | ⌘, |
| Toggle Zen Mode | ⌘⌥Z |
| Open the floating terminal | ⌘⌥T |
| Scroll split panes together | ⌘⌥L |

Open **System Monitor** or **Agent Inbox** from the Command Palette. Type `agents:` to search live sessions. Agents waiting for input appear first. When sessions are live, click **Agent Inbox** in the top-right corner of the RaKit composer. Its badge counts sessions waiting for input. You can change either shortcut in **Settings → Keyboard Shortcuts**.

To monitor [agents running in other local apps](docs/data.md#external-agent-sessions), enable **Track agents outside RaKit** under **Settings → Terminal → Agents** and install the updated hooks. External notifications are optional.

To use [Docker Manager](docs/features.md#docker-manager), install the Docker CLI and start a compatible daemon. On macOS, RaKit also checks `~/.kiri/bin/docker` when Finder launches the app with a limited `PATH`.

### Make the terminal yours

In **Settings → Terminal → Input**, choose an **Input type** for new tabs and SSH connections.

- **RaKit** (default) gives you a separate command editor.
- **Shell (PS1)** keeps your shell prompt and places the editor next to it when shell integration reports that the prompt is ready.
- **Shell (Raw)** sends keystrokes directly to the terminal. Choose this if you rely on shell-specific editing shortcuts.

New profiles open in a centered 725 × 494 pt window with dark mode, Catppuccin Macchiato and the terminal background turned off. An empty, unsplit terminal shows a greeting and a short IT joke on the left and six shortcut hints on the right by default. Select **Don’t show again** at the bottom right to hide the guide. Restore it in **Settings → Terminal → Show shortcut hints in empty terminals**. Light mode uses Alabaster. In **Settings → General → Appearance**, choose a RaKit color theme to show **Accent color**. Other themes supply their own accent. The picker shows the accent beside the normal and bright ANSI rows. Community themes preserve their [terminal palettes](docs/reuse.md#community-terminal-palettes), so some light colors may have low contrast.

Search Settings for **Terminal Background** to pick a photo, an ASCII animation, or **Off**. For photos, adjust zoom and position, choose **Use as background**, then **Apply**. Lower the opacity to make text easier to read, even in an empty pane.

### Where your data goes

RaKit stores its normal profile in `~/Documents/RaKit`. Click the folder icon beside the version in the Settings sidebar to open the active profile.

**Saved SSH and PostgreSQL passwords and AI API keys are plain text in local files.** They can be included in backups or synced with Documents. Check [data and credentials](docs/data.md) before sharing a profile or moving to another computer.

See the [feature guide](docs/features.md) for supported workflows, platform differences, and known limitations.

---

## For developers

RaKit uses Rust and GPUI. The [workspace](Cargo.toml) contains six crates. Start with the [architecture](docs/architecture.md) for the terminal data flow and crate boundaries.

### Build and install

Use Git, Make, and [rustup](https://rustup.rs/) with the [pinned Rust toolchain](rust-toolchain.toml) (1.100.0, rustfmt, Clippy). Start from a Git checkout so the build scripts can locate the shared build lock.

```sh
git clone https://github.com/2lineofcode/RaKit.git
cd RaKit
```

**macOS** requires the Xcode developer tools and macOS SDK. **Linux** needs development headers and desktop tools. On Ubuntu, install the following packages for building, packaging, and common runtime features.

```sh
sudo apt install build-essential python3 dpkg-dev procps pkg-config libssl-dev libbsd-dev libfontconfig1-dev \
  libxkbcommon-x11-dev libwayland-dev libx11-dev libxcb1-dev libvulkan1 \
  zsh git openssh-client openssh-sftp-server x11-utils xdg-utils libglib2.0-bin \
  iproute2 iputils-ping traceroute lsof libnotify-bin netcat-openbsd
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

Use **Settings → Check for Updates** beside the installed version. Release builds also check once at startup in the normal profile. The check requests the [latest public release](https://github.com/2lineofcode/RaKit/releases/latest) without authentication. Startup failures are silent. Manual checks show the result.

A newer stable release shows a preview of the release notes. **View release** opens the full notes. **Download update** opens the matching Apple Silicon disk image or Linux x86-64 Debian package in your browser when available. Quit RaKit and install the package manually. If you installed from source, update the checkout and repeat `make install` to keep the same install location.

For maintainers, set the stable `MAJOR.MINOR.PATCH` version in [rakit-app](crates/rakit-app/Cargo.toml) and refresh the app entry in `Cargo.lock`. Pushing a `v*` tag skips formatting, Clippy and tests. The [release workflow](.github/workflows/check.yml) verifies that the tag matches the app version (for example `v0.1.0`), builds both packages and publishes a GitHub Release with generated notes. Keep the tagged source publicly accessible. macOS builds are ad hoc signed and lack notarization.

### Development checks

- GitHub Actions caches Cargo downloads and the compiled dependencies from `target/agent` separately for Linux and macOS. Only successful runs on the default branch save caches. Branch pushes and pull requests run all checks even when a cache is available.
- `make help` lists platform targets. Both platforms run `make test` with temporary data and shell configuration directories. `make check` runs formatting checks and Clippy. `make test` runs workspace tests and, on Linux, installation and cleanup tests.
- For a focused test, use `scripts/cargo-agent test --locked -p rakit-app background::tests`. The wrapper serializes builds across worktrees and uses `target/agent`. Follow [AGENTS.md](AGENTS.md) for shared-machine builds.
- `make clean` removes build outputs and keeps the development profile.
- On Linux, when neither `DISPLAY` nor `WAYLAND_DISPLAY` is set, the watcher looks for an accessible X11 session. It prefers the only session with an active window. If the choice is ambiguous, select a desktop interactively or set `DISPLAY` explicitly, for example `DISPLAY=:10 make run-isolated`. Check [Linux support](docs/features.md#linux) for desktop integration limits.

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
