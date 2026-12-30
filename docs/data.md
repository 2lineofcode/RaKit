# Data and profiles

**Both debug and release builds use `~/Documents/RaKit` by default, including on Linux.** Running `make run` can change real data. Run only one instance at a time. Two writers can overwrite each other's workspace layout.

## Choose a profile

- Use `make run-isolated` for development. It selects `target/dev-profile` in the checkout. For tests and benchmarks, set `RAKIT_DATA_DIR` to an absolute path in a dedicated temporary directory.
- [DataDir](../crates/rakit-core/src/lib.rs) requires an absolute home directory and resolves override paths one component at a time. It rejects paths into the normal profile, including aliases through symbolic links and a redirected Documents directory.
- An isolated profile is writable immediately. It skips credential migration, disables the Quake shortcut by default and blocks changes to personal Codex and agent hook configurations. [Development tracking](#testing-external-agents) uses the isolated profile’s own socket and temporary CLI configurations. The macOS menu bar item marks the development profile.
- Isolation changes RaKit's storage root. Shell commands, linked folders and external tools can still access files outside it.

The folder button next to the version in Settings opens the active profile directory, including an isolated one.

## Settings and defaults

[Settings](../crates/rakit-core/src/settings.rs) loads shared preferences from `settings.json` and overlays supported keys from `native-settings.json`. **Restore defaults** removes the native overrides and rewrites shared preferences from the [bundled defaults](../crates/rakit-core/assets/settings-defaults.json). After a successful reset, the app also attempts to remove the previously selected background photo from the profile. Keyboard shortcut overrides live in a separate file.

[Settings writes](../crates/rakit-core/src/settings/persistence.rs) distinguish missing files from files that cannot be read as JSON objects within 8 KiB. Saving a native preference leaves invalid overrides in place and reports an error. A mixed update stages both files before replacing either. Mixed updates and resets keep a temporary hard link to the previous shared file, if present, so a failed native change can restore it. If rollback itself fails, check the profile for a `.settings-backup-*` directory before retrying. Each replacement is atomic, but a process or machine crash between replacements can still leave the two files out of sync.

See [Settings, windows and agents](features.md#settings-windows-and-agents) for the current appearance and terminal defaults. A new isolated development profile may inherit settings and shortcuts from the normal profile through the [macOS watcher](../scripts/dev-watch).

## First write to the normal profile

[The backup routine](../crates/rakit-core/src/backup.rs) checks the existing database before unlocking writes, even when a backup already exists. For an existing profile without `backups/before-native/`, it builds a temporary copy and renames it into place after success.

The copy includes regular files named `settings.json`, `keybindings.json` and `terminal-background-*`. SQLite's `VACUUM INTO` captures the database including committed changes still in the write-ahead log. A failed check or backup leaves the profile read-only. A new profile has no previous files to copy.

**This is a one-time snapshot.** It excludes note and query files, credentials and native view settings. Back up the profile and any externally linked folders separately. Keep existing profiles readable and require a tested migration for schema or format changes.

## Storage map

All relative paths below start at `DataDir::root()`.

| Path | Contents |
| --- | --- |
| `rakit.sqlite3` | [Profile schema](../crates/rakit-core/assets/001-initial-schema.sql), including terminal layout, history, saved commands, SSH hosts and database profiles. RaKit uses system SQLite on macOS and bundled SQLite on Linux. |
| `settings.json`, `keybindings.json` | Shared preference groups and shortcut overrides |
| `native-settings.json` | Additional preferences including `terminal.lazyNvm`, `terminal.agentBar`, `terminal.agentCommands`, `terminal.externalAgents`, `terminal.notifyExternalAgents` and native AI feature switches |
| `terminal-background-<id>.jpg` | Prepared custom background image |
| `native-window-frame.json` | Window geometry |
| `floating-window-frame.json` | Floating terminal geometry and its keep-on-top setting |
| `recent-projects.json` | Recent projects, format version 1: folder path, Git branch, last opened time, pin and saved workspace name. No commands or output. A damaged file is left untouched. |
| `native-workspace-state.json` | View state, local paths and references to saved files |
| `notes/` | Note files |
| `queries/<connection-id>/` | SQL files for a connection unless a linked folder is selected |
| `ssh-ignored.json` | Manual SSH destinations excluded from save suggestions |
| `ssh-passwords/` | One file per saved SSH password |
| `database-passwords.json` | Remembered PostgreSQL passwords |
| `ai-keys.json` | Saved provider API keys |

SQL files use UTF-8 and have a 64 KiB limit. The [query editor](../crates/rakit-app/src/database/files.rs) waits 600 ms after an edit before saving a file and checks its revision. Unlinking a folder or removing the connection profile preserves the files. The database workspace supports SQLite and PostgreSQL. Preserve records for unsupported connectors.

## Command history privacy

RaKit checks submitted commands before adding them to history or using them for suggestions. The [history filter](../crates/rakit-core/src/history.rs) recognizes common credential patterns and [agent launches](../crates/rakit-core/src/agent.rs). The pane also checks configured agents and known shell aliases. RaKit filters history during loading and import. This does not erase existing SQLite rows, backups or the shell’s own history file.

These checks use patterns. Unrecognized wrappers and shell expansions can hide sensitive arguments. Prefix a command with a space to keep it out of RaKit history. Use the tool’s interactive credential prompt for secrets. The shell has its own history settings.

## Credential safety

**Saved credentials are plaintext.** Files use mode `0600` and the SSH password directory uses `0700`. Other programs running under the same account can read them. Documents sync and backups may copy them. Never attach a profile or credential file to a bug report.

The [credential store](../crates/rakit-app/src/credential_files.rs) checks file type, ownership, permissions and size, and refuses to follow a final symlink. [SSH password storage](../crates/rakit-app/src/ssh_passwords.rs) also checks the directory and validates file IDs. A manual SSH command can use a saved password only for a recognized matching destination, including explicit user, address and port. Keep askpass replies in memory. Never log authentication input, terminal output, secrets or agent prompts.

On writable normal startup, RaKit checks `~/Library/Application Support/RaKit Native/` for earlier file-backed credentials. Migration selects JSON accounts for this profile, leaves other accounts in place and checks existing destinations before removing source entries. Conflicts produce a notice instead of overwriting newer credentials. The macOS bundle ID remains `dev.rakit.native.dev`. RaKit does not use Keychain for these files. Never access `dev.rakit.desktop.*` Keychain services.

## What reopens

[Terminal layout v1](../crates/rakit-core/src/layout.rs) stores the tab order, split trees, active panes and SSH host references in SQLite. Failed layout restoration must leave the saved layout intact. SSH panes reopen disconnected. Reconnect reads the host again.

The layout worker also writes [workspace state](../crates/rakit-app/src/workspace/state.rs) atomically. It records the current page, local working directories, Explorer and tab rail state, monitor sorting and view choices for Notes, Database, SSH, SFTP, Network Tools, Git and Settings.

View state also stores remote SSH directories with their endpoints. Older profiles without this field start with an empty list. SSH config import adds aliases to the existing host table without copying options, keys or passwords.

[Named workspaces](../crates/rakit-app/src/workspace/projects.rs) use `workspace-<name>.json` in the profile root. Each file stores one tab’s layout, local and remote directories, SSH host references, tunnel IDs, a database profile reference and saved command IDs. Free-form drafts stay in memory for reopening closed tabs.

Local previews retain pane placement and size, tab order, file paths, Markdown mode and selection. An older single-file preview reopens on the right. Remote file contents and unsaved editor text stay out of view state. Saved SQL files reopen by reference. A new query tab may reopen empty.

Restoring a layout does not replay terminal output, undo stacks, sensitive fields or unsaved drafts. It does not resume previous processes, connections, transfers or running queries.

## External agent sessions

Tracking and external notifications both default to off. To show local agents from other apps in Agent Inbox, open **Settings → Terminal → Agents** in the normal profile.

1. Turn on **Track agents outside RaKit**.
2. Choose **Install hooks** for each agent you use, including agents with hooks installed before external tracking was added. The installer replaces RaKit's old commands. It leaves unrelated hooks in place. Restart the agent. For Codex, review and trust the hooks in `/hooks`.
3. Optionally enable **External agent notifications** for requests for input, completed turns and failures. The **Agent notifications** switch controls RaKit panes separately. When RaKit is active it shows a toast, otherwise it requests a system notification.
4. Press **Option+A** or enter `agents:` in the Command Palette. An existing external agent appears on its next hook event.

Shell hooks require `/usr/bin/nc` with Unix socket support. On Ubuntu install `netcat-openbsd` and check that `/usr/bin/nc` selects it. Linux sessions must share the same absolute `XDG_RUNTIME_DIR`. Amp uses Node's socket API.

Selecting an external session requests focus for its source app on macOS and X11. The desktop chooses the window. Wayland only shows the source label. External sessions cannot receive context from RaKit. Turning off tracking clears the list of external sessions and stops the listener. Installed hooks and running agents remain in place.

### Testing external agents

1. Stop any existing watcher and app before running `make run-isolated`. Keep that watcher running.
2. Enable **Settings → Terminal → Agents → Track agents outside RaKit**. Optionally enable **External agent notifications**. Open Agent Inbox.
3. In another terminal in this checkout, run one of the following commands. Use separate terminals to see both agents at once.

```sh
scripts/dev-agent claude
scripts/dev-agent codex
```

The launcher needs Python 3, the selected CLI on `PATH` and the same `nc` support as normal shell hooks. It preserves the current directory and forwards additional arguments. For a different isolated profile, set the same absolute `RAKIT_DATA_DIR` for RaKit and the launcher.

RaKit writes two hook templates in the isolated profile's private `agents/` directory. The launcher checks the listener, creates a temporary `CLAUDE_CONFIG_DIR` or `CODEX_HOME` there and removes it when the CLI exits. It clears inherited pane markers and leaves your normal CLI files untouched. Review and approve the RaKit hooks in `/hooks` on each Codex launch. A fresh CLI configuration may also require sign-in or workspace trust. As with any CLI invocation, the agent still has access to the working directory and inherited environment. Use a disposable project and test account. After a forced launcher termination, a temporary directory may remain.

### Event delivery and privacy

[Shell hooks](../crates/rakit-terminal/src/agent/hooks/config.rs) discard standard input. Inside RaKit, hooks and the [Amp plugin](../crates/rakit-terminal/src/agent/amp.ts) use the pane token and TTY. Only local hooks with no pane token attempt external delivery. **Copy for SSH** keeps the pane-only behavior.

Each connection carries a line of up to 64 bytes, for example `v1;claude;prompt;12345` followed by a newline. The fields are version, agent name, event kind and PID. Shell hooks report the parent PID. Amp reports its own PID. No prompts, responses or conversation IDs are sent. RaKit keeps up to 64 live external sessions in memory.

| Platform | Unix socket |
| --- | --- |
| macOS | `~/Library/Application Support/RaKit Native/agent.sock` |
| Linux | `$XDG_RUNTIME_DIR/rakit/agent.sock` |
| Isolated profile on either platform | `$RAKIT_DATA_DIR/agents/agent.sock` (default `target/dev-profile/agents/agent.sock`) |

The [listener](../crates/rakit-terminal/src/agent/external.rs) requires a private directory owned by the current user. It checks peer credentials and process ancestry, derives the working directory from the process and uses agent, PID and process start time as the identity. A reset such as `/clear` keeps the same entry. Every five seconds while sessions exist, the listener checks for exited processes. It keeps no session history or on-disk event queue.

### Limitations and troubleshooting

- Events while RaKit is closed are lost. A sandbox, missing hook trust or a launcher that skips user hooks can prevent delivery. Check the hook installation and restart the agent.
- If the listener cannot start, check the socket directory owner and permissions (0700) and whether another instance owns the socket. Toggle tracking off and back on after resolving the problem.
- An app launched from a RaKit pane can inherit the pane token and keep reporting to that pane. Remote agents started outside RaKit are outside the scope of tracking.
- Status depends on [provider events](../crates/rakit-terminal/src/agent/hooks/events.rs). Claude Code cancellation may leave **Running** until the next event. Codex reports interrupts. Amp and Antigravity do not report requests for approval.
- A terminal multiplexer or an intermediate launcher can obscure the source application. Wayland sessions display source labels without activation. Window managers can decline focus requests.
