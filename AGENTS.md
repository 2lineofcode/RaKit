# RaKit agent instructions

RaKit is a native macOS terminal and developer toolbox written in Rust and GPUI. Reply in Bahasa Indonesia. Write all project documentation and agent instructions in English.

## Documentation

- Before finishing each task, check whether the changes affect documented behavior, defaults, setup, commands, or workflows. Update all affected documentation in the same task, including the README, guides in `docs/`, and help text in the Makefile and scripts. Leave accurate documentation unchanged.

## Progress reports

While working on a task, report progress to the user about every minute, in Bahasa Indonesia, with a rough percentage and what you are doing now. Use a mid-turn message so it shows before the turn ends. Do not let a long command stay silent: run it in the background and report around it.

## Before you change anything

- Read [decisions](docs/decisions.md), [roadmap](docs/roadmap.md), and [architecture](docs/architecture.md). For UI work, also read [design](docs/design.md). Feature porting is done; the remaining work is validation and benchmarking (see the roadmap).
- This repository defines expected behavior (D36). The old Tauri app is no longer a reference; do not read it or port from it unless asked.
- Do not reopen a recorded decision silently. If evidence contradicts one, add a new entry to `docs/decisions.md`.

## Hard rules

- The normal profile uses `~/Documents/RaKit` via `DataDir`. Use an isolated profile for development tests and benchmarks. Keep existing profile data readable: never change a file format or schema without a tested migration. Never access `dev.rakit.desktop.*` Keychain services. See [data](docs/data.md).
- Only `rakit-app` may depend on GPUI or GPUI Kit.
- No blocking I/O on the main thread. No unbounded queues. Never drop PTY output.
- Every child process, thread, and session has one owner and a cleanup path for close, cancel, failure, and quit.
- Never log or persist terminal output, secrets, auth input, or agent prompts.
- Pass executable and argv separately. Keep the existing validation of cwd, paths, and sizes.

## Running the app

- Run only one instance of RaKit. Before launching, check for a running `dev-watch` or `rakit-app`. A running `make run` rebuilds and relaunches on its own, so never start a second one or ask the user to.

## Running cargo

Several agents share this machine (8 GB RAM) with a running `dev-watch`.

- Run every cargo command as `scripts/cargo-agent <args>`, for example `scripts/cargo-agent check --locked -p rakit-app`. Do not call `cargo`, `make check`, or `make test` directly. It builds into `target/agent` and queues behind other agents' builds.
- "waiting for another agent's cargo" is normal. Run long builds in the background and wait for the completion notice. Do not start a second copy, poll with `sleep`, or kill another agent's or `dev-watch`'s cargo process.
- The queue covers only this wrapper. Do not set another `CARGO_TARGET_DIR` to get around it.
- Check the narrowest target: `-p <crate>`, and a test filter. Run workspace-wide commands only for validation.

## UI components

The UI grew with each screen styling its own controls, so the same control looks different from page to page. Keep it consistent:

