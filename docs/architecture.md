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

### Workspace and Settings

[Shortcut bindings](../crates/rakit-app/src/workspace/shortcuts.rs) apply the active page context. [Tab and split commands](../crates/rakit-app/src/workspace/tab_actions.rs) change the active pane. [Panel synchronization](../crates/rakit-app/src/workspace/panels.rs) follows that pane for Git, Explorer and file previews. [Notifications](../crates/rakit-app/src/workspace/notifications.rs) track command duration and agent events without including command text.

[Navigation](../crates/rakit-app/src/workspace/navigation.rs) tracks one active page. Each tool opens its own view and calls `switch_page` to clean up the previous page. Close events identify their source so a hidden view cannot dismiss another tool. [Rendering](../crates/rakit-app/src/workspace/render.rs) selects the view and routes window actions. [Session lifecycle](../crates/rakit-app/src/workspace/lifecycle.rs) owns pane creation, retirement and shutdown. [Persistence](../crates/rakit-app/src/workspace/persistence.rs) maps runtime pages to the saved layout. Docker reopens as Terminal, and the SSH anchor stays in memory.

[Workspace tabs](../crates/rakit-app/src/workspace/tabs.rs) keep the active tab selected by ID when reordering. The [strip](../crates/rakit-app/src/workspace/tabs/strip.rs) handles keyboard navigation and drag scrolling for both orientations. The [vertical rail](../crates/rakit-app/src/workspace/tabs/rail.rs), [tab items](../crates/rakit-app/src/workspace/tabs/item.rs), [rename dialog](../crates/rakit-app/src/workspace/tabs/rename.rs) and [menus](../crates/rakit-app/src/workspace/tabs/menu.rs) have separate views.

[Workspace panes](../crates/rakit-app/src/workspace/panes.rs) render the active layout or its drag preview. [Layout geometry](../crates/rakit-app/src/workspace/panes/layout.rs) determines directional focus and pane placement. [Drag handling](../crates/rakit-app/src/workspace/panes/drag.rs) commits or cancels placement. Terminal splits and [file docks](../crates/rakit-app/src/workspace/panes/docks.rs) share [divider handling](../crates/rakit-app/src/workspace/panes/split.rs).

The settings model delegates [parsing](../crates/rakit-core/src/settings/parse.rs), [staged writes](../crates/rakit-core/src/settings/persistence.rs) and [recovery and reset](../crates/rakit-core/src/settings/recovery.rs) to separate modules. See [profile data](data.md) for failure handling.

The [Settings catalog](../crates/rakit-app/src/settings/definitions.rs) supplies labels to [search](../crates/rakit-app/src/settings/search.rs) and the Command Palette. Network Tools also uses those entries to build its [tab contents](../crates/rakit-app/src/settings/pages.rs). [Settings controls](../crates/rakit-app/src/settings/controls.rs) bind preferences to shared UI controls. [Saving changes](../crates/rakit-app/src/settings/persistence.rs) and [agent hook setup](../crates/rakit-app/src/settings/hooks.rs) run separately from rendering. The [appearance drawers](../crates/rakit-app/src/settings/pickers.rs) share preview and cancellation logic. [Theme imports](../crates/rakit-app/src/settings/pickers/theme_files.rs) check the identity of the drawer before applying a result or reporting an error.

### SSH and Git

The [SSH workspace](../crates/rakit-app/src/workspace/ssh.rs) keeps the vault, SFTP and tunnel views alive across page changes. [Connection handling](../crates/rakit-app/src/workspace/ssh/connection.rs) owns the handoff to a terminal pane. The [host store](../crates/rakit-app/src/workspace/ssh/hosts.rs) coordinates background reads, imports and writes separately from the editor, grid and keyboard navigation. The [tunnel view](../crates/rakit-app/src/workspace/tunnels.rs) owns the [backend and polling tasks](../crates/rakit-app/src/workspace/tunnels/runtime.rs). [Tunnel actions](../crates/rakit-app/src/workspace/tunnels/actions.rs) share the same background execution path as editor saves.

