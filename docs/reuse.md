# Code provenance

This page records where parts of the native implementation came from. The current repository defines RaKit's behavior under [D36](decisions.md#d36-rakit-stands-on-its-own). Historical paths below identify sources in the former Tauri project. Local links point to the current implementation.

## Earlier RaKit work

The original port used revision `3cab6227`. Source comments identify individual adaptations.

| Area | Origin and current use |
| --- | --- |
| [PTY worker](../crates/rakit-terminal/src/pty.rs) and [child cleanup](../crates/rakit-terminal/src/child.rs) | POSIX session enumeration, cleanup retries, and retry tests came from `src-tauri/src/terminal/session.rs`. The worker retains ownership of the PID through descendant cleanup. Local sessions use `portable-pty` and `alacritty_terminal`. |
| [Shell startup](../crates/rakit-terminal/src/shell/startup.rs) and [prompt frames](../crates/rakit-terminal/src/shell/frames.rs) | Zsh startup wrappers and OSC 777 ready/busy frames came from `src-tauri/src/terminal/integration/`. The local wrapper preserves a custom `ZDOTDIR`, validates paths, and removes its temporary directory when the worker finishes. The Phase 0 shell kept history in session memory. See [data](data.md) for current history storage. |
| [SSH and transfers](../crates/rakit-ssh/src/lib.rs) | SFTP v3 over OpenSSH and local TCP forwarding derive from `src-tauri/src/ssh/sftp/` and `src-tauri/src/ssh/tunnels/`. The interactive SSH session lives in [rakit-terminal](../crates/rakit-terminal/src/ssh.rs). |
| [System Monitor](../crates/rakit-network/src/system_monitor/) | Collectors came from `src-tauri/src/desktop/tray/`, and the layout format came from `src-tauri/src/core/storage/system_monitor.rs`. The dashboard uses background work and SQLite through `DataDir`. Process details reuse Local Ports parsing for the selected PID. Tests cover sensors, deltas, process identity, and older layouts. |
| [macOS menu bar](../crates/rakit-platform/src/lib.rs) | Number formatting, dot colors, and fixed padding came from `src-tauri/src/desktop/tray/mod.rs`. The [GPUI popup](../crates/rakit-app/src/menu_bar/popup.rs) follows `MonitorPopup.tsx` and `monitor.css`. It shares Ping probes with Network Tools and process and network counters with System Monitor. |
| [Notes](../crates/rakit-core/src/notes/mod.rs) | The vault, file handling, and import logic carry forward work from `src-tauri/src/notes/`. Tests include counting notes from metadata even when Markdown content is invalid. |

### Database

The [database service](../crates/rakit-core/src/database.rs) preserves the profile format from `core/storage/database.rs`. The SQLite catalog, preview, properties, and SQL authorization rules draw on `database/{mod,preview,properties,query_engine,query_write}.rs`. The [PostgreSQL target and catalog](../crates/rakit-core/src/database/postgres.rs) also trace back to `database/mod.rs`.

The GPUI interface was rewritten using the earlier `DatabaseExplorer.tsx`, `DatabasePane.tsx`, and `database-workspace.css` as references. Query files, snippets, schema changes, ER diagrams, and SQL AI follow the earlier database handlers and `src/features/database/` components. Query files and snippets retain their existing formats. SQL AI shares transport with Terminal and Notes. The original port left some row-editing test cases outstanding.

## Warp adaptations

[D15](decisions.md#d15-allow-adaptations-of-warp-code) records the attribution rules. [D65](decisions.md#d65-publish-rakit-under-agpl-30-only) selects [AGPL-3.0-only](../LICENSE) for RaKit. The following adaptations carry the AGPL-3.0 notice and **Copyright (C) 2020-2026 Denver Technologies, Inc.** in the source files.

- [CLI agent status transitions](../crates/rakit-terminal/src/agent.rs) derive from `app/src/terminal/cli_agent_sessions/mod.rs`.
- [Prompt formats for sending context](../crates/rakit-app/src/agent_send.rs) derive from the `build_*_prompt` functions in `app/src/terminal/cli_agent.rs`.

Winc served as a visual reference only. See the [design guide](design.md) for the limits on reuse.

## Vendored dependencies and assets

- The [workspace patches](../Cargo.toml) select a local [Alacritty Terminal 0.26.0](../vendor/alacritty_terminal/) under [Apache-2.0](../vendor/alacritty_terminal/LICENSE-APACHE). The compact scrollback changes retain upstream tests. RaKit also tests reflow, search, selection, colors, and combining characters on archived lines.
- [AccessKit macOS 0.26.3](../vendor/accesskit_macos/) includes the KVO teardown fix from 0.27.3 for GPUI's 0.26 dependency. See the [backport notes](../vendor/accesskit_macos/README.md) and [Apache](../vendor/accesskit_macos/LICENSE-APACHE) and [MIT](../vendor/accesskit_macos/LICENSE-MIT) licenses.
- [Static CLI completion metadata](../vendor/cli-specs/) derives from `withfig/autocomplete` at `aef52acff84c45edde61ae610cc2c964802b9a38` under the [MIT license](../vendor/cli-specs/LICENSE). RaKit reads bundled records without running upstream generators.
- The original port carried over Codicons and the [SQLite logo](../crates/rakit-app/assets/icons/driver-sqlite.svg). See the [Codicons license](../crates/rakit-app/assets/icons/LICENSE-CODICONS).

## Community terminal palettes

The [catalog](../crates/rakit-core/assets/community.json) stores RGB values locally. Compare background, foreground, cursor, selection background and foreground, and color0 through color15 with the following Kitty configurations.

- Four [Catppuccin flavors](https://github.com/catppuccin/kitty/tree/177d447f0c3626959ef001b4605f5d844541fd63/themes) use their flavor names.
- [Tokyo Night](https://github.com/folke/tokyonight.nvim/tree/590951094a8f0b422b17c45788500fd719de86aa/extras/kitty) uses the night and day configurations.
- [Rosé Pine](https://github.com/rose-pine/kitty/tree/d254b3c5a119ab4cc9ded9cb9f72260c8fa88016/dist) uses the main, moon and dawn configurations.
- The six Hacker Matrix, Amber and Cyber variants keep the existing RaKit values. No external source was identified.
- The other 83 presets follow the [iTerm2 Color Schemes collection](https://github.com/mbadolato/iTerm2-Color-Schemes/tree/76947939522a9f595f907b032e9afc0f9ccdd3d1/kitty), a community reference. Match names ignoring case, spacing and hyphens. Use GitHub Dark/Light Default, Everforest Dark/Light Med, iTerm2 Solarized Dark/Light, Dark+ and Dracula without the plus sign.

UI accent and layer assignments are RaKit choices. Palette references include [Catppuccin](https://github.com/catppuccin/palette), [Rosé Pine](https://github.com/rose-pine/palette), [Everforest](https://github.com/sainnhe/everforest/blob/master/autoload/everforest.vim) and [Nightfox](https://github.com/EdenEast/nightfox.nvim/tree/main/lua/nightfox/palette). See [upstream notices](theme-notices.txt).