- Take controls from `crates/rakit-app/src/ui.rs`. Do not style a button, resize handle, or other shared control inside a screen.
- If a control is missing there, or lacks a variant, add it to `ui.rs` and use it from the screen.
- When you touch an area that still has its own version, move it to the shared one if that stays within the task; otherwise say it is still unmigrated.
- A change to a shared control applies to every place that uses it. Do not fork a local copy to get a different look.
- Follow the tokens and layout in [design](docs/design.md). Migrated so far: text buttons in Settings, every resize handle, the window frame cards (`ui::card`), and the switches and row groups in Settings (`ui::toggle`, `ui::group`), the text fields in Explorer, Command Timeline, Settings and its drawers (`ui::text_field`), Network Tools text and search fields, the Explorer, Settings sidebar, drawer, and host suggestion rows (`ui::list_row`), the inner tabs in Settings (`ui::segmented`), the section tabs of the SSH and Network Tools pages (`ui::page_tabs`, `ui::page_tab`), and Codicon buttons using `ui::icon_button` (Compose row actions add `ui::outlined`). Also the Git dialog frame, tabs, commit box, change rows, context menu, commit action dialogs, Worktree Manager rows and actions, and the Settings selects (`ui::value_button`). Git history rows use `ui::list_row` for their card. The Git tabs use `ui::sliding_segments`, a segmented control with a sliding selection. Hover hints use `ui::tooltip`. Floating messages use `ui::Toast`; pages that report failures while rendering keep a `ui::Toasts`. Never call `push_notification` from a screen. Rich hover cards use `ui::hover_card` (terminal tabs). The Terminal jump buttons use `ui::floating_pill`. Modal dialogs use `ui::scrim`, `ui::dialog`, `ui::dialog_header`, `ui::dialog_close`, `ui::dialog_field`, `ui::dialog_footer`, and `ui::dialog_button`. The command palette uses `ui::dialog` and `ui::list_row`; its saved-command forms use `ui::text_field` and `ui::text_area_control`, also used by the Explorer name field, Notes name dialog, and Terminal AI context review. Keyboard Shortcuts uses shared search, groups, rows, and dialog controls. It shares `ui::keycap` with the empty terminal. Network Tools pages are built from `network/ui.rs` (`toolbar`, `run_button`, `stats`, `table`, `empty`). Dropdowns use `dropdown::Dropdown`, built on `ui::menu` and `ui::menu_item`; do not add a library `Select` (Database and SSH tunnel selects still use it). The Notes page draws its own two cards and uses the shared tree rows, search field, icon mode tabs (`ui::icon_segment`), and empty-state button. The Notes AI dialog uses the shared dialog parts and `ui::choice_card`. SSH Reconnect uses `ui::primary_button`. The SSH Host and Port Forwarding pages use shared tabs, search, and add button from `workspace/ssh.rs` responsive cards from `ui::virtual_card_grid` (Host), `ui::card_grid` (Port Forwarding), and `ui::grid_card`, and centered empty states from `ui::empty_state`; SFTP panels are two cards using the shared text field, resize handle, and primary button; their toolbar buttons and file rows are still local. File preview uses `ui::document_tab`, `Dropdown`, shared icon buttons and Markdown mode segments. Still local: other buttons, tabs, inputs and search boxes, menus, other list rows, badges, and empty states. The Database page draws its own two cards like Notes, with a gap resize handle, pill tabs, a segmented Data/Properties/ER control, and connection rows (`ui::list_row`) in its empty state; its Explorer search, group filters, and ER search use `ui::text_field`, while its query toolbar and result grid are still local. The Database connection wizard and the row, cell, filter, password, snippets, query file, schema, and SQL AI dialogs use the shared fields (`ui::form_field`, `ui::form_area`), `ui::choice_card`, and dialog buttons. The Database footer and the Notes word and character counts use `ui::badge` (Network Tools keeps its own). Database row, cell, and create-table flags use `ui::chip`; the SQL AI mode switch uses `ui::segmented`. The Terminal composer is `ui::composer_card`. The command history panels and the folder and branch pickers float in `ui::popup`; history rows are `ui::list_row`. Labeled checkboxes use `ui::checkbox` and table row selectors `ui::select_box`; the Database grid row selectors are the same component. The PostgreSQL password dialog and wizard use `ui::toggle_row` for Remember password; their library selects are still local. Project tasks reuse the start screen cards and palette items. SSH import uses the shared dialog button, Local Ports uses the Network Tools icon button, and Notes links and query plan actions use shared buttons. Use `ui::confirm_destructive` for two-button prompts that stop processes, remove resources or discard work. Linux window prompts use the shared themed dialog in ui/prompt.rs. The Docker page draws its own two cards like Notes, and uses the `network/ui.rs` helpers (including `resource_table` and `resource_row`), `ui::list_row` or compact `ui::icon_segment` navigation, `ui::chip` filters, and `dropdown::Dropdown`; its log rows, container tree, summary cards, page tab bar (which uses `ui::sliding_underline`), service diagram and property rows are local; log toggles use `ui::chip` and the Compose file tab uses the kit code editor read-only. Agent Dashboard uses `ui::grid_card` rows, `ui::chip` state filters, `dropdown::Dropdown`, `ui::text_field`, `ui::badge`, `ui::icon_button`, `ui::action_button`, `ui::button`, and `ui::empty_state`. Format resolved key bindings with ui::shortcut. History search filters use `ui::chip`, the Zen Mode exit uses `ui::button`, the floating terminal header uses `ui::icon_button`, and the recent project rows and menu reuse `ui::list_row`, `ui::menu` and `ui::menu_item`. The Git conflict resolver uses shared buttons, segmented tabs, the checkbox, resize handle, and tooltips. Sideways scrolling lists of long lines (Docker Logs and Inspect) use `ui::sideways_list`. Update this list as areas move.

## Borrowing code

- Do not copy code, assets, theme names, or color values from Winc (GPL-3.0). Observe only what its UI and manuals show.
- Warp source at `/Users/adit/Workspaces/@opensource/warp` may be read and adapted (D15). It is a read-only reference. Mark every file containing adapted code with its source path and license (MIT for `warpui`/`warpui_core`, AGPL-3.0 for the rest), and keep the copyright notice. Do not take Warp's name, logos, or brand assets.

## Verifying

- Record implementation status in [features](docs/features.md). Run focused tests and verify a feature through its normal entry point before marking it ✅.
- Report performance only from release builds, with the method and commit. Count all processes and use `phys_footprint`, not RSS.
- Commit, push, real SSH access, and Keychain changes need explicit authorization.
- Shell output may be condensed by RTK. If you need the full output, run `rtk bypass <command>`.