[SSH host and target models](../crates/rakit-core/src/ssh.rs) validate endpoints. [Persistence](../crates/rakit-core/src/ssh/persistence.rs) handles SQLite transactions and host ordering. The [credential store](../crates/rakit-core/src/ssh/credentials.rs) binds passwords to profiles and endpoints. [Suggestions](../crates/rakit-core/src/ssh/suggestions.rs) track ignored login offers.

[SFTP](../crates/rakit-app/src/workspace/sftp.rs) owns the service and both panels. [Directory reads](../crates/rakit-app/src/workspace/sftp/directory.rs) check the panel epoch before updating its listing. [File actions](../crates/rakit-app/src/workspace/sftp/actions.rs) handle confirmation and [transfers](../crates/rakit-app/src/workspace/sftp/transfers.rs) handle staging, retries and queue updates. The [panel](../crates/rakit-app/src/workspace/sftp/panel.rs) renders the visible selection and routes keyboard and drag events.

The [Git panel](../crates/rakit-app/src/git.rs) owns session state and the active repository. [Requests](../crates/rakit-app/src/git/requests.rs) coordinate reads and writes for [queries](../crates/rakit-app/src/git/queries.rs), [actions](../crates/rakit-app/src/git/actions.rs) and [commits](../crates/rakit-app/src/git/commit.rs). The [dialog](../crates/rakit-app/src/git/view.rs) assembles the toolbar, sidebar, changes, diff editor, worktree controls and action dialogs.

The [conflict resolver](../crates/rakit-app/src/git/conflict_view.rs) owns drafts and delegates editing, keyboard handling, resolution actions and pane layout to its submodules. [History](../crates/rakit-app/src/git/history_view.rs) separates commit graph rendering, branch and pull request lists, revision details, changed files and menus. The [side-by-side diff](../crates/rakit-app/src/git/diff_view.rs) owns the document and navigation. Its submodules handle syntax highlighting, hunk actions, line rendering and layout.

[Commit action tests](../crates/rakit-terminal/src/git/tests/commit_actions/mod.rs) share a temporary Git repository fixture. Each scenario creates its own checkout. The suites exercise the repository API and the local action script, including conflicts, cancellation and stash recovery.

The [local Git conflict backend](../crates/rakit-terminal/src/git/conflict.rs) loads index stages and records repository and working file state. [Merge reconstruction](../crates/rakit-terminal/src/git/conflict/merge.rs) uses Git's built-in merge-file. [Resolution writes](../crates/rakit-terminal/src/git/conflict/write.rs) recheck the snapshot before saving or staging. [Working file access](../crates/rakit-terminal/src/git/conflict/worktree.rs) walks directories without following links and replaces files atomically.

### Notes and file preview

The terminal [Explorer](../crates/rakit-app/src/explorer.rs) separates [root changes](../crates/rakit-app/src/explorer/roots.rs), [folder listings](../crates/rakit-app/src/explorer/listings.rs), [navigation](../crates/rakit-app/src/explorer/navigation.rs) and [search](../crates/rakit-app/src/explorer/search.rs). The [tree](../crates/rakit-app/src/explorer/view/tree.rs) and [keyboard navigation](../crates/rakit-app/src/explorer/view/keyboard.rs) share entry filtering and directory ordering. A directory change invalidates pending results from the old root. A dropped-file upload has its own cancellation flag so it can finish in the original destination.

[Notes](../crates/rakit-app/src/notes.rs) keeps the active note and recent editor sessions. [Persistence](../crates/rakit-app/src/notes/persistence.rs) serializes pending Markdown writes before folder operations. The [editor](../crates/rakit-app/src/notes/editor.rs) owns the document and selection. The [document](../crates/rakit-app/src/notes/document.rs) exposes preview lines and widgets. Its [parser](../crates/rakit-app/src/notes/document/parse.rs) records Markdown source ranges, while line edits and formatting commands produce replacements for the editor. Keyboard, pointer and input method handlers share its [editing path](../crates/rakit-app/src/notes/editor/editing.rs). The [note tree](../crates/rakit-app/src/notes/explorer.rs) keeps selection and expansion state across rescans.

