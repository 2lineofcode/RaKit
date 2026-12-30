# Feature inventory

A feature earns ✅ when it has tests, works through its normal entry point in the app, and has documented limits. 🟨 means partial implementation or incomplete validation. ⬜ means unavailable. Test counts below describe past runs. Unless a section says otherwise, validation refers to macOS.

## Confirmation dialogs

On macOS, Docker removal and confirmed stop or restart actions, Explorer deletion, Local Ports termination, discarding file edits or conflict resolutions, and closing busy terminal sessions use a native destructive action button. Only explicit confirmation proceeds. Docker keeps the context and Compose paths visible. Start, Run and Pull keep their ordinary confirmation style when prompted. Visual validation in the running app remains open.

## Docker Manager

Open **Docker** from the application menu, Command Palette or Alt+5 (⌥5 on macOS). Automated tests cover these workflows. Visual checks and clicks in the running app remain open.

| Page | Behavior and limits | Status |
| --- | --- | --- |
| Dashboard | Shows daemon status, server and CLI versions, context, running, paused and stopped counts, aggregate container CPU as a percentage of host capacity, container memory and host CPU and memory. Collapsible groups appear in descending memory order. Click a status to filter. The expanded sidebar includes a collapsible daemon summary. Resource counts load on first open. | 🟨 |
| Containers | Uses the same tree controls as Compose for standalone containers. If all belong to projects, follow the link to Compose. Search, filter or sort by the available columns. Rows show name, image without digest, published ports, status, uptime, CPU and memory. Click for details or use Restart, Start/Stop/Resume and the ⋯ menu. | 🟨 |
| Compose | Groups containers by project labels. Projects start collapsed on Dashboard and Compose. Expand projects, search by project or service and filter by All/Running/Stopped. Rows show status, ports and memory. Project actions include Start, Stop, Restart, Project logs and Copy directory. Lifecycle commands affect all services and require confirmation and verified directory, Compose and environment files. No up, down or build. Container rows also offer Details, Logs, Shell, Inspect, Pause, Remove and Copy ID. | 🟨 |
| Sidebar | Toggle icon mode with the header button or ⌘B (`docker:sidebar`). This choice lasts for the session. Reduce Motion disables transitions (D60). | 🟨 |
| Project details | Click a project for breadcrumbs, status, service count, networks, age, files and lifecycle actions. **Structure** draws dependencies from prerequisites on the left to dependents, with hover highlighting, service search and clickable cards. **Services** filters containers by state. **Compose file** shows read-only YAML with service navigation on local daemons (512 KiB maximum). **Logs** combines up to eight containers. | 🟨 |
| Container details | Start, stop, restart, pause/resume, open Terminal or Inspect, or remove a stopped container. **Overview** shows usage, timestamps, exit code, ports, networks, mounts, working directory and user. Opening details loads command and environment values into memory. Click to reveal or use **Copy all** while hidden (D59). Closing details, switching containers, leaving Docker or losing the container list on refresh clears those values and resets visibility. Minimizing the window or a timeout that retains the last list preserves the open page. Navigating away cancels pending Inspect results. Logs has its own tab. Terminal opens a terminal tab. No file browser or environment editing. | 🟨 |
| Logs | Live streams show line numbers for one container or chronological entries with times and colored service names for multiple containers. Separate search preserves the list filter. Filter by stdout/stderr or severity from `level`, `severity` or uppercase words like ERROR. Toggle Follow, Wrap (initially on), Time, order and Freeze. Click and Shift-click to select and copy. Memory only, up to 5,000 lines or 4 MiB and 8 KiB per line. | 🟨 |
| Images | Unused images come first. Expand repositories to see tags, users, sizes and age. The page shows total size. Selection replaces All/In use/Unused filters with bulk actions. Delete only unused images without force. Rows offer Remove, Pull again and Run (confirmed detached launch without custom options, D58). **Pull image** accepts a reference and shows progress and Cancel. | 🟨 |
| Volumes and Networks | Unused resources come first, with built-in networks after removable ones. Rows show driver, attached containers, age and volume size or network subnet. Single and bulk deletion recheck usage. Built-in networks cannot be selected or deleted. Volume sizes come from `docker system df` once per visit and again when new volumes appear. | 🟨 |

- Finder launches also look for Kiri’s CLI at `~/.kiri/bin/docker`. RaKit hides Kiri’s internal builder (`dev.kiri.builder=1`), state volume and image.
- RaKit passes separate arguments and the selected `--context` without changing Docker’s global context. Each mutation rechecks the endpoint and rejects changes if it moved.
- Endpoints outside `unix://` and `npipe://` display **Remote daemon**, require confirmation for mutations and pulls, and disable port links. Local links require TCP published on localhost or all interfaces and exclude common non-web ports such as 22, 3306, 5432 and 6379.
- **Shell** launches `docker exec -it … sh` directly, preferring Bash when available, without host Zsh or shell integration. Background opacity applies immediately. Restoring the tab starts a regular local shell.
- **Inspect** masks environment values, command arguments, non-Compose/non-OCI labels, log and driver options, health check output, sensitive keys and URL credentials.
- Visible pages refresh five seconds after the last read completes. Minimizing stops reads and logs. Closing also cancels pulls and active CLI commands. The daemon may finish accepted work.
- Lists cap containers at 1,000 and images, volumes and networks at 2,000 each. Docker pages do not restore on restart. The `native-workspace-state.json` format is unchanged.

### Docker validation

On December 30, 2026, the Linux lifecycle test passed with disposable local Docker resources. Mock CLI tests covered workspace exit, daemon failure, stale Inspect results and the distinction between a hidden window and a closed page.

Linux checks on December 29, 2026 used Docker 29.10.2 and Compose 5.8.1.

- `scripts/cargo-agent test -p rakit-core docker::` used fixtures and a mock CLI for parsing, redaction, daemon outages, permission errors, malformed output, stopped containers, cancellation, context changes and log buffering.
- `scripts/cargo-agent test -p rakit-core docker:: -- --ignored` exercised a real daemon with temporary `rakit-test-<pid>` resources and cleanup. It requires a local `alpine:latest` image.
- `scripts/cargo-agent test -p rakit-app docker` covered GPUI integration with a mock CLI.
- Open checks include macOS, Docker Desktop, Podman, remote contexts, real daemon permission errors and successful registry pulls.

## Terminal UX and productivity

Shortcuts use macOS notation. On Linux, ⌘ means Super and ⌥ means Alt. Keyboard Shortcuts can rebind actions except the history panel’s internal filters.

| Feature | Usage and limits | Status |
| --- | --- | --- |
| History filters | In Ctrl+R combine ⌥D directory, ⌥P repository (local only), ⌥H host, ⌥S success/failure, ⌥T time range and ⌥O order (match, newest, most frequent, oldest). ⌥X or reopening clears filters. ⌘↵ blocks commands from other hosts. Counts and durations reflect recorded history. | 🟨 |
| Recent projects | The Command Palette (`projects:`) lists up to 50 local Git repositories. Open a new tab without executing anything, pin, remove from the list only, open a related workspace or Project Startup, or locate a moved folder. HOME does not group all descendants. SSH sessions are excluded. | 🟨 |
| Zen Mode | ⌘⌥Z or the palette hides tabs, rail, Explorer and title controls. **Exit Zen Mode**, panes, composer, Maximize Pane and fullscreen remain available. Opening Explorer or another page exits. Session only. | 🟨 |
| Floating terminal | ⌘⌥T or the palette opens, raises or minimizes one local shell in a separate window in the same process. Size, position and pin are remembered. macOS and X11 support always-on-top. Wayland controls placement and disallows pinning. Closing ends the shell after confirmation if busy. Excluded from tab layouts. No Explorer, Git panel, palette, splits or file preview. | 🟨 |
| Synchronized scrolling | ⌘⌥L, pane header or palette links scroll direction and distance across participating panes in one tab without sending shell input. Shorter histories stop at their boundaries. Alternate screens and mouse capture suspend synchronization. Session only. | 🟨 |
| Rerun command | Use the block menu or header at an idle prompt. Drafts survive. Directory or connection changes and potentially destructive commands require confirmation. Detection is heuristic. CLI agent commands are excluded. | 🟨 |

Headless Linux GPUI tests used real shells and an isolated profile. Windowed checks, macOS, Wayland, X11 pinning, monitor changes, Quake interaction and release benchmarks remain open. Two earlier worktree tests failed because Git 2.34 lacked `git worktree list -z`. See the later compatibility check below.

## Project workflows and automation

On December 30, 2026, headless Linux GPUI tests verified that switching from Network Tools to Database ignores a late Network Tools close event, toggling Notes returns to Terminal, and Settings search opens the matching Ping or Traceroute row. Windowed and macOS checks remain open.

