# RaKit Native agent instructions

Native macOS rewrite of RaKit in Rust and GPUI. Reply in Bahasa Indonesia, keep docs in Bahasa Indonesia, and write agent instructions in English.

## Before you change anything

- Read [decisions](docs/decisions.md), [roadmap](docs/roadmap.md), and [architecture](docs/architecture.md). For UI work, also read [design](docs/design.md): Winc guides the look, RaKit defines the behavior. Follow the porting order in the roadmap. Run the validation and benchmark pass after feature porting, before release.
- The old app at `/Users/adit/Workspaces/@personal/RaKit` is a read-only reference. Never edit, stage, or run its dev server from here. Its feature guides in `docs/features/` define expected behavior.
- Do not reopen a recorded decision silently. If evidence contradicts one, add a new entry to `docs/decisions.md`.

## Hard rules

- The normal profile uses `~/Documents/RaKit` via `DataDir`. Use an isolated profile for development tests and benchmarks. Verify legacy file and schema compatibility before enabling writes from a ported feature. Never access `dev.rakit.desktop.*` Keychain services. See [data](docs/data.md).
- Only `rakit-app` may depend on GPUI or GPUI Kit.
- No blocking I/O on the main thread. No unbounded queues. Never drop PTY output.
- Every child process, thread, and session has one owner and a cleanup path for close, cancel, failure, and quit.
- Never log or persist terminal output, secrets, auth input, or agent prompts.
- Pass executable and argv separately. Keep the old validation of cwd, paths, and sizes when porting Tauri handlers.

## Running the app

- Run only one instance of RaKit Native. Before launching, check for a running `dev-watch` or `rakit-app`. A running `make run` rebuilds and relaunches on its own, so never start a second one or ask the user to.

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
- Follow the tokens and layout in [design](docs/design.md). Migrated so far: text buttons in Settings, every resize handle, the window frame cards (`ui::card`), and the switches and row groups in Settings (`ui::toggle`, `ui::group`), the text fields in Explorer, Command Timeline, Settings and its drawers (`ui::text_field`), Network Tools text and search fields, the Explorer, Settings sidebar, drawer, and host suggestion rows (`ui::list_row`), the inner tabs in Settings (`ui::segmented`), the section tabs of the SSH and Network Tools pages (`ui::page_tabs`, `ui::page_tab`), and Codicon buttons using `ui::icon_button`. Also the Git dialog frame, tabs, commit box, change rows, context menu, and commit action dialogs, and the Settings selects (`ui::value_button`). Hover hints use `ui::tooltip`. Modal dialogs use `ui::scrim`, `ui::dialog`, `ui::dialog_header`, `ui::dialog_close`, `ui::dialog_field`, `ui::dialog_footer`, and `ui::dialog_button`. The command palette uses `ui::dialog` and `ui::list_row`; its saved-command forms use `ui::text_field` and `ui::text_area_control`, also used by the Explorer name field, Notes name dialog, and Terminal AI context review. Keyboard Shortcuts uses shared search, groups, rows, and dialog controls. It shares `ui::keycap` with the empty terminal. Network Tools pages are built from `network/ui.rs` (`toolbar`, `run_button`, `stats`, `table`, `empty`). Dropdowns use `dropdown::Dropdown`, built on `ui::menu` and `ui::menu_item`; do not add a library `Select` (Database and SSH tunnel selects still use it). The Notes page draws its own two cards and uses the shared tree rows, search field, icon mode tabs (`ui::icon_segment`), and empty-state button. The Notes AI dialog uses the shared dialog parts and `ui::choice_card`. SSH Reconnect uses `ui::primary_button`. The SSH Host and Port Forwarding pages use shared tabs, search, and add button from `workspace/ssh.rs` responsive cards from `ui::card_grid` and `ui::grid_card`, and centered empty states from `ui::empty_state`; SFTP panels are two cards using the shared text field, resize handle, and primary button; their toolbar buttons and file rows are still local. Still local: other buttons, tabs, inputs and search boxes, menus, other list rows, badges, and empty states. The Database page draws its own two cards like Notes, with a gap resize handle, pill tabs, a segmented Data/Properties/ER control, and connection rows (`ui::list_row`) in its empty state; its Explorer search, group filters, and ER search use `ui::text_field`, while its query toolbar and result grid are still local. The Database connection wizard and the row, cell, filter, password, snippets, query file, schema, and SQL AI dialogs use the shared fields (`ui::form_field`, `ui::form_area`), `ui::choice_card`, and dialog buttons. The PostgreSQL password dialog and wizard use `ui::toggle_row` for Remember password; their library selects are still local. Update this list as areas move.

## Porting code

- Follow [reuse](docs/reuse.md). Copy a module only when it has a caller, preserve the relevant legacy test cases for the validation pass, and keep refactors scoped to the port.
- Do not copy code, assets, theme names, or color values from Winc (GPL-3.0). Observe only what its UI and manuals show.
- Warp source at `/Users/adit/Workspaces/@opensource/warp` may be read and adapted (D15). It is a read-only reference. Mark every file containing adapted code with its source path and license (MIT for `warpui`/`warpui_core`, AGPL-3.0 for the rest), and keep the copyright notice. Do not take Warp's name, logos, or brand assets.

## Verifying

- During porting, check compilation and record implementation status in [features](docs/features.md). During validation, run focused tests and verify each feature through its normal entry point before marking parity.
- Report performance only from release builds, with the method and commit. Count all processes and use `phys_footprint`, not RSS.
- Commit, push, real SSH access, and Keychain changes need explicit authorization.
- Shell output may be condensed by RTK. If you need the full output, run `rtk bypass <command>`.