[File Preview](../crates/rakit-app/src/preview.rs) owns the tabs in one pane. [Tab changes](../crates/rakit-app/src/preview/tabs.rs) preserve drafts. [Loading](../crates/rakit-app/src/preview/loading.rs) checks the request number before applying a read. [Saving](../crates/rakit-app/src/preview/saving.rs) checks the original contents and keeps newer edits when an earlier save completes.

### Network Tools, System Monitor and menu bar

[Ping](../crates/rakit-app/src/network/ping.rs) owns polling and host actions. Its drawer, chart, notifications and page rendering live in separate modules. Ping and [Traceroute](../crates/rakit-app/src/network/traceroute.rs) share [local timestamp formatting](../crates/rakit-app/src/network/formatting.rs). Traceroute keeps history I/O separate from [report formatting](../crates/rakit-app/src/network/traceroute/report.rs) and row rendering.

The [process table](../crates/rakit-app/src/system_monitor/table.rs) gives its header and virtualized rows the same column layout. [Process details](../crates/rakit-app/src/system_monitor/details.rs) owns process actions and confirmation state. The [macOS popup](../crates/rakit-app/src/menu_bar/popup.rs) owns samples, section requests and window dismissal. Its child modules render metrics, expandable sections and the popup layout.

### Database

The [connection wizard](../crates/rakit-app/src/database/wizard.rs) owns transitions between [driver selection](../crates/rakit-app/src/database/wizard/driver.rs), [setup](../crates/rakit-app/src/database/wizard/setup.rs) and [review](../crates/rakit-app/src/database/wizard/review.rs). [SQLite file handling](../crates/rakit-app/src/database/wizard/sqlite_file.rs) and [PostgreSQL connection tasks](../crates/rakit-app/src/database/wizard/server/connection.rs) perform file and server work off the UI thread.

The [Database view](../crates/rakit-app/src/database.rs) owns profiles, tabs and saved workspace state. [Connections](../crates/rakit-app/src/database/connections.rs) manage profiles and switching. The [catalog](../crates/rakit-app/src/database/catalog.rs) handles authentication and metadata refresh. [Commands](../crates/rakit-app/src/database/commands.rs) route user actions to [tab operations](../crates/rakit-app/src/database/tabs/lifecycle.rs) and other handlers. The [page layout](../crates/rakit-app/src/database/render.rs) renders the current state.

The [ER diagram](../crates/rakit-app/src/database/diagram.rs) owns canvas state and saved positions. Loading, card rendering, toolbar actions and the minimap are separate from layout and SVG export. [Schema forms](../crates/rakit-app/src/database/schema/forms.rs) collect input, [request construction](../crates/rakit-app/src/database/schema/request.rs) maps it to a change, and [submission](../crates/rakit-app/src/database/schema/submit.rs) handles previews, writes and refreshes.

The [grid renderer](../crates/rakit-app/src/database/grid.rs) coordinates scrolling across the [header](../crates/rakit-app/src/database/grid/header.rs) and [virtualized rows](../crates/rakit-app/src/database/grid/rows.rs). [Keyboard navigation](../crates/rakit-app/src/database/grid/navigation.rs) follows visible row order.

The [result grid](../crates/rakit-app/src/database/result.rs) stores per-tab state and caches visible rows. [Browsing](../crates/rakit-app/src/database/result/browse.rs) uses server pages or [local filtering and ordering](../crates/rakit-app/src/database/result/order.rs). The toolbar and status bar read the same grid view.