On December 29, 2026, 545 workspace tests passed on Linux with an isolated profile. Two normally skipped tests passed separately (animation frame rendering and PostgreSQL 16.4 in a temporary container). Linux install and cleanup scripts passed.

- Headless GPUI covered tab reopening, task selection, the worktree dialog, simulated Agent Inbox navigation, canceling and confirming test SSH imports, wiki links, runbooks and SQLite EXPLAIN.
- Two shells opened in separate directories. Canceling broadcast wrote nothing. Confirmation wrote one marker per directory. Interactive prompts rejected broadcast.
- Local Ports found a child TCP listener, rejected stale identity and terminated the child with SIGTERM. PostgreSQL returned a live Seq Scan plan. Git created a separate checkout in a temporary repository.
- Isolated X11 checks in English with a dark theme at 1040 × 709 covered npm and Makefile cards, palette search, saving and reopening a two-pane workspace, empty Agent Inbox, worktree branch and CLI choices, canceled broadcast and Local Ports hover actions. No user processes were terminated.
- At 1040 × 709 and 765 × 524, Notes showed wiki links, backlinks and runbook actions. SQLite EXPLAIN showed `SCAN demo` and a Full scan warning. At the smaller size, Send to terminal filled the draft without executing it. Reopening restored both panes and drafts.
- At 765 × 524 in dark English and light Indonesian themes, SSH import and broadcast dialogs followed the theme. Wrapped text left hostname and proxyjump visible. A test alias imported successfully. Tab moved focus, Escape canceled broadcast without losing drafts and terminal and split hints showed Super.
- Wayland visuals, active CLI agents, animations, live SSH and tunnels, and AI provider delivery remain open.

