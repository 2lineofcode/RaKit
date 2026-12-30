# Decisions

Append new decisions below. Mark earlier decisions as “superseded by” their replacements and keep them in the record. D36 explains how to interpret references to the original RaKit.

## D1. Choose GPUI over CPUI

**24 December 2026. In effect pending Phase 0 evidence.**

Use Zed’s GPUI 0.3 and [GPUI Kit](https://github.com/longbridge/gpui-kit) 1.1.

The comparison used release builds on an 8 GB M1 MacBook Pro at 60 Hz. Each prototype held nine 74 × 22 grids with 10,000 lines each and displayed four panes. The results are medians of three runs per framework. The prototypes generated output in process and excluded PTYs, shells and trackpad input. The study did not record commit IDs or measure key-to-pixel latency.

- The memory difference was small relative to the problem. In the prototype, GPUI used 38 MB more at idle and 18 MB more under load. A separate observation of the former Tauri app recorded 466 MB under a different workload.
- With four splits printing output, GPUI used 27% of one CPU core compared with 41% for CPUI. Scrolling and typing were comparable.
- Notes and Database need a code editor, virtualized tables and Markdown. GPUI Kit already provides them. With CPUI we would have to build them ourselves.
- Quake and background blur require nonactivating panels and window blur. Only GPUI supported both at the time.
- CPUI was about four weeks old and largely the work of one person.
- A [Winc](design.md) look does not depend on CPUI. Winc implements its editor, Markdown and diff views in its own GPL code. Choosing CPUI would give us none of those components.

The trade-offs are a larger baseline footprint and binary, a Rust 1.100 requirement and frequent API changes before 1.0.

**Reopen this decision** if Terminal IME fails and cannot be patched, GPUI pushes input latency past the [benchmark](benchmark.md) threshold, or the footprint excluding the grid exceeds 150 MB in S1. Compare against CPUI first.

## D2. Use one framework without a UI abstraction layer

CPUI 0.4.3 and GPUI 0.3.0 cannot coexist in one `Cargo.lock`. An abstraction over both would only add code. Keep the dependency boundary at `rakit-app`, the only crate allowed to depend on GPUI. Switching frameworks would then require rewriting only the UI.

## D3. Keep the `alacritty_terminal` grid and compact scrollback

RaKit already used `alacritty_terminal` 0.26 with its tests, preserving terminal behavior. Memory was the problem. Each cell occupied 24 bytes and every row took up the full column width, even when empty. Nine 120-column grids with the then-default 20,000 lines of history took **572 MB** before drawing the UI. D62 supersedes this default.

No framework could meet the S1 footprint target without a change here. Test these options in order during Phase 0.

1. Keep a short history in the Alacritty grid and move older rows to compact storage (UTF-8 text and style spans).
2. Try `libghostty-vt` if the first option breaks reflow, selection or search.

Reducing the default scrollback would sacrifice functionality.

## D4. Render Terminal with GPUI primitives

Draw rows with `canvas` and `shape_line`. Leave the old Metal renderer behind. Consider a custom Metal renderer only if profiling traces a benchmark failure to the GPUI rendering path.

## D5. Isolate development data from all other builds

**Superseded by D11.**

Use a separate data root, bundle ID and Keychain namespace, with a guard that rejects the RaKit directory. See [data](data.md).

## D6. Benchmark after completing the terminal core

**Superseded by D13.**

Phase 1 covers only what a fair comparison requires. Phase 2 and later phases must wait until the [benchmarks](benchmark.md) pass.

## D7. UI language

App text defaults to English with an Indonesian translation, as in RaKit. Choose a localization library when implementing Settings.

## D8. Follow Winc for appearance and RaKit for behavior

**24 December 2026, at the project owner’s request.** Use Winc as the UI and UX reference. The [design guide](design.md) sets the limits, including GPL constraints and which aspects remain specific to RaKit.

<a id="d9-status-bar-terminal-dan-ambang-benchmark-disetujui"></a>

## D9. Terminal status bar and benchmark thresholds approved

**24 December 2026, approved by the project owner.**

Follow the [design guide](design.md) for a slim status bar showing the path, branch and feature switcher as available. Freeze the [benchmark thresholds](benchmark.md#release-gates) before formal measurements.

## D10. One PTY worker for the single-pane prototype

The Phase 0 worker reads the PTY in nonblocking mode and processes each chunk directly into the grid. The system PTY buffer provides backpressure. The input queue is bounded and the UI change channel holds at most one notification. Profile sustained workloads to decide whether to separate reading from parsing.

<a id="d11-profil-normal-memakai-direktori-data-rakit"></a>

## D11. Use the RaKit data directory for the normal profile

**24 December 2026, at the project owner’s direction.** Default to `~/Documents/RaKit` to reuse existing RaKit data. Use isolated profiles for tests and benchmarks. Each feature must demonstrate read and write compatibility before enabling writes to the normal profile. RaKit Native keeps its own bundle ID and Keychain namespace.

<a id="d12-baris-dingin-alacritty-disimpan-padat-di-dalam-grid"></a>

## D12. Compact older Alacritty rows inside the grid

Following D3, the prototype keeps the 64 most recent history rows as regular cells. Older rows store UTF-8 characters, style indices and extra attributes. Reads expand rows on demand. Integrating storage into Alacritty’s ring buffer preserves the existing implementations of scrollback clearing, alternate screen handling, reflow, selection and search. Rows whose style combinations would take more space in compact form keep regular cells.

## D13. Port features first

**24 December 2026, at the project owner’s direction.** Continue porting in inventory order. Run feature tests, manual IME checks and formal measurements after porting. Passing the benchmarks remains a release requirement. The D9 thresholds still apply.

## D14. Follow the original RaKit layout

A side-by-side comparison showed that the functional native UI fell well short of the original RaKit. Start with the original Terminal layout, including tabs in the title bar, a composer with folder and Git chips, command blocks with hover actions and a tree in Explorer. Defer the Winc-style cards in the [design guide](design.md) until the UI matches the original RaKit visually.

Dimensions, colors and spacing came from the original RaKit CSS. The icons were the same Codicons (CC BY 4.0) and Simple Icons (CC0) used in the original. See `crates/rakit-app/assets/icons/LICENSE-CODICONS` for attribution.

<a id="d15-kode-warp-boleh-diadaptasi"></a>

## D15. Allow adaptations of Warp code

**24 December 2026, at the project owner’s request.** RaKit Native was for personal use, so the project allowed reading and adapting Warp code to improve terminal behavior. The original RaKit still determined the feature set.

`warpui` and `warpui_core` use the MIT license. The rest uses AGPL v3. Distribution triggers AGPL obligations. Before sharing the app, either release the project and its source under AGPL v3 or rewrite the adapted portions. Mark each file containing adapted code with its source and license.

## D16. Use slide transitions only

**24 December 2026, at the project owner’s request.** Modals, menus, drawers, panels and bars slide in over 140–200 ms without fading. Modal backdrops appear immediately. Terminal grid content stays unanimated. Reduce Motion disables all motion. See `crates/rakit-app/src/motion.rs`.

## D17. Stamp the binary with macOS SDK 15

**24 December 2026, at the project owner’s request.** Window buttons must match the original RaKit dimensions (12 pt with 20 pt spacing). macOS 26 chooses the size from the SDK version in the binary, so `crates/rakit-app/build.rs` stamps it with 15.0. Other AppKit controls, including native confirmation dialogs, consequently retain their pre-macOS 26 appearance.

## D18. Follow Warp for agent image attachments

**26 December 2026, at the project owner’s request.** The original RaKit sent paths or file URLs to all agents. In local sessions, RaKit now puts each image on the system clipboard and sends Ctrl+V (`0x16`) to the PTY. The agent reads the image just as it would on a manual paste. RaKit waits 300 ms between images. The approach came from Warp (`use_agent_footer` in `app/src/terminal/view/use_agent_footer/mod.rs`). The logic was rewritten without copying code.

This replaces the contents of the user’s clipboard. The attachment button appears for every detected agent.

SSH sessions still upload files and pass their paths because remote agents cannot read the Mac clipboard. For recognized agents over SSH, RaKit sends file URLs to Codex and OpenCode and plain paths to other agents.

Detection uses the command tracked by the composer. For untracked commands, RaKit checks the foreground PTY process once per second while the command runs, using `tcgetpgrp` and `ps -o args=`. It uses process arguments only to identify the agent and never stores them.

## D19. Support RaKit’s Quake animation choices

Quake supports Off, Slide, Fade and Genie when opening and closing. Genie uses the original RaKit’s shrinking rectangle effect. Reduce Motion disables all transitions. D16 still governs ordinary panels and menus.

## D20. Render Terminal Markdown in Rust

**Superseded by D33 for Mermaid and math.**

The Terminal preview used RaTeX with KaTeX fonts for math and mermaid-rs-renderer for diagrams. Both ran on a worker and produced images in memory. The diagram renderer limited output size and rejected external image references. Math and diagram support depended on the native libraries and still needed comparison with the original RaKit. The Notes editor was left for its own phase.

## D21. Follow Warp for CLI agents

**25 December 2026, at the project owner’s request.** Follow Warp’s handling of CLI agents such as Codex and Claude Code. This extends the original RaKit feature set and excludes Warp’s cloud Agent Mode.

- Users type directly into the agent’s own input. The project owner rejected a trial of a separate Warp-style prompt.
- While an agent runs, RaKit translates Mac editing shortcuts for its input. Cmd+←/→ moves to the start or end of the line, Cmd+Backspace deletes the line, Option+←/→ moves by word, Option+Backspace deletes a word and Shift+Enter inserts a newline. Clicking on the cursor line moves the cursor. Users can delete a selection on that line, cut it with Cmd+X or replace it by typing or pasting. See `pane/agent_keys.rs`.
- Hide Terminal Background while a CLI agent or full-screen program runs.
- Dragging across agent output creates a RaKit selection for Cmd+C. Ordinary clicks pass through to the agent. Programs can write to the clipboard via OSC 52 copy requests but cannot read it.
- The agent bar shows the agent logo with its name in a tooltip, as in the original RaKit, alongside labeled buttons.
- The bar includes buttons for attachments, Explorer and Git Changes.
- Detection checks the composer command first and then the foreground PTY process, so local sessions also recognize aliases.

## D22. Show CLI agent status and send context to agents

**25 December 2026, at the project owner’s request.** Extends D21.

- Claude Code and Codex report status through their own hooks. RaKit does not infer status from terminal content. Only the Settings buttons install or remove hooks. RaKit backs up the user’s configuration and merges the changes. Hooks stay silent outside RaKit panes and send only event types. After Ctrl+C, two seconds of silence means the turn was canceled. SSH sessions were unsupported at this stage.
- Users can paste selected code from a preview, or hunks, files and review comments from Git Changes, into the agent input as a Warp-style prompt. RaKit never submits the text automatically.
- Settings → Terminal → Input originally held the agent bar option (`terminal.agentBar`) and a list of additional commands to recognize as agents (`terminal.agentCommands`). Both keys were new to RaKit Native. D38 later moved these controls.

<a id="d23-api-key-ai-disimpan-di-file"></a>

## D23. Store AI API keys in a file

**25 December 2026, at the project owner’s request.** Changes the Keychain provision in D5 for AI API keys only. D35 later moved the file.

- Development builds use ad hoc signing, so Keychain prompted for a password after every rebuild.
- The original location was `~/Library/Application Support/RaKit Native/ai-keys.json` (directory `0700`, file `0600`). Keys were stored in plain text by profile and server URL, outside `~/Documents` to avoid syncing.
- The owner accepted that other programs running under the same user account could read the file and backups could include it.
- RaKit leaves old Keychain keys unread. Re-enter them once in Settings → AI. At this point SSH and database passwords still used Keychain.

<a id="d24-profil-normal-dibuka-untuk-ditulis"></a>

## D24. Enable writes to the normal profile

**25 December 2026, at the project owner’s request.** RaKit Native reads and writes `~/Documents/RaKit`.

- Code review and fixture tests confirmed that the SQLite schema (`001-initial-schema.sql`), Terminal layout structure, shortcut IDs, fonts and patterns matched the original RaKit. Alternating between the two running applications had yet to be tested.
- `terminal.agentBar` and `terminal.agentCommands` moved to `native-settings.json`.
- Before the first write, copy settings, shortcuts, background images and the database to `backups/before-native/`. If the backup fails, keep the profile read-only.
- Each application could use only its own saved SSH passwords.
- Avoid running both applications at once. The last one to close overwrites the other’s tab layout.

## D25. Build a custom Notes editor in GPUI

**25 December 2026.** GPUI Kit’s editor could neither hide Markdown markers on individual lines nor mix text sizes, both necessary for RaKit’s Live Preview.

- `rakit-app/src/notes/editor.rs` draws one text element per line and handles IME, selection, undo and the cursor. Source mode uses the same editor.
- The existing Markdown renderer handles code blocks, math, tables and paragraphs with links.
- The storage implementation (`rakit-core/src/notes`) and tests came from `src-tauri/src/notes` at `3cab6227`.
- The editor draws all lines without virtualization. The 64 KiB limit per note bounds the work. Measure it during benchmarking and add virtualization if needed.

## D26. Derive community theme colors as in the original RaKit

**25 December 2026, at the project owner’s request.** Apply the `preset` formula from the original RaKit’s `themes.ts` throughout the app, including the menu bar popup. Keep the text and accent contrast adjustments. This supersedes the Winc color reference in the [design guide](design.md). Layout and controls stay the same. Add a `card` role for blocks that used `--card` in the original RaKit.

## D27. Turn the main window into a panel while Quake is visible

As in the original RaKit, Quake needs a nonactivating NSPanel to stay above other Spaces and full-screen apps. GPUI cannot move a workspace between windows, so RaKit switches the main window’s class to `GPUIPanel` when showing Quake and restores it on close. This depends on GPUI internals (identical instance variables and methods in both classes) and the private selector `_setPreventsActivation:`. Recheck on every GPUI upgrade.

## D28. Keep PostgreSQL passwords in memory only

**26 December 2026, by the project owner’s decision.** RaKit Native prompted for a password when opening a PostgreSQL connection. Once accepted by the server, the password remained available until the connection closed, the target changed or the app quit.

This superseded D23’s Keychain provision for PostgreSQL. Existing profiles retained their credential references so the original RaKit could keep using them. D32 later allowed local password storage.

## D29. Apply Winc styling through the design system now

**26 December 2026, at the project owner’s request.** End D14’s deferral of Winc-style cards. Apply the [design system](design.md) without waiting for visual parity with RaKit. Keep RaKit behavior and theme colors (D26).

## D30. Allow one open connection in Database Workspace

**26 December 2026, at the project owner’s request.** Opening another connection closes the current one and its table tabs. Query tabs stay open but detached. Reject the switch while the current connection is busy.

## D31. Allow edits to server profiles with legacy passwords

**26 December 2026, chosen by the project owner.** Users can edit profiles containing Keychain references from the original RaKit. Changing the connection target (host, port, database, user or other options) removes the password reference and requires re-entry on connection. Renaming alone preserves the reference. RaKit Native never reads or deletes the old Keychain item. It stays in Keychain even if the user deletes the profile.

<a id="d32-kata-sandi-postgresql-bisa-diingat-di-file-lokal"></a>

## D32. Allow PostgreSQL passwords to be saved locally

**26 December 2026, chosen by the project owner.** Amends D28 to allow persistent storage.

- **Remember password** defaults to checked in both the connection dialog and the wizard.
- The original file was `~/Library/Application Support/RaKit Native/database-passwords.json` (mode `0600`). D35 later moved it. Plaintext passwords are tied to the profile and connection target. Changing the target prevents reuse.
- Remove the entry if the server rejects the password or the user deletes the profile.
- The owner accepted the same risks as in D23. Other programs running as the same user can read the file and backups may include it.
- Ad hoc signing of development builds ruled out Keychain.

## D33. Keep the app lightweight and limit Database to SQLite and PostgreSQL

**26 December 2026, chosen by the project owner.** RaKit Native is primarily a terminal, so the project dropped rarely used features.

- Keep SQLite and PostgreSQL. Remove MySQL, MariaDB, TiDB, CockroachDB, YugabyteDB, TimescaleDB, Redshift, ClickHouse, Redis, Valkey, Elasticsearch, OpenSearch and MongoDB. This supersedes parity requirements for those connectors.
- Profiles for removed connectors remain in the vault and appear with a server icon. RaKit cannot open them.
- Markdown previews display Mermaid diagrams and LaTeX formulas as text.
- Remove the Swift, C++ and Ruby highlighting grammars. These files appear without syntax highlighting.

<a id="d34-kata-sandi-ssh-disimpan-di-file-lokal"></a>

## D34. Store SSH passwords in local files

**27 December 2026, at the project owner’s request.** Local files replace D23’s SSH Keychain storage. Terminal SSH, SFTP and Port Forwarding share the same store.

- Each saved password has its own file (mode `0600`, directory `0700`). The original normal profile location was `~/Library/Application Support/RaKit Native/ssh-passwords/` until D35. Isolated profiles use an `ssh-passwords` subdirectory at the profile root.
- Each plaintext password is tied to the profile, SSH address, username and port. When replacing or deleting a password, remove the old file only after the profile update succeeds.
- The vault can still load legacy references. Re-enter the password once through Edit host to replace a Native Keychain reference with a file reference. RaKit Native leaves old Keychain items unread and untouched.

<a id="d35-file-kredensial-berada-di-direktori-profil"></a>

## D35. Keep credential files in the profile directory

At the project owner’s request, move the files from D23, D32 and D34 to the profile root. The normal profile stores `ai-keys.json`, `database-passwords.json` and `ssh-passwords/` under `~/Documents/RaKit/`. Each isolated profile uses its own root.

When opening the normal profile, RaKit migrates file-based credentials from Application Support before showing the window. JSON entries belonging to other profiles stay in the old location. RaKit cleans up old files only after saving the copies successfully. It never accesses Keychain.

Files remain in plain text with mode `0600`. The project owner accepts that Documents sync and backups may include them.

<a id="d36-rakit-berdiri-sendiri"></a>

## D36. RaKit stands on its own

**27 December 2026, at the project owner’s request.** The app is named RaKit. The original Tauri version is no longer a reference.

- This repository defines expected behavior through the [feature inventory](features.md), [design guide](design.md) and decision record. This supersedes the requirement in D8, D14, D15, D21 and D29 to follow the original RaKit’s behavior.
- Parity is no longer a release requirement. D9 benchmark thresholds relative to the original app are withdrawn.
- Existing data in `~/Documents/RaKit` must remain readable.
- The bundle ID stays `dev.rakit.native.dev`. RaKit still recognizes the old `Application Support/RaKit Native` location as a migration source for D35.
- Earlier references to “RaKit Native” and “the original RaKit” remain as historical context.

## D37. Combine fades and slides in the Git dialog

**28 December 2026, at the project owner’s request.** Lift D16’s slide-only restriction for Git. The dialog and backdrop fade and slide in over 260 ms and disappear over 150 ms. Tab content, menus, action dialogs, staggered list rows and newly opened diffs also fade in. The tab indicator slides and the change arrows scroll smoothly. Reduce Motion disables all of these effects. Other dialogs and panels still follow D16.

## D38. Organize Settings by function

**28 December 2026, at the project owner’s request.**

- Add an Agents tab under Terminal for the agent bar, additional agent commands, agent notifications, SSH relay and status hooks. The agent bar and additional commands move here from Terminal → Input (D22). Notifications now covers only long-running commands.
- Move Input type to Terminal → Input, Close to menu bar and Hide from Dock to General → Menu Bar, and Notes font settings to General → Appearance.
- Remove the AI Name field from the UI. Presets still read and write `/ai/name`, preserving the data format.
- Add `/nativeAi/commit` (enabled by default) to control AI commit message drafts in Git.
- Disable controls that currently have no effect. Keep the Dock icon visible when there is no menu bar item.

## D39. Float the composer in its own card

**28 December 2026, at the project owner’s request.** Previously, a single divider separated the composer from the rest of the pane card. Give the composer its own card with an accent-colored border and glow on focus. No continuous animation.

## D40. Add a terminal welcome screen and command completion indicators

**28 December 2026, at the project owner’s request.**

- An empty terminal shows a greeting, recent folders, SSH hosts, saved commands and shortcuts. The existing `show terminal shortcuts` setting controls the entire screen. Cards appear only in local shells. Selecting a saved command fills the composer without running it.
- The background pattern fades in once on this screen. Commands that run for at least 5 seconds leave a fading green or red line above the composer. These are exceptions to D16. Neither animation loops and Reduce Motion disables both.
- Give successful blocks a green border to complement the existing red border on failed blocks.

## D41. Mark failures only

**28 December 2026, at the project owner’s request.**

- Supersede D40’s green indicators. Successful blocks have no border and long-running commands that succeed produce no flash.
- Failed blocks keep their red border. Commands that fail after at least 5 seconds still trigger a red flash.

## D42. Animate the menu bar popup

**28 December 2026, at the project owner’s request.** AppKit fades the entire popup window, including its shadow, while moving it 10 pt down on opening (220 ms) or up on closing (160 ms). Open with the latest data so the popup fills in all at once. CPU, GPU and RAM figures, bar charts and the RAM meter animate to each new sample. Expanding sections fade in and their chevrons rotate. No animation loops. Reduce Motion disables all effects.

## D43. Slide Terminal jump buttons and scroll smoothly

**28 December 2026, at the project owner’s request.** “Jump to command start” and “Jump to bottom” are pill-shaped buttons that slide in and out over 180 ms without fading, in line with D16. Either button scrolls the block list smoothly to its destination over 280 ms. For longer distances, jump straight to within one and a half screens of the destination first. Manual scrolling cancels the animation. Reduce Motion makes the jump instant. This exception to D16 applies to the block list. The live grid stays unanimated.

## D44. Predictive echo in Terminal

**28 December 2026, at the project owner’s request.** Following an idea from mosh, Terminal underlines characters typed directly into the grid on slow connections while waiting for the server to reply. Prediction starts only after the server echoes a character on the same line with a delay of at least 30 ms. This keeps typing hidden at password prompts that disable echo. Enter, control keys, escape sequences, resizing, cursor movement caused by unrelated output, a mismatched echo or a delay over 3 seconds resets prediction. Full-screen programs are excluded. SSH detection is unreliable, so prediction relies on echo timing. Local shells respond too quickly to trigger it. See `crates/rakit-terminal/src/predict.rs`.

## D45. Prototype the ASCII Rosette background

**28 December 2026, at the project owner’s request.** Add one animated Terminal Background option, ASCII Rosette, at about 10 fps. It runs only while the window is active and the background is visible. It stops when the window loses focus, the background is hidden or Reduce Motion is enabled. This is an exception to D16 and the rule against continuous animation. SVG patterns remain static. Treat the option as a prototype pending release measurements of CPU use and `phys_footprint`. See `crates/rakit-app/src/background/ascii.rs`.

Pilot conditions were a release build at `ab0da2c` plus local changes, AC power, one empty pane, three runs and 30-second samples. With the window in front, Rosette used 5.9–6.4% of one core. The baseline was unstable at 0.5–8.9% without Rosette. In runs where focus actually moved away, the background window used 0.5% in both cases. `phys_footprint` was 69–78 MB with Rosette and 62–75 MB without it. The pilot did not measure `WindowServer`.

## D46. Limit Terminal Background to Custom Image, ASCII Rosette and Off

**28 December 2026, at the project owner’s request.** Remove all 81 SVG patterns, retiring D45’s provision for static SVGs. Legacy `backgroundAnimation` values display ASCII Rosette without rewriting `settings.json`. Off and 0% opacity still hide the background.

Reduce the maximum Rosette font size from 14 pt to 9 pt. Run at about 11 fps (90 ms ticks, briefly 4 fps during development) and stop after 30 seconds without keyboard or mouse input. Terminal output does not count as input. D45’s CPU figures came from the larger version at 10 fps. The revised configuration has yet to be measured.

## D47. Offer 35 ASCII animations

**28 December 2026, at the project owner’s request.** Terminal Background offers 35 ASCII animations including ASCII Rosette, alongside Custom Image and Off. All share the timer, sizing and stop conditions from D46. Each animation is a pure function of time in `crates/rakit-app/src/background/patterns.rs` and stores no state. CPU use per animation remains unmeasured. Patterns that fill many cells, such as Plasma and Clouds, may cost more than Rosette.

<a id="d48-tawaran-simpan-host-setelah-ssh-manual"></a>

## D48. Offer to save a host after a manual `ssh` login

**29 December 2026, at the project owner’s request.** After a successful login through a manually typed `ssh` command, the pane offers to save the host to the vault. RaKit never captures passwords from terminal login input. Commands with options the vault cannot store get no offer. **Don't ask for this host** records the choice in `ssh-ignored.json` at the profile root (up to 200 entries). Remove the entry from that file to undo the choice.

## D49. Use vault passwords for manual `ssh` commands

**29 December 2026, at the project owner’s request.** Typing `ssh user@host` in a local shell uses the saved host password through askpass without typing it into the terminal.

- The command must specify a username matching the saved host. The address and port must also match. Commands with options the vault cannot store (D48) cannot use the password.
- Set the askpass environment only for that `ssh` process. The socket serves only its children, and that process must itself be a child of the pane’s shell. Supply the saved password once.
- When using a password, enforce `StrictHostKeyChecking=ask` as for saved hosts. Unlike vault tabs, manual commands still try other login methods (keys and agents) first.
- At this stage, a rejected password prompted a retry in the terminal. There was no switch to disable this behavior. D50 later moved supported prompts into dialogs.

## D50. Show OpenSSH prompts in dialogs

**29 December 2026, at the project owner’s request.** Show host key confirmation, password, passphrase and verification code prompts in pane dialogs for both manual `ssh` commands and saved hosts.

- Keep replies in memory and pass them to OpenSSH through askpass without writing them to disk. Temporarily retain a password entered in the dialog. After a successful login, the D48 offer prefills the host form with the masked password, including for saved hosts that lack one. Write the password to disk only when the user saves the form.
- Cancel or Escape ends the login attempt.
- Jump hosts, `ssh` with `RemoteCommand` or custom multiplexing, `command ssh`, SFTP and Port Forwarding still prompt in the terminal.

## D51. Soften the composer focus effect

**29 December 2026, at the project owner’s request.** Keep the focused composer’s `accent` border and glow from D39. Reduce the border opacity to about 56% and the glow to about 14%.

## D52. Highlight the composer border once on focus

**29 December 2026, at the project owner’s request.** Each time the composer gains focus, a streak of `accent` light travels around its border once over 700 ms and stops. This is an exception to D16. The animation does not loop, so D39 still applies. Reduce Motion disables it. CPU use remains unmeasured.

## D53. Place the composer editor beside the Shell (PS1) prompt

**29 December 2026, at the project owner’s request.** RaKit keeps the original prompt and output in the grid. When the integrated shell is ready, the composer editor appears at the cursor without the D39 card. It shares shortcuts and the command submission path with the regular composer. Interactive programs, alternate screens and sessions without prompt markers continue to receive PTY input. D21’s special handling for agents still applies.

Profiles with the value `shell` use this editor. Shell (Raw) uses `raw` in the same setting for users who need the shell to process every keystroke. The approach follows Warp’s separation of prompt and editor, implemented with RaKit’s own components.

## D54. Resolve Git conflicts inside the Git dialog

**29 December 2026, at the project owner’s request.** Add a conflict resolver to Git Changes for local repositories.

- Take Base, Current and Incoming from the index stages and merge them with Git’s built-in `merge-file`. Never run a configured merge driver.
- Recheck HEAD, the operation state, the stages and the file before every write. Write atomically without following links.
- Stage only after confirmation. Never commit, continue or abort an operation.
- Keep unsaved results in memory only, and ask before closing or quitting discards them.
- Leave SSH repositories without a resolver until the checks above can run on the host.

## D55. Use the Docker CLI for Docker Manager

**29 December 2026, at the project owner’s request.** The Docker page runs `docker` with separate arguments and structured output. The CLI handles contexts, TLS, SSH, credential helpers and Compose. This avoids an API client or SDK. The service reuses the application’s existing `async-channel` dependency.

- Container lists use a `docker inspect` template that selects only displayed fields, keeping environment variables out of the list response. D59 later added a separate detail request. Core redacts full Inspect output before it reaches the UI.
- The service lives in `rakit-core::docker`. Container shells use a single-program PTY session in `rakit-terminal` without a host shell.
- RaKit never uses sudo, runs prune, passes `--force` or saves logs.

Each read starts a process and a `docker stats` sample takes about two seconds. Consider the Engine API if measurements show excessive overhead.

## D56. Zen Mode, the floating terminal and synchronized scrolling are session state

**29 December 2026, at the project owner’s request.** Zen Mode, scroll links between panes and the floating terminal’s shell are not saved with the layout, so no existing file format changes. Only the floating window’s geometry and keep-on-top setting are kept, in a new file. The floating terminal is one extra window of the same process with a workspace-owned session outside every tab. Keeping it on top is offered on macOS and X11 only.

## D57. Keep recent projects in their own file

**29 December 2026, at the project owner’s request.** Recent projects go to `recent-projects.json` instead of a new SQLite table, so the profile schema needs no migration. A project is the Git repository a local shell works in. Opening one only starts a shell; saved commands still run through the reviewed Project Startup flow.

## D58. Run images from Docker Manager

**29 December 2026, at the project owner’s request.** The **Run** action on Images always asks for confirmation before executing `docker run --detach --pull never <reference>`. It adds no ports, volumes, environment variables or other options. The remaining D55 restrictions still apply.

## D59. Read the environment and command when opening a container

**29 December 2026, at the project owner’s request.** This extends D55. A separate `docker inspect` request reads the environment, entrypoint and command only when the user opens an individual container. Values remain hidden until clicked and live in memory only while the page is open. Never persist or log them. Container lists still omit them and **Inspect** remains redacted.

## D60. Allow fades and slides on the Docker page

**29 December 2026, at the project owner’s request.** Like Git in D37, Docker makes an exception to D16. Pages and tabs fade in, rows and cards appear in sequence, the tab underline slides, row menus and notifications fade, and the sidebar animates width changes. Log rows stay still. Reduce Motion disables all these effects. D16 continues to apply elsewhere unless explicitly overridden.

## D61. Slide folder contents in Explorer

**29 December 2026, at the project owner’s request.** Opening or closing a folder in File Explorer expands or contracts its contents over 150 ms, moving the rows below without fading, in line with D16. The reference was the visible motion in Winc, observed only. Reduce Motion disables this animation.

## D62. Align defaults with the owner’s active profile

**29 December 2026.** New and reset profiles use 10,000 scrollback lines to match the owner’s preference. This supersedes the default discussed in D3. The maximum remains 20,000 lines. Defaults exclude personal images and host IDs. Users must still enable AI explicitly.

## D63. Improve contrast in the RaKit and light community palettes

**29 December 2026, at the project owner’s request.** The colors were hard to read, mostly in light mode. RaKit Dark and Light get new palettes with more distinct surfaces and a dimmer bright black in dark mode. This replaces the base colors kept by D26. The accent still follows the accent setting, and its six colors are more saturated because the earlier ones looked washed out. Tab colors and Git diff colors share them.

Light community themes darken ANSI slots 1–6 and 8–14 just enough to reach 3:1 against their background. Black and white are unchanged because programs use them as backgrounds. Dark themes, custom themes and the bundled community JSON are unchanged.

## D64. Preserve community terminal palettes

**29 December 2026, at the project owner’s request.** D63 changed light ANSI colors and D26 reused UI text for terminal output. Both made presets diverge from their sources. Supersede those adjustments for community terminals. Keep the published foreground, background, cursor, selection and all 16 ANSI colors where available, even when contrast is low. Keep contrast correction for UI text and accents. Use curated surface roles with D26 mixes as fallbacks. See [palette sources](reuse.md#community-terminal-palettes).

## D65. Publish RaKit under AGPL-3.0-only

**30 December 2026, selected by the project owner.** For the distribution choice in [D15](#d15-allow-adaptations-of-warp-code), retain the Warp adaptations with their original attribution. License RaKit under the [GNU Affero General Public License version 3](../LICENSE) only. Keep the same SPDX identifier across all six workspace crates. Third-party components retain their own notices and licenses.

Include the [source credits](reuse.md), license text and bundled third-party notices in both desktop packages. Publish the corresponding source at the same revision as each distributed binary and identify that revision in the release. The source tree and build instructions must be available alongside the release.

## D66. Track local agents outside RaKit by explicit opt-in

**30 December 2026, at the project owner's request.** Extend D22 with a normal-profile switch for local external sessions and a separate switch for their notifications. Both default to off. With no pane token, updated local hooks can send the agent, event kind and PID over a per-user Unix socket. RaKit validates the peer and process tree, keeps live sessions in memory and never collects hook input. SSH configuration remains pane-only.

Dashboard and Inbox share the live list. External entries can request focus for a recognized source application. They cannot send input or manage a worktree. See [external sessions](data.md#external-agent-sessions).

## D67. Test external agents in the isolated profile

**30 December 2026, at the project owner's request.** Extend D66 to isolated profiles with the same off-by-default controls. An isolated listener binds under its own profile and never falls back to the normal socket. Settings skips personal hook checks and installation. The development launcher gives Claude Code and Codex a temporary configuration for each run, using the same provider event mappings as normal hooks.

## D68. Use Agent Inbox as the single list of live agents

**30 December 2026, at the project owner's request.** Retire the standalone Agent Dashboard from D66. The workspace menu and Option+A now open the Command Palette’s Agent Inbox. Older custom or disabled `workspace:agent-dashboard` shortcuts carry over to `workspace:agent-inbox` unless the new binding is already present. Waiting agents appear first. Pane navigation, external tracking, notifications and source application focus remain available. Git summaries and worktree management stay in the existing Git tools.

## D69. Keep Agent Inbox in the Command Palette

**30 December 2026, at the project owner's request.** Remove the workspace menu entry introduced in D68. Option+A and the Command Palette still open Agent Inbox.

## D70. Replace the terminal start screen with shortcut hints

**30 December 2026, at the project owner’s request.** Replace the greeting and cards from D40 with six read-only hints in the upper-right corner of an empty, unsplit terminal. Keep the existing `/general/showTerminalShortcuts` preference and enable it by default. Recent projects and project tasks remain available in the Command Palette.

## D71. Add a greeting beside the shortcut hints

**30 December 2026, at the project owner’s request.** Extend D70 with a single line at the upper left showing a localized greeting for the time of day and the local username. The existing shortcut hint switch controls both sides of the header. The start screen cards stay retired.