[SQLite](../crates/rakit-core/src/database/sqlite.rs) defines the row and page types used by both database engines. Its connection, catalog, [table browsing](../crates/rakit-core/src/database/sqlite/browse.rs) and [statement execution](../crates/rakit-core/src/database/sqlite/query.rs) modules separate file access, metadata, paging and authorization.

[PostgreSQL queries](../crates/rakit-core/src/database/postgres/query.rs) separate parsing, result projection, paging, reads and error reporting. [Schema changes](../crates/rakit-core/src/database/postgres/query/ddl.rs) use the same [SQL builder](../crates/rakit-core/src/database/postgres/query/ddl/statements.rs) for preview and execution. Applying a preview checks the schema revision and statements again before writing.

[PostgreSQL grid edits](../crates/rakit-core/src/database/postgres/edit.rs) own the transaction and check table identity and schema revision under lock. [Access checks](../crates/rakit-core/src/database/postgres/edit/access.rs) determine allowed operations. [Validation](../crates/rakit-core/src/database/postgres/edit/validation.rs) checks inputs and row identity before [writes](../crates/rakit-core/src/database/postgres/edit/write.rs) bind values and verify affected row counts.

Both drivers use a [page request](../crates/rakit-core/src/database.rs) captured from the [grid](../crates/rakit-app/src/database/result.rs) for table and projected query reads. [Table loading](../crates/rakit-app/src/database/loading.rs) reads SQLite on the background executor and PostgreSQL on Tokio. Both paths check the tab ID and load generation before applying results. An empty page at a nonzero offset clears row selection and cell focus before retrying at offset zero.

[Query tabs](../crates/rakit-app/src/database/query.rs) keep editor state and results. [Connection switching](../crates/rakit-app/src/database/query/connection.rs) preserves per-connection drafts. [Execution](../crates/rakit-app/src/database/query/execution.rs) runs statements, handles cancellation and checks that a result still belongs to the active run. [Pagination](../crates/rakit-app/src/database/query/pagination.rs) keeps the generated table query in sync with the grid.

[Query files](../crates/rakit-app/src/database/files.rs) attach documents to query tabs. [Drafts](../crates/rakit-app/src/database/files/drafts.rs) coordinate autosave, tab closure and quit so a pending write can finish before a tab disappears. [Storage](../crates/rakit-app/src/database/files/storage.rs) applies file snapshots, while [restore](../crates/rakit-app/src/database/files/restore.rs) reopens saved tabs. Explorer commands and file forms share that storage path.

[Dialogs](../crates/rakit-app/src/database/dialog.rs) coordinate submission, cancellation and focus. [Connection prompts](../crates/rakit-app/src/database/dialog/connection.rs), [write confirmations](../crates/rakit-app/src/database/dialog/confirmation.rs), [row and cell editing](../crates/rakit-app/src/database/dialog/rows.rs) and [filters and exports](../crates/rakit-app/src/database/dialog/results.rs) share a [dialog frame](../crates/rakit-app/src/database/dialog/render.rs).

[Explorer](../crates/rakit-app/src/database/explorer.rs) keeps tree state and cached metadata. The profile, query file and relation branches register [visible rows](../crates/rakit-app/src/database/explorer/rows.rs) in display order so [keyboard navigation](../crates/rakit-app/src/database/explorer/navigation.rs) follows the filtered tree.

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

[Session startup](../crates/rakit-terminal/src/session.rs) connects the terminal handle to its [PTY worker](../crates/rakit-terminal/src/pty.rs). [Input](../crates/rakit-terminal/src/input.rs) prepares bytes for the worker. [Selection and search](../crates/rakit-terminal/src/selection.rs) operate on the grid. [Frame rendering](../crates/rakit-terminal/src/frame.rs), finished blocks and OSC color replies use the same [palette](../crates/rakit-terminal/src/colors.rs).