| Feature | Usage and limits | Status |
| --- | --- | --- |
| Pane directories | Layouts restore existing local directories. SSH panes wait for Reconnect and reuse directories only on the same endpoint. | 🟨 |
| Reopen Closed Tab | ⌘⇧T or the palette restores splits and drafts with fresh processes. Up to 16 tabs stay in memory. | 🟨 |
| Project workspace | **Save Active Tab as Workspace…** saves one tab’s splits, directories, host references, active tunnels and connected database profiles under a unique name. Find it in the palette. Drafts matching regular Saved Commands restore without execution. | 🟨 |
| Project Startup | Prepare one local pane per service and enter regular Saved Commands without pressing Enter. Save the workspace and choose **Start project · workspace name** in the palette. A new tab waits about ten seconds for shells. Review pane numbers, directories and commands before confirming once. Cancel keeps drafts and the tab. Empty panes are skipped. Commands must fit one line and 1,023 bytes. Check each pane after partial delivery before retrying. Open the regular workspace to restore tunnels and databases without execution. | 🟨 |
| Project tasks | **Project tasks** in the Command Palette offers npm scripts and literal Makefile targets in the local directory (64 KiB per file, 128 tasks per source). Selection fills the composer. | 🟨 |
| Composer Git indicators | Local panes share a filesystem watcher per worktree. External edits and branch changes update the chips after a short delay. Counts stay visible during a refresh. The watcher skips common top-level output folders such as `target/` and `node_modules/` when Git confirms they are ignored. SSH and systems without filesystem notifications still refresh on prompts and Git actions. | 🟨 |
| Git worktree | Press W in local Git, name a new branch from HEAD and choose an agent CLI. RaKit creates a sibling `<repo>-<branch>`, opens a tab and verifies its directory before launching the agent. Closing the tab keeps the worktree. | 🟨 |
| Git conflict resolver | Select a file under **Conflicts** to compare Current, Incoming, optional Base and editable Result. Accept either side or both (Ctrl+Alt+1/2/3, macOS ⌥⌘1/2/3), reset with 0, navigate with Alt+Up/Down, undo, **Save Result** (Ctrl/Cmd+S) and **Mark as Resolved** (Ctrl/Cmd+Enter) to confirm staging. Commit and merge/rebase continuation remain manual. See [resolver limits](#git-conflict-resolver). | 🟨 |
| Worktree Manager | The local Git toolbar branch icon lists up to 500 branches, directories and states. Refresh from the dialog header. Open starts a terminal without an agent. Remove requires confirmation and keeps the branch. Main, active, locked, missing, bare and detached worktrees are protected, as are directories in use by panes or containing changes, untracked or ignored files. | 🟨 |
| [External agents](data.md#external-agent-sessions) | Enable tracking in Terminal → Agents, install updated local hooks and restart the agent. Search by source app and optionally receive notifications. Tracking and notifications default to off. | 🟨 |
| Agent Inbox | Toggle with ⌥A or open from the Command Palette. The RaKit composer opens the list above its Inbox button while sessions exist. The badge counts waiting sessions. The Inbox footer shows only Select and Open on one line and disappears when there are no results. Type after `agents:` to search by name, status or location. Waiting agents appear first. Select an entry to switch panes or focus a supported external application. | 🟨 |
| Broadcast | Choose **Broadcast draft to all panes in this tab** and review command and targets. One send reaches visible splits in the active tab (1,023 bytes maximum). All shells must be ready without authentication prompts or competing drafts. Pane changes can interrupt delivery. | 🟨 |
| Local Ports | **Terminate** confirms before SIGTERM. System Monitor checks process identity and ownership. Processes can ignore the signal. | 🟨 |
| SSH import | Under Host choose **Import ~/.ssh/config**. Review aliases and option names. Import adds unsaved explicit names together, skipping patterns and Include. OpenSSH resolves addresses, users, ports and options at connection time. | 🟨 |
| EXPLAIN | SQLite and PostgreSQL editors show plans without ANALYZE, flag full scans and offer SQL AI review when enabled. | 🟨 |
| Wiki links | Type `[[` in Notes for suggestions. Links and **Backlinks** open related notes. Qualify duplicate titles with paths such as `[[/Team/Release]]`. | 🟨 |
| Runbook | In Live Preview or reading mode, **Send to terminal** fills an empty composer from a shell block. Select terminal blocks and review **Save commands as note…** before saving. Output is excluded. Check commands for secrets missed by pattern matching. | 🟨 |

### Agent Inbox validation

Isolated Linux GPUI tests cover the Inbox shortcut, Command Palette entry, absence from the workspace menu, simulated `codex` and `claude` CLIs in PTYs, waiting external sessions, source search and pane navigation. The composer test checks button visibility, the waiting count, click placement above the button and Escape dismissal. Selecting a stopped agent leaves focus unchanged.

Settings tests cover search and persistence. An isolated GPUI test launches simulated Claude Code and Codex through [scripts/dev-agent](../scripts/dev-agent), checks event delivery, arguments and working directories, then verifies temporary configuration and socket cleanup. Listener tests cover malformed messages, unrelated senders, stale sockets, shell hooks, session reset and cleanup.

A network-disabled Linux sandbox exercised the real listener with Claude Code 2.1.358 (`--init-only`) and Codex 0.180.0 (app-server). Both reported startup with the expected PID and working directory. A second offline run through `scripts/dev-agent` delivered both startup events to an isolated listener after the test account trusted the generated Codex hooks. Claude reported session end. Both disappeared after exit, including forced Codex termination. Amp callbacks were simulated. A disposable Xvfb display verified that the X11 activation request targeted a matching window and rejected a stale session.

Native macOS and Linux visual checks, desktop notification delivery, window manager behavior, live provider turns and approval prompts, the remaining providers, SSH and release `phys_footprint` measurements remain open.

### Git conflict resolver

RaKit reads Base, Current and Incoming from index stages with checkout filters and combines them using built-in `git merge-file`. External merge drivers are skipped. If the working file differs from Git’s merge result, Result starts from disk and **Start from versions** offers a fresh merge. During rebase, Current is the new base and Incoming is the replayed commit.

Before writing or staging, RaKit rechecks HEAD, operation state, index stages, file contents and permissions. Atomic writes preserve permissions and LF or CRLF endings and reject paths crossing symlinks. Unsaved drafts survive file and tab changes. Closing the dialog or quitting requires confirmation.

- Git tabs follow the app language. The editor keeps up to four context lines near the cursor as panel height permits.
- SSH panes show Conflicts without the local resolver.
- Line editing supports UTF-8 up to 512 KiB and 20,000 lines. For binary, oversized, modify/delete and add/delete cases, choose a version or delete the file (64 MiB maximum).
- Submodule, symlink and directory/file conflicts are unsupported.
- Forced exit loses in-memory drafts.
- Atomic replacement changes the inode, losing hard links and extended attributes. A small race remains between final validation and `rename`.
- If the result matches Current and nothing is staged, Commit stays disabled. Finish in the terminal.
- Wayland and macOS checks, including ⌥⌘ shortcuts, remain open.

December 29, 2026 tests on Linux with Git 2.34 used temporary repositories for merge, rebase, cherry-pick, revert, stash, multiple conflicts, binary files, modify/delete, add/add, Unicode, CRLF, external edits, symlinks and merge drivers. Headless GPUI covered sizes down to 640 × 420.

An isolated debug build on virtual X11 resolved and staged two text conflicts without committing. Checks also covered binary and modify/delete views, Compare mode, an 800 × 560 window and light and dark themes.

## Linux

🟨 **Experimental.** An isolated debug build on Ubuntu 22.04 x86_64 opened an X11 window, ran Zsh and quit normally. The Wayland backend compiled but has yet to run in a Wayland session.

### Desktop and terminal

- The window ID matches the desktop launcher. On X11, `xprop` confirmed the 64×64 RaKit icon and `WM_CLASS` during `make run`. Installation tests check the icon and `StartupWMClass`. The Wayland dock still needs a visual check.
- The local shell requires `/bin/zsh`. RaKit disables Powerlevel10k Instant Prompt so completion messages and the first prompt reach the terminal immediately. The theme still loads.
- Tabs start at the left edge of the window. The font picker lists installed fonts. If a preferred terminal font is missing, RaKit uses an available monospace font and keeps the saved preference.
- Super replaces Command. RaKit suppresses repeated Super shortcuts. The terminal also accepts Ctrl+Shift+C/V for copy and paste. X11 distinguishes left and right Alt for Meta. Wayland treats them alike. Database inputs use Ctrl+A, Ctrl+C and Ctrl+Enter. Query results use locale-aware ICU text sorting. Notes and SFTP context menus support keyboard navigation.
- Quake uses an X11 global hotkey and opens at the top center at the configured size. On Wayland, enable Quake manually and authorize the shortcut through the GlobalShortcuts portal if available. The compositor controls positioning and blur. RaKit reads GNOME animation preferences at startup.
- The system tray uses StatusNotifier over D-Bus. Its menu shows CPU, memory and network statistics. With the tray active, X11 supports hiding the taskbar entry and closing to the tray. On Wayland, RaKit requests minimization. The tray icon and hotkey activation still need live testing.

### Monitoring and networking

- System Monitor reads CPU, RAM, swap, memory pressure (PSI), storage, network, process start times and bytes read and written. PSI measures stall time over the last ten seconds, with warning and critical thresholds of 1% and 10%. Process termination uses pidfds and is limited to the current user's processes.
- RaKit groups applications and takes icons from X11 windows that expose a PID and icon. Users can open an executable's location in the file manager. On glibc systems, RaKit can also return unused memory to the OS.
- Sensors depend on sysfs and, for NVIDIA, `nvidia-smi`. Missing readings stay blank. **CPU time share** measures each process's share of visible CPU time. **Est. CPU W** allocates CPU power by that share. This estimate is distinct from macOS Energy Impact.
- **Network Tools → Local Devices** shows IPv4 ARP and IPv6 neighbor entries from `iproute2`, including IP, MAC, interface and kernel state. Names come from `/etc/hosts` or cached reverse mDNS lookups via `resolvectl --network=no` for the first 256 entries. The visible tab refreshes every five seconds. Unrecorded devices are absent and stale entries do not prove reachability. **Local Ports** lists this computer's TCP and UDP sockets.
- Traceroute uses the system package or `~/.local/bin/traceroute`. Port Scan and IP Scanner are macOS-only.

### Packaging and validation

Linux targets include a development watcher, per-user installation and Debian packaging via `make bundle-linux`. Local tests cover PTYs, resize, child termination, Notes, Explorer, local SFTP, askpass, file preview, loopback Ping and Local Ports. Linux Git tests cover rebase, protection of conflicted indexes, HEAD markers and merge diffs on Git 2.34.1. Remote history tests use a local simulation. SFTP downloads that overwrite a local file on Linux check its contents at preview time and again before replacement. Live SSH on Linux remains unverified.

## Phase 0

The local terminal foundation includes a PTY, Zsh hooks and compact scrollback for 20,000 lines. Early checks covered Zsh input, Vim, less, htop, launching Claude Code, cleanup, dead keys, accents, reflow, selection and search. CJK input and formal benchmarks remain open.

A partial-write test pauses the PTY writer inside a multibyte UTF-8 character and checks that the resumed write produces the original byte sequence exactly once.

The [Linux pilot](benchmark.md) covers composer and TUI input, long output, scrolling, tabs, splits and cleanup. The PTY worker checks less often while idle. The decoder skips integration marker searches for chunks known to contain none. Scrollback reuses style lists when archiving rows and avoids a second reset when the new cell already has the right background.

## Phase 1 — Core terminal

| Feature | Status |
| --- | --- |
| Local interactive login Zsh, user `ZDOTDIR`, working directory and descendant cleanup | 🟨 |
| ANSI, true color, wide and combining characters, alternate screen and 100–20,000 scrollback lines | 🟨 |
| DSR, DA and OSC replies, bracketed paste, application keyboard modes and mouse tracking | 🟨 |
| Direct TUI input, IME and Option as Meta | 🟨 |
| Multiline composer, soft wrap, undo/redo, serialized submission and per-pane drafts | 🟨 |
| Command blocks with working directory, duration, exit status, copy, folding and sticky headers | 🟨 |
| Selection, copy, paste, Smart Select and links | 🟨 |
| Tabs and splits, up to 4 panes per tab and 16 overall, directional focus, maximize and close confirmation | 🟨 |
| Save and restore layouts | 🟨 |
| Default shortcuts, page contexts and `keybindings.json` | 🟨 |
| Light and dark themes, font, size and cursor | 🟨 |

Terminal, Notes, Database and System Monitor shortcuts follow the active page. Pages can reuse the same shortcut. Workspace shortcuts such as opening Settings and switching pages remain available across pages. The workspace menu and the tooltips for new tabs, Explorer, the workspace menu and pane maximization follow the current shortcut bindings.

## Phase 2 — Extended terminal

| Feature | Status |
| --- | --- |
| Shell (PS1) editor at the original prompt | 🟨 Linux GPUI tests cover ⌘Delete, forward deletion, selection, Shift+Enter, cut/paste, undo/redo, Ctrl+R and switching to interactive programs. macOS rendering, IME and live SSH remain open. |
| Shell (Raw) for shell plugins and key bindings | 🟨 Profile selection tested. Keystrokes go directly to the PTY. |
| SQLite history, prefix ↑/↓, Ctrl+R and autosuggestions | 🟨 |
| Static Fig completions, paths, Git, Makefiles, variables and aliases | 🟨 |
| Find, block filters, bookmarks and Command Timeline | 🟨 |
| Tab reordering, dragging panes between tabs, vertical tabs, pins and colors | 🟨 |
| Explorer, preview, editing and Global Search | 🟨 |
| Git Changes, History, Branches, Stashes, Pull Requests and commit actions | 🟨 |
| Saved Commands and templates | 🟨 |
| Command Palette and Recent | 🟨 |
| Quake global hotkey, animation, full screen and multiple displays | 🟨 |
| Long command and Codex notifications, agent images, agent bar, status, context sharing and custom agent commands | 🟨 |
| Terminal Background, opacity, blur, ligatures and thin strokes | 🟨 |
| Settings, 100 themes, theme import/export, English and Indonesian | 🟨 |

### Input and shell integration

Local Zsh sessions on Linux and macOS disable Powerlevel10k Instant Prompt so that it cannot buffer the first ready marker. The theme and user startup files still load. On Linux, RaKit links an existing `.zcompdump` from the effective absolute Zsh configuration directory into the temporary startup directory so Ubuntu's global `compinit` can validate and reuse it. Without a cache, normal initialization continues.

When the local `.zshrc` mentions `powerlevel10k`, `.p10k.zsh` or `p10k-instant-prompt`, RaKit temporarily sets `XDG_CACHE_HOME` to `$XDG_CACHE_HOME/rakit/p10k` (by default `~/.cache/rakit/p10k`) while loading that file. This keeps the Powerlevel10k state dump separate from other terminal applications. Other plugins loaded in the same file can also see the temporary cache path. RaKit links an existing default gitstatus cache into the new directory when possible and respects a custom `GITSTATUS_CACHE_DIR`. It restores `XDG_CACHE_HOME` afterward unless the startup file changed it. The first prompt may take longer while the theme builds its cache. SSH and prompt previews do not use this override.

When closing a local Zsh pane, the PTY worker gives an in-progress history read up to 250 ms to finish before hangup and the shell up to 250 ms to exit afterward. This reduces stale history locks when reopening panes quickly. The UI does not wait for the worker to join. RaKit never deletes a history lock.

The local shell sends completion names and aliases before reporting an idle prompt. The composer can accept a draft earlier, but submission waits for the shell's prompt marker. See the [macOS readiness measurements](benchmark.md#macos-local-terminal-readiness-30-december-2026) for the distinction between shell startup and the first completed command.

Linux tests cover local PTY startup and cleanup, prompt recovery after a simulated SSH session, literal shell arguments, remote path limits and agent hook edits in temporary directories. Remote tool tests use a local shell in place of an SSH server.

**Settings → Terminal → Input → Lazy load NVM** is on by default for new and restarted local Zsh sessions. It does not affect SSH, container shells, prompt previews or other terminals. RaKit recognizes a standalone `source`, `.` or `\.` command with a double-quoted `$NVM_DIR/nvm.sh` or `${NVM_DIR}/nvm.sh` path. The installer’s file check and an immediately following `nvm use --silent default` are supported. For example:

```zsh
export NVM_DIR="$HOME/.nvm"
[ -s "$NVM_DIR/nvm.sh" ] && \. "$NVM_DIR/nvm.sh"  # This loads nvm
```

Zsh sets `NVM_DIR` as usual, including custom absolute directories. A plain loader keeps the active Node version from that installation. An explicit default selection or no active NVM version uses the default alias. Supported defaults include `node`, numeric versions such as `22`, `v22.1` and `22.1.0`, and local LTS aliases such as `lts/*`. The newest installed matching release supplies Node.js, npm and scripts. The first `nvm` command loads NVM and receives its original arguments.

RaKit streams the modified startup file through a pipe without writing it to disk. Missing or unsupported defaults, unavailable versions, unrecognized loaders and files over 256 KiB fall back to normal initialization. This leaves project selection to NVM when no default or inherited version is available. Disable the switch for plugins that require NVM helper functions during startup or rely on the original source path.

When the installed Powerlevel10k NVM segment uses its cached Node version helper, RaKit reports the version from the selected NVM installation directory for that executable. This avoids hashing the Node binary on an empty theme cache. The original helper handles other executable paths and takes over after the first `nvm` invocation. This optimization depends on Powerlevel10k internals and the standard NVM version directory layout.

**Kubernetes context.** Local Powerlevel10k sessions defer the first `kubectl config view` when the theme shows `kubecontext` only for a list of commands in `POWERLEVEL9K_KUBECONTEXT_SHOW_ON_COMMAND`. RaKit supports literal command names separated by `|`. Always-visible segments, other patterns, unsupported theme versions and remote shells keep their existing behavior.

Shell (Raw) uses Powerlevel10k's own command detection. RaKit and Shell (PS1) match the first whitespace-delimited word of the draft, including executable paths. A private FIFO carries a one-byte request to Zsh without sending the draft. The composer shows the default context and namespace for the current prompt. Flags such as `--context` and `--namespace` may select a different target. Enter during lookup keeps the draft for review. Press Enter again once the result appears. After three seconds the composer allows submission even if the lookup is unavailable. The first match restores the theme's normal context rendering and configuration refresh on subsequent prompts.

**Settings → Terminal → Input** applies to new tabs and connections.

- **RaKit** (`rakit`, default) uses a floating composer and command blocks. On focus, an accent light travels around the border once in 700 ms unless Reduce Motion is on. The composer shrinks while a command runs, keeps the context row free of a terminal focus button and returns to full size when the command finishes.
- **Shell (PS1)** (`shell`) keeps the original prompt and output in the grid. At an integrated prompt, the editor appears at the cursor without the floating card. It shares composer selection, word and subword navigation, history, suggestions, completion, syntax colors, paired punctuation and submission rules. ⌘Delete deletes to the beginning of the line, Fn+⌘Delete to the end. Shift+Enter inserts a newline. When scrolled above the prompt, the first Enter brings the draft back into view without running it. Interactive programs, alternate screens and sessions without prompt markers receive PTY input.
- **Shell (Raw)** (`raw`) sends keystrokes straight to the PTY so shell widgets, bindings and completion can handle them. Output stays in the grid.

Ctrl+R and Ctrl+Space respect shortcut overrides. Option+. retrieves the last argument with Option as Meta enabled. Smart Select works in the composer and block output. Home/End move to draft boundaries. Shift+End, Cmd+Shift+→, Ctrl+E, Cmd+Backspace and Cmd+Delete use logical line boundaries. Ctrl+U and Ctrl+K cut logical line text for Ctrl+Y. Inline suggestions can span lines and wrap from the left as the composer grows. Wrap width and SSH history suggestions still need live checks.

History combines RaKit entries with the tail of the local `HISTFILE` in memory. RaKit filters recognized agent launches and common credential patterns from command history and suggestions. See [history privacy](data.md#command-history-privacy) for limits. Ctrl+R uses fuzzy search and shows directory, duration and exit code when available. Completion pauses for heredoc delimiters and bodies. Command substitution, backticks and process substitution use the innermost command context. Local `ssh` completions use saved hosts, `~/.ssh/config` and `known_hosts`. SSH completion reads Makefile targets and Git aliases on the server.

After a ready local shell exits, cleanup runs and the pane starts a new PTY. The pane retains its draft and blocks. Output without a final prompt stays in memory with an Unknown status.

### Output, tabs and navigation

- Virtualized block rows account for dividers and headers. Turning off **Show sticky command headers** disables the per-pane action in the menu and its Ctrl+S shortcut. Pressing the shortcut while disabled leaves the pane preference unchanged. Long logical lines wrap to pane width within the block retention limit. Running commands use the terminal grid. Find counts live grid matches and navigates to the visual line containing each result. Selection and copying stay within the originating pane. Click or use the context menu to open plain HTTP(S) and OSC 8 links.
- The Explorer sidebar includes Command Timeline with search, status filters and jumps to blocks. Ctrl+3 opened it in a native window.
- Tabs support keyboard focus and reordering. A full-size preview follows the pointer during a drag, a line marks the destination and the strip scrolls at the edges. Escape cancels. Previews and drafts follow their pane. Closing a pane, tab, window or the app asks for confirmation when file drafts exist.
- The Command Palette uses Skim scoring for fuzzy fallback. Choosing **Terminal** from the SSH page returns to the underlying terminal without switching tabs. Palette actions for new tabs, splits, maximizing or closing a pane, synchronized scrolling and Zen Mode return to Terminal before acting. The palette lists the same Network Tools as the current platform, including **Local Devices** on Linux. SSH lists saved endpoints and supports connection and Recent. Notes opens notes and Database opens connection profiles. Writable profiles also offer New SSH host and New note. Terminal lists New Tab, Split Right, Split Down, Maximize Pane and Close Pane with shortcuts. A single empty pane has clickable split hints at the top right. The Terminal group and split hints still need native window checks.

### Explorer and file preview

- A headless Linux test switches from a local folder to an SSH pane without a tools channel and back to another local folder. Pending search and listing results from the first folder are discarded. The upload cancellation flag stays clear.

- A headless test opens a local file, edits the draft, changes the file on disk and attempts to save. The editor keeps the draft and reports the conflict. The external change stays on disk.
- Enter previews the selected ⌘F result. Dropping Finder files onto a folder copies them there.
- A terminal supports up to 16 preview panes with multiple tabs each. Click a tab to switch or drag to reorder without changing the active file. A dot marks drafts and × closes a tab. The open files menu helps in narrow panes. Unchanged content preserves cursor position and undo history. Saves run per file. A saving tab cannot close or move to another pane until the save finishes. Local pane and tab layouts return after restart.
- Drag the left header handle to move a whole pane with its tabs. Target pane edges split that pane, while outer edges split the whole workspace. A highlight shows the destination. Escape cancels. Drag one tab to an edge to split or to another preview's center or tab strip to merge. Drag dividers to resize and double-click a header to maximize or restore.
- Source mode folds brace blocks with Cmd+Option+[ and Cmd+Option+]. Local and SSH image previews show pixel dimensions, Fit and 100%, including BMP and ICO. Syntax colors follow the theme. Markdown displays Mermaid and LaTeX as text (D33).

### Git

GPUI tests cover copying the full commit hash from its eight-character label, revealing diff context, staging a single hunk and preserving a conflict draft when the file changes externally.

- The compact toolbar has one History search box for message, author, hash (at least four characters) and filename. Pull Requests has a status dropdown and a full empty view. Changes defaults to a tree. New files show line numbers.
- Changes shows side-by-side diffs in the terminal font with syntax colors. Each side contains only its own lines. Curves between the number columns connect changes and taper to insertion or deletion points. Colors distinguish edits, additions and deletions, with changed words highlighted. Click a collapsed context bar to expand unchanged lines, including the tail after the last hunk.
- Modified files offer **Stage hunk** under Unstaged and **Unstage hunk** under Staged. Both update only the index and reject a diff that changed after display. Stage new, deleted and renamed files as whole files.
- The header shows line counts, change position and previous/next arrows. Click the right edge markers to jump. Both sides scroll horizontally together with fixed line numbers. The file list fits the window until manually resized. Double-click its divider to restore automatic width. Hover over a file or folder for its full path.
- Commit rows show a conventional commit type chip, author avatar and short date. Hover for the full title. Arrow keys switch tabs when the tab strip has focus. History, Branches and Stashes request another page near the end of the list. Commit and branch lists support multiple selection and keyboard navigation.
- Rebase Onto, Squash/Fixup and Compare call the Git backend. The commit menu copies full Git details or saves a patch. Mutations capture HEAD and refs before confirmation or form entry. Commit dialogs show the branch, hash and consequences. Squash and Edit Commit Message keep multiline drafts on failure. Stash and continue accepts an optional message and defaults to reapplying the stash.
- Git Changes can request an editable commit message from the selected AI provider. It sends names and statuses for up to 32 files, staged files first. The user initiates the commit.

### Settings, windows and agents

- Saving native preferences preserves unreadable, malformed and oversized override files. Isolated profile tests cover failed mixed saves and resets, including rollback after the shared file was replaced.

- New and reset profiles use dark mode with Catppuccin Macchiato. Light mode uses Alabaster. Terminal shortcut hints are visible by default. Defaults include a blue accent, bar cursor, 1.1 line height, thin strokes on HiDPI displays, 10,000 lines of scrollback and a 65% × 65% Quake window. Terminal Background defaults to Off with opacity set to 31%.
- Accent color controls appear only when the active theme is RaKit. This also applies to Settings search and the Command Palette.
- The folder button beside the version in the Settings sidebar opens the active profile directory in the file manager.

- **Settings → General → Language** applies the Indonesian dictionary to Terminal UI with English fallback. A visual review of every screen remains open.
- **General → Appearance** sets UI font size from 90% to 120% (`general.uiFontScale`). The **Code Editor** section above Notes sets the font size (10–24 px, default 13 px, `general.codeEditorFontSize`) for file preview, Compose YAML, SQL and Git conflict editors. The composer and grid use Terminal font size. Writable profiles save changes. Customize previews names, theme colors and 16 ANSI colors in Light/Dark slots before Apply. The picker shows the accent and two rows of eight ANSI colors. Community terminals keep source colors independently of UI contrast (D64). Palette resolution, export and grid selection have automated coverage. Option as Meta reads the modifier side from AppKit. Both customization and modifier handling need native window checks. The PS1 example reads a real prompt from a separate Zsh PTY with a timeout.
- The first window opens centered at 725 × 494 pt. The minimum window size is 640 × 420 pt. Restart restores normal window size, position and display from the active profile. **Show shortcut hints in empty terminals** controls the greeting, IT joke and hints in an empty, unsplit terminal (D71). **Don’t show again** turns this setting off and returns focus to the terminal. The upper-left greeting uses local time and the local username when available. Each pane picks a random IT joke when created and keeps it across redraws. The [offline collection](../crates/rakit-core/assets/it-jokes.json) pairs English (`en`) and Indonesian (`id`) text for each joke. Changing the interface language switches the text without drawing a new joke. Rebuild the app after editing the collection. Two dividers group the shortcuts into three pairs — Split Right and Split Down, Toggle Explorer and Ask AI (`??`), then Quake mode and Command Palette. All six hints are read-only. Quake mode shows no keycap when its global shortcut is unavailable. This screen still needs GUI verification.
- **Terminal Background** offers Custom Image, 35 ASCII animations (D47) and Off. Photos respect opacity even in empty panes. Adjust zoom from 10% to 300% and horizontal and vertical position. Saving fills exposed space with the terminal background color. The crop uses the pane aspect ratio when Settings opened. Resizing can crop the edges again. Legacy motif settings display ASCII Rosette.
- **Quake** uses Off, Slide, Fade or Genie for opening and closing. Reduce Motion disables transitions. On macOS the main window hides its controls and becomes a non-activating `GPUIPanel` over other Spaces and full-screen apps. Switching focus to another app dismisses it. Panel focus, IME, full-screen Spaces and multiple displays need macOS checks.
- Recognized CLI agents keep their own input and expose an agent bar with attachment, Explorer and Git actions. Local image attachments replace the clipboard and simulate Ctrl+V (D18). Code selections and Git review context can be pasted into the agent without submitting. Extra agent commands are recognized only in local sessions.
- Long commands and Codex events use GPUI system notifications. With the window active, Codex events in other tabs show a badge and toast. **Settings → Terminal → Agents** offers a copyable SSH relay configuration.

### Phase 1 and 2 validation on December 26, 2026

The locked workspace test run passed 460 tests. An isolated native window run exercised the main paths then present except Quake, notifications and agents. Each row still has unchecked behavior.

**Outstanding native window checks**

- IME including CJK, Option as Meta, Quake, notifications and agent workflows.
- Shell restart after `exit`, scrollback limits and reflow, the 16-pane limit, opening links, Smart Select and `keybindings.json` overrides.
- Fonts, size, cursor, opacity, blur, background photos, theme import/export, ligatures and thin strokes. Closing the theme drawer discards pending import results, including errors, even if another drawer opens.
- Path, variable and alias completion, prefix ↑, bookmarks, New file, image preview, Stashes, some Git actions, editing and deleting saved commands and Palette Recent.

**Known limits**

- Application keypad mode is unsupported. Bracketed paste strips embedded ESC characters.
- Paste and submit enforce the 64 KiB draft limit. Typing can exceed it.
- Missing local working directories fall back to the startup directory. Layout loading failures show a notification.
- Commands beginning with a space never enter history. Find and filters use Rust regex syntax.
- On macOS, local deletion checks file identity immediately before invoking `/usr/bin/trash`, without a staging directory.
- The Palette has no Retry. Recent identifies notes by path or title.
- Quake shares the main window. Notifications have no custom sound. Blur is an on/off setting.
- “lines”, “Version” and the Settings search placeholder still ignore language selection.

## Phase 3 — SSH

| Feature | Status |
| --- | --- |
| Host vault, password files, askpass and host ordering | 🟨 |
| SSH terminal, Bash/Zsh integration, manual SSH and reconnect | 🟨 |
| Remote history, completion, Explorer, Git, file uploads and agent images | 🟨 |
| Loopback port forwarding | 🟨 |
| Dual-pane SFTP, queue and remote-to-remote transfers | 🟨 |
| Offer to save a host or password after a manual login | 🟨 |

### Saved hosts and manual connections

Open SSH with ⌥3, the workspace menu or Command Palette. Host search includes explicit ports. **Open in SSH** from Network Tools fills the search for an existing address. Drag cards or press Alt+↑/↓ to reorder. Arrow keys move between cards and Home/End jump to the first or last host. The responsive grid creates cards only for needed rows. Drafts and Remove confirmations survive leaving the page. Focus returns to the last available control. Mixed local and SSH layouts restore tabs and splits.

- **Saved host.** Opening a vault card starts a dedicated SSH PTY. The connection screen shows PTY preparation, connection opening and elapsed time. With a saved password, RaKit prefers password and keyboard-interactive authentication and disables public key authentication for that launch. Terminal, SFTP and Port Forwarding share the profile's SSH password files (D34–D35). Re-enter older native Keychain passwords through Edit host.
- **Manual login.** In local Zsh, `ssh host` and recognized interactive options enter SSH in the same pane. RaKit checks configuration with `ssh -G` (five-second timeout), opens the connection and starts the remote shell. The screen reports observed stages and elapsed time. Authentication output and banners reveal the interactive terminal immediately. After `exit` or failed login the local prompt returns.
- **Plain OpenSSH.** Existing shell functions, `command ssh`, remote commands, tunnels, custom multiplexing and noninteractive sessions bypass the wrapper's integrated session. They do not gain RaKit remote tools by matching a saved host.

### Authentication and save offers

- Both integrated terminal paths use askpass for in-pane host key confirmation, passwords, passphrases and verification codes. Cancel or Escape aborts login. Answers remain in memory. Jump host questions can still appear in the terminal. Plain OpenSSH, SFTP and Port Forwarding do not use the pane dialog.
- For a typed command, a saved password requires an explicit matching username (`user@host` or `-l user`) and case-insensitive address match. An explicit vault port must match the resolved port. If the vault port is unset, the command must omit the port or specify 22. Other authentication methods can run first. RaKit scopes askpass to the SSH child of the pane shell, supplies the saved password once and forces `StrictHostKeyChecking=ask` when using it. There is no separate opt-out.
- After a **manual** integrated login reaches a Zsh or Bash 4.4+ prompt, RaKit checks the target once. **Save** opens a prefilled host form. A password entered in the dialog can populate the masked field for a new host or an existing matching username with no stored credential. Saving the form writes it to disk. Launching a vault card does not trigger the manual save offer.
- A read-only profile, ignored target or matching host with credentials suppresses the offer. **Don't ask for this host** keeps up to 200 entries in `ssh-ignored.json` in the profile root, evicting the oldest first. Remove an entry to restore offers.
- The manual wrapper skips the save target and saved password lookup for `-i`, `-J`, `-F`, `-o`, `-b`, `-c`, `-m` and `ssh://` destinations. Attached options such as `-p2222` bypass integration. Separate `-p 2222` is supported. A command can still receive pane dialogs even when it supplies no save target.

### Integrated tools and attachments

Both saved and manual connections use Zsh or Bash 4.4+ integration and the pane's private OpenSSH channel. Once ready, the default input mode provides the composer and command blocks. SQLite history separates sessions by reported shell, user and host. The tail of remote shell history is added in memory. Completion reads the remote shell catalog, paths and Git refs.

- The SSH composer rejects Bash lines above 1,023 bytes and retains the draft. Long, multiline or tabbed Zsh drafts wait for the Zsh widget. The draft clears after shell acknowledgment and ZLE editor closure. Timeouts, cancellation and connection changes preserve it. Loopback tests covered a 60 KiB draft with Unicode, tabs and lines beginning with `~.`.
- Predictive echo (D44) underlines direct grid input before the server replies on slow connections. A terminal test used a real server at about 200 ms ping. App rendering remains unchecked.
- Explorer shows the tree, Git status and text previews. Drag a file or folder to its originating terminal to insert a quoted path. Name and content search require remote ripgrep. Editing, saving, file actions and image previews up to 8 MB are available.
- Dropped or pasted local files use the current pane's SFTP subsystem on either integrated connection. RaKit uploads up to 16 regular files totaling 16 MiB to a private remote directory under `/tmp/rakit-images-…` and inserts the resulting paths. It preserves filenames and disambiguates duplicates. Both file and image attachments reject a symbolic link as the final path component. Without the tools channel, uploads are unavailable.
- Agent images require a recognized remote agent with bracketed paste. RaKit limits input to 16 images and 16 MiB per batch before compression, then checks the prepared size again. It uploads the images and pastes remote paths or file URLs according to the agent, without submitting. Delivery checks the session, prompt and agent again.
- Remote Git includes Changes, History, Branches, Stashes and Pull Requests. Changes supports diffs, new file previews, stage/unstage, discard and commit. Branch, commit and stash actions use the pane connection. Mutating helpers require remote Bash. Pull Requests uses the local GitHub CLI.

### Port forwarding and SFTP

- Responsive tunnel cards show local address, destination, status, Start/Stop, Edit, Remove and reordering. A GPUI test checks both canceling and confirming removal of a stopped tunnel in an isolated profile. Escape closes the host dropdown and keeps the tunnel draft. Hiding the view stops polling while tunnels continue running. Loopback tests passed HTTP through a tunnel and checked listener release after Stop and backend shutdown.
- SFTP provides two panels, file operations, cross-panel drag, AppKit context menus, accessible table roles, shortcut tooltips, previews and a serial queue. On interruption the worker closes the transfer connection and tries a fresh destination connection to remove the job's `.part` file. If unavailable, cleanup retries on destination reconnect while the app runs. The retry queue lives in memory.
- Quit cancels transfers and pending SFTP connections, stops tunnels and waits for Terminal workers before quitting GPUI. A GPUI hook handles other exit paths.

### SSH validation

A recorded run passed 276 library tests across `rakit-core`, `rakit-ssh` and `rakit-terminal`. Integration tests used temporary profiles, loopback OpenSSH, fixture keys and a test build copy with client configuration passed via `ssh -F`.

- A headless SFTP test uses a temporary local folder. F6 preserves the selection when focus moves to the other panel. Hiding files removes hidden entries from the selection.
- Isolated tests covered host creation, editing, deletion, SQLite ordering, reopening stored profiles with legacy credential references, mock credential rollback and navigation with 500 hosts. Headless GPUI covered ⌥3, arrow navigation across SSH tabs, Escape, reopening and Quit.
- Mock clients exercised the Zsh wrapper, askpass, prompts, target parsing, password matching and ignored hosts. Loopback `sshd` confirmed host key and password prompt wording with OpenSSH 8.9. The save bar, form, dialogs and manual password reuse still need live macOS checks.
- Loopback checks read Explorer and Git after reopening a saved session and after manual SSH. SFTP tests covered uploads, downloads, overwrite confirmation, relay over two SSH connections and cancellation cleanup, including a failed initial cleanup followed by reconnect. Local tests covered cancellation, file operations and panel token isolation.
- AppKit interactions, VoiceOver, native drag gestures, password login, MFA, ProxyJump and end-to-end connections beyond loopback remain open. The separate predictive echo test covered only that behavior.

## Phase 4 — Network Tools, System Monitor and menu bar

| Feature | Status |
| --- | --- |
| Ping and incident history | 🟨 |
| Traceroute and Local Ports, plus Port Scan and IP Scanner on macOS or Local Devices on Linux | 🟨 |
| System Monitor metrics, process tree and process actions | 🟨 |
| Menu bar popup, latency and network speed | 🟨 |

### Network Tools

Open Network Tools from the application menu, Command Palette or ⌥1. On macOS the five tools share SQLite host history, **Settings → Network Tools** and host handoff between tools and SSH. Saving hosts, history and settings requires a writable profile. Startup resumes Ping only with an explicitly saved `ping.resumeOnStartup` preference and a writable profile. Tabs use segmented navigation, shared fields and tables without row separators. Ping has a labeled Add host action and compact start and stop controls.

Traceroute shows **Report copied** only while the displayed report matches the text last copied from that view. A new hop, a changed outcome or a newly available recording date can change the report. The indicator does not inspect the system clipboard.

The `rakit-network` tests passed. Native window and real LAN checks remain open. Ping notifications, Local Network permission and Bonjour names require an app bundle on macOS.

### System Monitor

Toggle System Monitor with ⌥S or open it from the workspace menu or Command Palette. The macOS collector supplies eight metric cards, a process tree and PID details. Card order, width and visibility share a SQLite table. Isolated tests covered saved layouts containing the GPU column, metric collection, PID details and terminating a test child. Visual checks remain open. See [Linux](#linux) for collector differences.

### macOS menu bar

**Settings → General → Menu Bar** uses the `systray` key. Left-click opens System Monitor below the item. Right-click offers Open RaKit and Exit. **Enable menu bar** defaults to on. Turning it off stops monitoring and hides the item while retaining preferences. With no active metric or with the master switch off, the Dock icon stays visible and closing the window requests quit. **Close to menu bar** only controls window closing. The app icon stays hidden. Latency defaults to 1.1.1.1 on new and reset profiles. Choose Off to stop probes, select google.com, facebook.com or youtube.com, or use Custom to enter a hostname or IPv4 address. The menu bar probes this address independently of Network Tools, without saving Ping history. Legacy Ping IDs remain inactive until a target is selected. Hover over the dots on the right of **Latency display** to read each threshold. A fixed dot shows green below 100 ms, orange from 100 to under 1000 ms, red from 1000 ms and gray when unavailable. Speed sums downloads and uploads across `en*` adapters.

While open, the popup reads CPU, GPU, RAM, network and latency, with eight-sample charts and configurable expandable sections. Ping, SSH and Notes open directly from their sections. Database shows a profile summary. The popup and main window derive colors the same way (D26).

An isolated check in English with the dark Aura theme covered collapsed sections, expanded Top Processes, CPU and RAM popovers, the context menu and click-to-toggle behavior. Light themes, Indonesian, expanded Ping, SSH, Notes and Database sections, VoiceOver and multiple displays remain unchecked.

## Phase 5 — Notes

| Feature | Status |
| --- | --- |
| Folder Explorer, create, read, update, delete, trash, import and search | 🟨 |
| Source editor, autosave and disk conflicts | 🟨 |
| Live Preview with inline table editing | 🟨 |
| Reading view with GitHub Flavored Markdown, filtered HTML and code highlighting | 🟨 |

Open Notes with ⌥2, the application menu or Command Palette. Notes live in the active profile's `notes/` directory. Each file must be UTF-8 Markdown up to 64 KiB, without NUL characters or hard links. During parsing the editor sorts Markdown markers and styles so each line checks only potentially overlapping spans. Tests cover nested styles across lines.

Storage and headless rendering tests cover editing, autosave, switching notes before the save timer fires, tables and Explorer focus after search. Isolated macOS window checks covered workspace menu order, Live Preview, Source, Reading view, the native editor context menu, checklists, entering and leaving cell editing, dragging between folders and quitting and reopening after edits.

- Reading view and Live Preview filter HTML. Native formatting applies, so `kbd` looks like code. Mermaid and LaTeX remain plain text (D33).
- Explorer scrolls during edge drags. Cancellation and scrolling with a stationary pointer at the edge still need native checks.
- Editor tests cover IME composition, size limits and undo. macOS CJK input and AI with a live provider still need window checks.
- The menu bar popup lists folders and direct note counts without reading Markdown content.

## Phase 6 — Database

| Feature | Status |
| --- | --- |
| Connection vault, URL import, catalog, structure and diagrams | 🟨 |
| SQL highlighting, completion, formatting, snippets and query files | 🟨 |
| Virtual data grid, editing, insertion, deletion and export | 🟨 |
| SQLite and PostgreSQL | 🟨 |
| Other connectors, removed under D33 | ⬜ |

Open Database with ⌥4, the workspace menu or Command Palette. **Add Database Connection** offers SQLite and PostgreSQL. Unsupported profiles remain in the vault but cannot open. The initial SQLite migration includes profile, snippet and SQL file target tables. The application ID is `0x52614b74` and the schema version is `1`.

### Workspace and navigation

- The workspace supports up to 12 tabs and scrolls the active tab into view. Left/Right move focus and activation together. Home/End select the first or last tab. Option+arrow or drag reorders tabs. Shift+F10 opens the focused tab's menu.
- A running query must finish or stop before its tab closes. Close All and Close Others wait for changed SQL files to save and ask before discarding unsaved drafts. Focus returns to the active tab, New query or Explorer.
- Explorer has object groups, filters, context menus and keyboard navigation. Find searches SQL when the editor has focus and opens the object filter elsewhere. Collapse all closes the object search and clears the Tables and Views filters across schemas. Close all is available after queries finish. Arrow keys and Home/End resize Explorer. Double-click the divider to reset.
- The plus button opens an editor for a saved SQL profile, including disconnected PostgreSQL profiles. Query numbering excludes tables and diagrams. Closing a connection closes its table and diagram views. SQL tabs keep drafts until reconnection and open files can still save to their original paths. Profile removal waits for file drafts to save and closes associated SQL files after successful removal.

### Editor and query files

Database, file preview and Markdown code blocks share Syntect highlighting to limit binary size. Statement selection, execution, formatting and completion have separate logic.

- Run executes the selection or statement at the cursor. Whitespace and comments between statements select the preceding statement. Stop cancels a running query. The Run shortcut ignores repeats within 300 ms for an unchanged draft and selection. Data changes require confirmation.
- Completion includes keywords, SQLite objects and built-in templates with linked placeholders navigated by Tab and Shift+Tab. The editor supports find/replace, Format SQL (⌘⌥F), line comments (⌘/), delete line (⌘⇧K), move line (⌥↑/↓), duplicate line (⌥⇧↑/↓) and switching Tab between indentation and focus navigation (⌃⇧M). ⌘Delete and Fn+⌘Delete delete to line boundaries. Keyboard paste enforces 64 KiB after accounting for replaced text. Resize the editor divider by keyboard or double-click for automatic height.
- Each open query tab keeps drafts and results per connection. SQL file tabs retain document contents when switching targets. The Query branch opens and saves SQL files and supports switching between SQLite and PostgreSQL profiles. The snippet library reads both dialects from the profile and follows the active connection.
- **Open in SQL editor** selects a sample SELECT without executing it. Data shows the editor above the grid. Running its default SELECT resets custom sort and filters for either engine. Properties shows DDL, columns, foreign keys, indexes and triggers. SQLite DDL and PostgreSQL view queries are selectable and indicate truncation at 32,768 characters.
- SQL AI can draft or explain queries using the connection dialect and schema metadata selected by the user. Formatting preserves the draft if tokens change.

### Data grid

- Click a row number for selectable, copyable details. ⌘C copies selected text or the focused cell's full value. Keyboard navigation scrolls the active cell into view. Escape or clicking empty space clears cell focus. Down returns to the first cell. Holding Space avoids repeated row toggles. Row numbers stay fixed on horizontal scroll. Tooltips show cell values.
- Select All applies to visible rows and shows a mixed state when only some are selected. A Linux GPUI test filters a SQLite page, selects and clears the visible rows, and checks that the hidden selection survives.
- The keyboard-accessible page size dropdown offers 10, 25, 50 or 100 rows. When a Data query sets a different page size with LIMIT, the dropdown also shows that size until the user changes it. Reload retains the last page while loading and blocks mutations and page changes until ready. Controls persist when result columns stay the same. If a table page beyond the first is empty, SQLite and PostgreSQL clear row selection and the active cell before reloading the first page.
- Depending on the result and permissions, the grid supports column sorting and filtering, row selection, cell details and editing, insertion, updates, duplication and deletion. Row forms focus the first required field and return to the first missing field on validation failure. Both engines check changed values against 16,384 UTF-16 units before sending. Oversized values remain in the form with focus on the affected field.
- Copy or export CSV, TSV, JSON or Markdown. Duplicate column labels produce separate JSON column and row arrays to preserve every value. Without selection or page search, local result export includes all loaded rows after sorting and filtering.

### SQLite

- Truncated grid text remains editable when the original row is available (up to 16 KiB per row). The edit dialog uses full values.

- The three-step wizard supports connection testing. Profiles support relocation, renaming and removal. Locate File waits for queries before changing the path. Save & Open reuses an existing canonical path, including legacy profiles storing the path only in target JSON. The Command Palette opens catalogs.
- Profiles pointing at RaKit's internal database hide grid and schema editing, including file aliases detected during catalog loading. SQLite supports creating tables and views, previewing and confirming schema changes and opening ER diagrams for a connection or table. Query files and snippets live in the profile.
- Direct SELECT results with columns traceable to one table use SQLite pagination. Complex results use a read-only grid with in-memory sorting and filtering. For entirely numeric non-NULL values, sorting preserves decimal precision. Reloading an empty later page returns to page one with the same sort and filters. SQL result headers include declared types and source constraints when available, even for empty results.

### PostgreSQL connections and schema

- Enter connection details manually or import a URL, test, save and optionally open. Valid saved profiles appear in the Command Palette and can load schema catalogs over TLS. Edit the name, address, database, user or TLS settings or remove the profile (D31). Changing the target disconnects the current session.
- The prompt accepts a temporary password or an empty value. Connection errors appear in the same prompt for retry. After authentication failure clears a session password, reopening through Explorer or the Palette prompts again. A temporary password becomes reusable only after a successful catalog load for the saved target. It stays in memory while connected. **Remember password** stores a profile- and target-specific password in a local file (D32, D35).
- Collapsible schemas contain Tables and Views groups with counts, independent filters, reload and creation actions. Tables support composite primary keys. Views accept one query. Object branches expose columns, indexes, triggers and links to Data, Properties and the SQL editor.
- Properties displays table and column comments, foreign keys, indexes, triggers and view definitions. Preview SQL and recheck the table version before applying a table rename or adding, renaming or dropping columns. Changes also include comments, column types, defaults and NOT NULL constraints.
- Ordinary column indexes, row triggers and foreign keys can be added, replaced or removed through a transactional preview workflow. Triggers reference existing PostgreSQL trigger functions. Foreign keys can span multiple columns and schemas. Connection and table ER diagrams include these relationships.

### PostgreSQL queries and edits

- Completion offers schemas, tables and columns on the active connection, including top-level table aliases. Unqualified names follow the PostgreSQL search path. Other schemas get qualified suggestions. Statement selection and completion treat dollar-quoted literals and nested comments as single tokens. Reloading the catalog clears cached column metadata for up to 24 tables.
- Run reads from the cursor or selection, displays results and supports rerun. Cancel sends a PostgreSQL cancellation request to the executing session. After confirmation, the editor supports a single INSERT, UPDATE or DELETE without RETURNING and shows the affected row count. If commit confirmation is missing, reload before retrying.
- Regular tables with supported primary keys allow scalar cell and row edits, insertion, duplication and deletion subject to permissions. Loading and writing both check potential trigger, rule and cascade side effects. Writes recheck schema versions. Edit, duplicate and delete also check tuple versions and primary key values to reject stale rows. Multi-row deletion runs in one transaction.
- Table pagination requires all primary key columns to fit the preview. A 512 KiB display budget preserves page size by truncating values and making affected rows read-only. Reloading an empty page returns to the start. A count that finishes within 300 ms supplies the total page count. Navigation remains available without a total.
- Direct single-table SELECT results, including column aliases, support edit, delete and duplicate with the complete supported primary key and appropriate permissions. Duplication copies omitted columns from the source row. Result headers show output types and source constraints when available, including empty results.
- A direct SELECT on a regular table with its full primary key supports server-side paging, sorting and filtering even for read-only users. ORDER BY accepts aliases and unselected source columns. In Data, LIMIT sets page size and OFFSET sets the start. Paging updates the statement still in the editor. In Query, LIMIT and OFFSET bound the browsable result.

### Database validation

Headless Linux tests cover Enter in the connection type search, SQLite file selection, testing and saving, and returning from review without losing the test result. The PostgreSQL wizard test uses a temporary profile and an isolated PostgreSQL 17 server. It tests the connection, returns to setup, saves the profile with Remember password off and checks that no password file was created.

On December 30, 2026, the wizard, copy and CSV export, and backend edit tests passed against an isolated PostgreSQL 17.12 server over TLS. Grid edit tests verified rollback on a stale row in a multi-row delete and rejection of a deferred uniqueness violation at commit. Query tests distinguished a lost connection before commit from an unconfirmed commit.

On December 30, 2026, Linux tests verified the shared filter byte limit, PostgreSQL parameter binding and sort order, view validation and index replacement SQL. The backend edit test and the GPUI copy and CSV export test both passed against isolated PostgreSQL 16.4, 17 and 18 containers.

Headless Linux tests cover opening a filtered SQLite table with Down and Enter, recognizing generated table queries with quoted identifiers and page offsets, and cancelling a pending SQL write with Escape. The cancellation test checks that the stored row remains and the tab is no longer running.

Isolated macOS checks covered opening the wizard, choosing a profile in the Command Palette, browsing the catalog and grid, visiting rows 101–125, setting 25 rows per page, opening Properties and ER diagrams, filling the `selg` template with Tab and running it. The compact footer dropdown was checked at the standard test window size. The save file picker used GPUI simulation because macOS automation could not confirm the selection.

Formatting tests cover SELECT with IN and LIMIT/OFFSET, recursive and nested CTEs and PRAGMA. Coverage is limited to tested examples. Linux GPUI tests cover clearing object filters with Collapse all, creating a SQLite table with its default primary key, and selecting a page size with the keyboard.

On December 29, 2026, isolated Linux validation covered 49 Database tests and two additional tests that passed on each of PostgreSQL 16.4, 17.12 and 18.7 in temporary containers.

- The SQLite GPUI editor displayed read-only, deduplicated `SELECT DISTINCT` results. Query grid sorting and filtering operate within the result of LIMIT and OFFSET. On the Data tab these clauses control page size and starting position.
- PostgreSQL integration tests edited a SELECT result with aliased composite keys in reverse order and rejected deletion using an outdated row version. GPUI tests opened a profile, filled the password dialog, ran a query, copied a cell and exported CSV.
- Clipboard and CSV preserved 600 Unicode characters on both engines. The grid retains up to 16,384 characters per cell, subject to column count and a 512 KiB page budget. Copy and export reject truncated selections. Select fewer columns, reduce page size or split text in SQL. Export covers loaded or selected rows.
- SQLite and PostgreSQL connection forms show examples without entering or saving them. Tests imported the example PostgreSQL URL. Schema, filter, row, cell, query file, snippet and SQL AI dialogs also show hints. Passwords stay masked.
- TLS tests used a temporary CA and a server certificate for `127.0.0.1`. The matching CA worked. Malformed and untrusted CAs and hostname mismatches failed. GPUI covered login, queries and export over TLS.
- Disconnecting before COMMIT rolled back changes. A disconnect during COMMIT prompted a reload before retrying. A separate test interrupted the encrypted reply after the server committed. Reconnecting showed one saved row without duplication.
- Temporary server tests covered read-only permissions, table and view creation and previewing and applying column, index, foreign key and trigger changes. For million-row tables on SQLite and PostgreSQL 16.4, the last descending page contained IDs 10 through 1. This checked correctness only.
- GPUI ran headlessly. Manual macOS visual checks remain open.

## Phase 7 — AI and distribution

| Feature | Status |
| --- | --- |
| OpenAI-compatible API and Codex CLI providers | 🟨 |
| Ask AI, Explain error and command suggestions | 🟨 |
| Notes AI and SQL AI | 🟨 |
| Ad-hoc signed macOS bundle and DMG | 🟨 |
| GitHub release checks at startup and in Settings, browser downloads and tag-based publishing | 🟨 |
| Distribution signing and notarization | ⬜ |

### Configuration

Choose an OpenAI-compatible API or Codex CLI in **Settings → AI**. The API key lives in the active profile root (D23, D35). For development, set `RAKIT_TERMINAL_AI_URL` to the HTTPS API base URL, including a path such as `/v1` if needed. HTTP is allowed for loopback IPs. Set `RAKIT_TERMINAL_AI_MODEL` to the model name. Optional `RAKIT_TERMINAL_AI_KEY_FILE` points to a regular credential file by absolute path with owner-only read access. Enable `RAKIT_TERMINAL_AI_HINTS=1` and **Autosuggestions** for environment-configured hints when the prompt becomes ready.

### Command suggestions

With **Autosuggestions** enabled, an empty composer can show up to five candidates. Alt+↑/↓ (Option+↑/↓ on macOS) cycles through them. → fills the composer without executing. Typing, moving focus or pressing Escape dismisses suggestions.

1. **Correction.** After exit 127, RaKit looks for one-character errors and adjacent transpositions in the shell catalog and local PATH executables. SSH uses only the remote session catalog. Time and directory size limits bound the search. For other failures, RaKit checks built-in CLI specifications, including nested subcommands. Names in messages such as “Did you mean” must exist in the catalog or specification. Ranking considers CLI suggestions, successful history, error type and QWERTY key distance. Simple arguments survive correction.
2. **Local prediction.** RaKit examines up to 512 recent entries by host. It takes up to 25 pairs matching the starting command, directory and exit status where the next command succeeded in the same directory within ten minutes. At least two qualifying pairs are required. A candidate must account for at least 25% of the sample. Active panes are separate. Stored history lacks session IDs, so older sequences are approximate. Prediction restricts arguments and checks command availability.
3. **AI fallback.** If local suggestions are empty and settings allow, RaKit can request an AI suggestion in the background without showing a loading indicator in the composer. It checks executable names in the active shell and filters subcommands unknown to the relevant specification. Correction and local prediction work with AI off.

Automatic suggestions use summaries of up to five recognized commands in the same directory and session, exit codes, previous suggestion summaries, environment markers and fixed result categories. Summaries identify known commands and subcommands. The provider is asked to leave the composer empty when context is weak. RaKit filters `pwd`, `whoami`, generic `ls`, `NONE` and repeated commands or suggestions. Display variants of `git status` count as equivalent, as do `git diff --staged` and `git diff --cached`.

After typing begins, prefix completion skips known failures. ↑ and Ctrl+R still expose full history. Synthetic responses exercised the filters. Live provider suggestion quality remains unverified.

### Questions and context

Start the composer with `?? ` to ask a question. Extra context is off by default. When enabled, the latest available command excerpt can be edited before sending. **Explain error** in a failed block's header or menu also opens excerpt review. Answers appear as copyable Markdown inside the pane with links, images and HTML disabled. Conversation context stays within one directory and session.

A headless Linux GPUI test verified that turning off **Terminal context** clears and hides **Project snippets**. Local project excerpts require separate consent and are limited to relevant text files. Codex App Server is reused for temporary threads during the app session. HTTP and Codex transports have local fixtures. End-to-end GPUI workflows with real providers remain untested.

### Distribution

[Update checks](../crates/rakit-app/src/workspace/updates.rs) compare the installed version with the latest stable GitHub release. Debug builds and isolated profiles skip automatic checks. Manual checks remain available. The dialog previews up to 800 characters and offers the release page even when no package matches. Installation is manual. End-to-end verification against a published tag on both platforms remains open.

Development and release macOS bundles use `crates/rakit-app/assets/app-icon.icns` for Dock and Finder. Release DMGs use LZMA compression. Release builds abort on panic. See [Linux](#linux) for Debian packaging.

## Out of scope

RaKit intentionally omits HTTP Check, Network Info, Quick Diagnose, Network Monitor, Speedtest, DNS Lookup, the metrics footer and an application sidebar. Browser mode, additional database connectors and a standalone “AI Agent” are also outside scope.
