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

## UI components

The UI grew with each screen styling its own controls, so the same control looks different from page to page. Keep it consistent:

- Take controls from `crates/rakit-app/src/ui.rs`. Do not style a button, resize handle, or other shared control inside a screen.
- If a control is missing there, or lacks a variant, add it to `ui.rs` and use it from the screen.
- When you touch an area that still has its own version, move it to the shared one if that stays within the task; otherwise say it is still unmigrated.
- A change to a shared control applies to every place that uses it. Do not fork a local copy to get a different look.
- Follow the tokens and layout in [design](docs/design.md). Migrated so far: text buttons in Settings, every resize handle, and the window frame cards (`ui::card`). Still local: other buttons, icon buttons, tabs, inputs and search boxes, dialogs and menus, list rows, badges, and empty states. Update this list as areas move.

## Porting code

- Follow [reuse](docs/reuse.md). Copy a module only when it has a caller, preserve the relevant legacy test cases for the validation pass, and keep refactors scoped to the port.
- Do not copy code, assets, theme names, or color values from Winc (GPL-3.0). Observe only what its UI and manuals show.
- Warp source at `/Users/adit/Workspaces/@opensource/warp` may be read and adapted (D15). It is a read-only reference. Mark every file containing adapted code with its source path and license (MIT for `warpui`/`warpui_core`, AGPL-3.0 for the rest), and keep the copyright notice. Do not take Warp's name, logos, or brand assets.

## Verifying

- During porting, check compilation and record implementation status in [features](docs/features.md). During validation, run focused tests and verify each feature through its normal entry point before marking parity.
- Report performance only from release builds, with the method and commit. Count all processes and use `phys_footprint`, not RSS.
- Commit, push, real SSH access, and Keychain changes need explicit authorization.
- Shell output may be condensed by RTK. If you need the full output, run `rtk bypass <command>`.