The [shell decoder](../crates/rakit-terminal/src/shell/decoder.rs) separates control frames from PTY output. [Frame handlers](../crates/rakit-terminal/src/shell/frames.rs) update the local and remote prompt state. [Remote tools](../crates/rakit-terminal/src/remote_tools.rs) share the pane's existing SSH connection through [one transport](../crates/rakit-terminal/src/remote_tools/transport.rs). Agent hooks separate [event mappings](../crates/rakit-terminal/src/agent/hooks/events.rs), [configuration merging](../crates/rakit-terminal/src/agent/hooks/config.rs) and [local file updates](../crates/rakit-terminal/src/agent/hooks/storage.rs). Generating hook text for a remote host performs no installation.

1. Each active session has a `rakit-pty` worker. It reads nonblocking PTY output in chunks of up to 8 KiB and feeds the parser under the grid lock. Releasing the lock between chunks lets the view take a snapshot.
2. The change channel holds one notification. Multiple changes can share a wake-up because the grid already contains the parsed output. Never discard PTY bytes to keep up with rendering.
3. The renderer takes a snapshot of the visible rows and releases the grid before shaping and painting text. Scrolling back should keep the reader's position as more output arrives.
4. The same worker drains ordered input and resumes partial writes at the first unsent byte. Input, resize and stop requests wake the poller. Callers must handle a full input queue.

### Input and history

The [pane](../crates/rakit-app/src/pane.rs) routes input according to the selected mode and shell state. RaKit uses the floating composer. Shell (PS1) uses the editor beside a recognized idle prompt and preserves the original grid. Shell (Raw) sends input directly to the PTY. Running interactive programs and alternate-screen applications receive terminal input. [Predictive echo](../crates/rakit-terminal/src/predict.rs) can temporarily underline pending characters after observing delayed echo. A mismatch or expiry resets the prediction.

[Pane lifecycle](../crates/rakit-app/src/pane/lifecycle.rs) creates the pane and replaces sessions. [Input](../crates/rakit-app/src/pane/input.rs) handles keyboard, mouse and IME events. [Rendering](../crates/rakit-app/src/pane/render.rs) paints the live grid and composes the pane. The [block list](../crates/rakit-app/src/pane/blocks.rs) keeps finished commands in virtual rows and delegates wrapping, scrolling, selection and menu actions to its submodules. [Pointer events](../crates/rakit-app/src/pane/select/pointer.rs) update [selection ranges](../crates/rakit-app/src/pane/select.rs) in source bytes. [Highlights](../crates/rakit-app/src/pane/blocks/highlights.rs) clip those ranges to screen rows. Copy joins soft wraps.

[History scope](../crates/rakit-app/src/pane/history/scope.rs) distinguishes the local shell from an SSH session. Panes connected to the same host share history for search. Inline hints can restrict entries to the originating pane. [Command history](../crates/rakit-core/src/history.rs) shares [agent recognition](../crates/rakit-core/src/agent.rs) with the terminal. The pane checks aliases and configured commands before recording a completed command or suggesting its successor.

The [Command Palette](../crates/rakit-app/src/palette.rs) sends a typed `Choice` to the [workspace](../crates/rakit-app/src/workspace/palette.rs). The [search catalog](../crates/rakit-app/src/palette/search.rs) keeps stable item keys for Recent. Preserve existing keys when renaming a command or changing its label.

The [vendored Alacritty grid](../vendor/alacritty_terminal/src/grid/mod.rs) keeps the newest 64 history rows as live cells and archives older rows in the same ring. Reflow, selection and search still operate on one grid. Scrollback and command blocks live in memory. Command history is stored separately.

| Resource | Limit |
| --- | --- |
| Panes | 4 per tab, 16 sessions across the workspace including those still retiring |
| Scrollback | 100–20,000 lines per pane, default 10,000 |
| Input | 64 queued messages per session, up to 64 KiB per raw send. A composer draft must be shorter than 64 KiB. |

