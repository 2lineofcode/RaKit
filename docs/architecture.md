# Architecture

RaKit is a native Rust desktop application for macOS and Linux. The GPUI workspace calls Rust services in the same process. Shells, OpenSSH, Git and other tools run as child processes. The UI needs neither a web view nor a separate backend server.

## Workspace boundaries

| Crate | Responsibilities | Workspace dependencies |
| --- | --- | --- |
| [rakit-core](../crates/rakit-core/src/lib.rs) | Profile paths and safeguards, settings, localization, themes, shortcuts, layout, command history, saved commands, SSH hosts, Notes, Database and the Docker CLI service | None |
| [rakit-terminal](../crates/rakit-terminal/src/lib.rs) | PTY sessions, terminal grid, shell integration, completion, SSH terminal, agents, AI, Explorer and Git | core |
| [rakit-ssh](../crates/rakit-ssh/src/lib.rs) | SFTP and port forwarding | core, terminal |
| [rakit-network](../crates/rakit-network/src/lib.rs) | Network Tools, process and hardware monitoring, dashboard samples | core |
| [rakit-platform](../crates/rakit-platform/src/lib.rs) | AppKit menu bar status item and its context menu | None |
| [rakit-app](../crates/rakit-app/src/main.rs) | Startup, workspace, GPUI views, rendering, commands, credential files and desktop integration | All of the above, with platform on macOS only |

Only `rakit-app` may depend on GPUI or GPUI Kit. It coordinates features and converts service results into view state. For example, the SSH host vault lives in core, the interactive session runs in terminal, and file transfers run in ssh.

## Startup and persistence

[main.rs](../crates/rakit-app/src/main.rs) checks for OpenSSH askpass helper mode before starting GPUI. In a regular launch it resolves `DataDir`, attempts to unlock writes, recovers settings and reads preferences and keybindings before the event loop. Background work loads history, the window frame, saved hosts and view state. Credential migration runs only for a writable normal profile.

The workspace owns tabs, split trees, focus and pane entities. Session handles outlive individual renders. [LayoutStore](../crates/rakit-app/src/store.rs) runs a dedicated `rakit-layout` writer. A newer pending layout or view snapshot replaces the previous one. History additions and removals are separate operations. The writer makes a final pass when its wake channel closes.

See [Data and profiles](data.md) for the first-write backup, storage formats, credential risks and restore rules.

## Terminal data path

```text
keyboard or composer → bounded input queue → session worker ↔ PTY ↔ shell or ssh
                                                  ↓
                                           parser and grid
                                                  ↓
                                       coalesced change signal
                                                  ↓
                                     visible rows → GPUI canvas
```

1. Each active session has a `rakit-pty` worker. It reads nonblocking PTY output in chunks of up to 8 KiB and feeds the parser under the grid lock. Releasing the lock between chunks lets the view take a snapshot.
2. The change channel holds one notification. Multiple changes can share a wake-up because the grid already contains the parsed output. Never discard PTY bytes to keep up with rendering.
3. The renderer takes a snapshot of the visible rows and releases the grid before shaping and painting text. Scrolling back should keep the reader's position as more output arrives.
4. The same worker drains ordered input and resumes partial writes at the first unsent byte. Input, resize and stop requests wake the poller. Callers must handle a full input queue.

### Input and history

The [pane](../crates/rakit-app/src/pane.rs) routes input according to the selected mode and shell state. RaKit uses the floating composer. Shell (PS1) uses the editor beside a recognized idle prompt and preserves the original grid. Shell (Raw) sends input directly to the PTY. Running interactive programs and alternate-screen applications receive terminal input. [Predictive echo](../crates/rakit-terminal/src/predict.rs) can temporarily underline pending characters after observing delayed echo. A mismatch or expiry resets the prediction.

The [vendored Alacritty grid](../vendor/alacritty_terminal/src/grid/mod.rs) keeps the newest 64 history rows as live cells and archives older rows in the same ring. Reflow, selection and search still operate on one grid. Scrollback and command blocks live in memory. Command history is stored separately.