[Terminal attachments](../crates/rakit-app/src/pane/attach.rs) share bounded file reads. [Agent detection](../crates/rakit-app/src/pane/attach/agent.rs) determines the destination. [Clipboard handling](../crates/rakit-app/src/pane/attach/clipboard.rs) and [SSH uploads](../crates/rakit-app/src/pane/attach/upload.rs) deliver the attachments.

### Terminal AI

The [pane](../crates/rakit-app/src/pane/ai.rs) owns AI state and cancels pending work when the shell scope changes. [Suggestions](../crates/rakit-app/src/pane/ai/hints.rs) and [manual questions](../crates/rakit-app/src/pane/ai/questions.rs) share a [request path](../crates/rakit-app/src/pane/ai/request.rs). The composer handles context review. [Answer cards](../crates/rakit-app/src/pane/ai/answer.rs) display responses separately from shell commands and command history.

### Agent Inbox

The [Inbox](../crates/rakit-app/src/workspace/inbox.rs) uses the Command Palette’s `agents:` mode. The workspace sends each composer the waiting count, or no value when the session list is empty. A composer click anchors the same palette above the button. Keyboard shortcuts keep the centered layout. The workspace observes each pane’s detected agent and hook status and refreshes the open palette when either changes. **Active** means there is no current hook status. **Done**, **Failed** and **Cancelled** describe individual turns. The list puts waiting agents first and drops entries on process exit or pane closure. Selection rechecks the target before focusing it. The Inbox keeps no history and launches no Git jobs.

The [workspace](../crates/rakit-app/src/workspace/external.rs) starts an optional [external listener](../crates/rakit-terminal/src/agent/external.rs) even when the Inbox is closed. The worker publishes the latest bounded snapshot with cumulative event counters. The Inbox combines these sessions with pane observations. For isolated profiles the listener publishes development hook templates alongside a profile-local socket. [scripts/dev-agent](../scripts/dev-agent) uses them in per-launch CLI directories. Disabling tracking clears the external rows immediately. A restart waits for the previous worker to remove its socket. See [external sessions](data.md#external-agent-sessions) for the wire format and privacy boundary.

## Docker CLI

The [Docker page lifecycle](../crates/rakit-app/src/docker/lifecycle.rs) stops reads and log following when hidden. Closing the page or switching contexts also cancels actions and image pulls. [Refresh and sampling](../crates/rakit-app/src/docker/refresh.rs) track reads separately from [actions](../crates/rakit-app/src/docker/actions.rs) and [pulls](../crates/rakit-app/src/docker/pull.rs) so late results cannot update a different context. [Container details](../crates/rakit-app/src/docker/detail/container.rs) can open over a [Compose project](../crates/rakit-app/src/docker/detail/project.rs). Closing or replacing the container, leaving Docker or losing the list cancels pending detail and Inspect reads and clears reveal state. Hiding a window stops reads but keeps the open page. A refresh timeout can retain the last list.

The [Docker service](../crates/rakit-core/src/docker.rs) searches absolute directories in `PATH`, then common installation paths, then `~/.docker/bin`, `~/.orbstack/bin` and `~/.kiri/bin`. Each operation launches the CLI with separate arguments. Container lists omit sensitive configuration. Opening a container reads its environment, entrypoint and command separately. Full Inspect output passes through redaction in core before reaching the view.

## Concurrency and shutdown

Keep the GPUI event loop free of blocking file access, database calls, DNS lookups and child waits. Use background tasks or dedicated workers for blocking services. PostgreSQL, AI and [GitHub update checks](../crates/rakit-app/src/workspace/updates.rs) share one [Tokio runtime](../crates/rakit-app/src/runtime.rs) with a single worker thread. The application initializes it on first use. [Shared AI configuration](../crates/rakit-app/src/ai.rs) builds HTTP or Codex providers and appends user instructions for Terminal, Notes, SQL and Git. Terminal-specific feature checks and the development environment fallback stay in the pane. Pass the executable and arguments separately and validate working directories, paths and sizes at service boundaries.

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