| Resource | Limit |
| --- | --- |
| Panes | 4 per tab, 16 sessions across the workspace including those still retiring |
| Scrollback | 100–20,000 lines per pane, default 10,000 |
| Input | 64 queued messages per session, up to 64 KiB per raw send. A composer draft must be shorter than 64 KiB. |

### Agent Dashboard

The [Agent Dashboard](../crates/rakit-app/src/workspace/dashboard.rs) shares detection with the agent bar and Agent Inbox. Each pane tracks the agent name, detection time, prompt revision, working directory, connection type and hook status. Elapsed time starts at detection. **Active** means the hook has yet to report a status. **Done**, **Failed** and **Cancelled** describe individual turns. The session total includes every detected agent, even after a turn ends. Entries disappear when detection ends or the pane closes. The dashboard keeps no history.

Opening the dashboard, changing the set of local directories or choosing **Refresh Git** starts a background task that resolves worktree roots and reads one summary per root. The project filter falls back to the working directory when the root is unavailable. Change counts cover the entire worktree. Line counts compare tracked files against HEAD and can be unavailable before the first commit. SSH sessions use only the summary already available in the pane. Closing the dashboard cancels Git reads and releases the elapsed-time timer and control subscriptions.

## Docker CLI

The [Docker service](../crates/rakit-core/src/docker.rs) searches absolute directories in `PATH`, then common installation paths, then `~/.docker/bin`, `~/.orbstack/bin` and `~/.kiri/bin`. Each operation launches the CLI with separate arguments. Container lists omit sensitive configuration. Opening a container reads its environment, entrypoint and command separately. Full Inspect output passes through redaction in core before reaching the view.

## Concurrency and shutdown

Keep the GPUI event loop free of blocking file access, database calls, DNS lookups and child waits. Use background tasks or dedicated workers for blocking services. Async clients such as PostgreSQL use Tokio. Pass the executable and arguments separately and validate working directories, paths and sizes at service boundaries.

Each child, thread and session needs one owner and a cleanup path for cancellation, failure, close and quit. The workspace tracks active and retiring sessions. [Child cleanup](../crates/rakit-terminal/src/child.rs) handles session descendants as well as the immediate PTY child. Check request identity and the destination view before applying late results. Keep queues bounded and avoid logging terminal output, credentials, authentication responses or agent prompts.

## Desktop integration

| Platform | Quake and shortcuts | Menu and monitoring |
| --- | --- | --- |
| macOS | [Quake](../crates/rakit-app/src/quake.rs) temporarily presents the main window as a non-activating panel. Global shortcuts use `global-hotkey`. Check IME and focus when changing this path. | AppKit owns the status item. The GPUI popup uses snapshots from `rakit-network`. |
| Linux, X11 | [Linux desktop integration](../crates/rakit-app/src/quake_linux.rs) uses global hotkey grabs and `x11rb` for window geometry and visibility. | A `ksni` StatusNotifierItem supplies a tray menu and sampled metrics where the desktop supports it. |
| Linux, Wayland | The [Global Shortcuts portal](../crates/rakit-app/src/quake_portal.rs) can decline registration or be unavailable. RaKit requests activation and resizing, restores the previous size and minimizes on dismissal. The compositor controls placement. | Uses the same Linux tray implementation. |

These are implementation paths. See [feature status](features.md) for validation coverage.

## Toolchain

[rust-toolchain.toml](../rust-toolchain.toml) pins Rust 1.100.0. The [app manifest](../crates/rakit-app/Cargo.toml) pins GPUI and GPUI Platform 0.3.0 and GPUI Kit and GPUI Component 1.1.0. Upgrade them together. Runtime shader compilation avoids a separate Xcode Metal Toolchain requirement. Linux enables both X11 and Wayland. The [workspace manifest](../Cargo.toml) patches Alacritty Terminal and AccessKit for macOS from local sources.
