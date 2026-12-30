# RaKit refactoring tracker

Last reviewed on 2026-12-30. This tracker covers the repository cleanup in the current working tree. A completed pass means the structural changes are present. See [Features](features.md) for workflow verification and the [Roadmap](roadmap.md) for release work.

| Completed passes | In progress | Next | Later |
| --- | --- | --- | --- |
| 22 | None | 0 areas | 0 areas |

## Next steps

All 22 cleanup passes are complete. The publication checklist tracks the remaining verification work.

- [x] Include the new modules, documentation, screenshot, license and GitHub files in the local commit.
- [x] Run the [Linux validation suite](#fresh-checkout-validation) from a fresh checkout of `bc37554`.
- [ ] Check the [Linux and macOS jobs](../.github/workflows/check.yml) on GitHub and confirm the [private reporting channel](../SECURITY.md) is enabled.
- [ ] Verify native macOS behavior, including Kiri discovery, and continue [workflow validation](roadmap.md#remaining-work). Keep [Features](features.md) up to date.
- [ ] Verify release packages on both platforms and publish the matching source revision under [D65](decisions.md#d65-publish-rakit-under-agpl-30-only).

## Completed passes

Listed in implementation order. Each row records the scope of that pass, including fixes where documented. A later pass can address another responsibility in the same area.

| Pass | Areas | Changes and regression coverage |
| --- | --- | --- |
| 01 | [Workspace](../crates/rakit-app/src/workspace/) · [Settings UI](../crates/rakit-app/src/settings/) | Separated workspace lifecycle, navigation, layout persistence and rendering. Split settings definitions, controls, pages, search and saving. |
| 02 | [Terminal Pane](../crates/rakit-app/src/pane/) · [Blocks](../crates/rakit-app/src/pane/blocks/) · [History](../crates/rakit-app/src/pane/history/) · [Command Palette](../crates/rakit-app/src/palette/) | Split input and rendering, block layout and selection, history search and palette sources. Sticky headers respect preferences. Terminal palette actions return to the terminal page. |
| 03 | [Shared UI](../crates/rakit-app/src/ui/) · [Git](../crates/rakit-app/src/git/) · [SSH](../crates/rakit-app/src/workspace/ssh/) | Grouped controls by purpose, separated Git requests from views and split SSH host editing, connections and navigation. Covered shortcut labels, commit hash copying and page shortcuts. |
| 04 | [Database Query](../crates/rakit-app/src/database/query/) · [Dialog](../crates/rakit-app/src/database/dialog/) · [Explorer](../crates/rakit-app/src/database/explorer/) | Split query workflows, dialog types and database object browsing. Passes 16 and 17 cover the standalone file Explorer. |
| 05 | [Notes](../crates/rakit-app/src/notes/) · [File Preview](../crates/rakit-app/src/preview/) · [SFTP](../crates/rakit-app/src/workspace/sftp/) | Separated editing, loading, saving, navigation and transfers. Covered external file changes and panel selection. |
| 06 | [Network Tools](../crates/rakit-app/src/network/) · [System Monitor](../crates/rakit-app/src/system_monitor/) · [Menu Bar](../crates/rakit-app/src/menu_bar/popup/) | Split network reporting, monitor tables and details, menu metrics and sections. Traceroute clears the copied indicator when the report changes. |
| 07 | [Docker](../crates/rakit-app/src/docker/) · [Terminal AI](../crates/rakit-app/src/pane/ai/) · [Database Files](../crates/rakit-app/src/database/files/) | Separated Docker actions and refresh, AI requests and responses, and query file workflows. |
| 08 | [Terminal Core](../crates/rakit-terminal/src/) · [Workspace Tabs](../crates/rakit-app/src/workspace/tabs/) · [Workspace Panes](../crates/rakit-app/src/workspace/panes/) | Split PTY, input, frame and selection responsibilities, tab controls and pane layout. Covered partial UTF-8 writes. |
| 09 | [Shared Runtime](../crates/rakit-app/src/runtime.rs) · [Shared AI](../crates/rakit-app/src/ai.rs) · [Database Core UI](../crates/rakit-app/src/database/) | Extracted shared services and separated database loading, commands and tabs. SQLite and PostgreSQL clear stale selection before returning from an empty later page to page one. |
| 10 | [Git Conflict](../crates/rakit-app/src/git/conflict_view/) · [Git History](../crates/rakit-app/src/git/history_view/) · [Git Diff](../crates/rakit-app/src/git/diff_view/) | Split the three views. Covered conflict draft preservation, diff context and hunk staging. |
| 11 | [Database Diagram](../crates/rakit-app/src/database/diagram/) · [Schema](../crates/rakit-app/src/database/schema/) · [Result](../crates/rakit-app/src/database/result/) | Separated diagram controls, schema operations and result browsing. Collapse All closes object search and clears table and view filters across schemas. |
| 12 | [Settings Pickers](../crates/rakit-app/src/settings/pickers/) · [SSH Tunnels](../crates/rakit-app/src/workspace/tunnels/) · [Notes Document](../crates/rakit-app/src/notes/document/) | Split picker workflows, tunnel runtime and editing, and document handling. Late theme import results and errors are discarded after the requesting drawer closes. |
| 13 | [PostgreSQL Query](../crates/rakit-core/src/database/postgres/query/) · [SQLite Core](../crates/rakit-core/src/database/sqlite/) · [Git Conflict Backend](../crates/rakit-terminal/src/git/conflict/) | Separated PostgreSQL parsing and paging, SQLite connections and browsing, and conflict loading, merging and writes. |
| 14 | [Shell Integration](../crates/rakit-terminal/src/shell/) · [Remote Tools](../crates/rakit-terminal/src/remote_tools/) · [Agent Integration](../crates/rakit-terminal/src/agent/hooks/) | Split PTY decoding from prompt state, SSH transport from operations, and hook configuration from storage. Shared shell quoting. Passed 42 focused Linux tests, Clippy and formatting checks. SSH used local fixtures. macOS and real SSH remain unverified for this pass. |
| 15 | [Settings Core](../crates/rakit-core/src/settings/) · [Terminal Attachments](../crates/rakit-app/src/pane/attach/) · [Database Grid](../crates/rakit-app/src/database/grid/) | Split settings parsing, writes and recovery. Separated agent detection, bar, clipboard and uploads. Extracted grid navigation, header and rows. See the verification notes below. |
| 16 | [Database Wizard](../crates/rakit-app/src/database/wizard/) · [Workspace](../crates/rakit-app/src/workspace/) · [Explorer](../crates/rakit-app/src/explorer/) | Named the wizard steps and separated driver selection, setup, review and engine-specific work. Split shortcut bindings, notifications, tab actions and panel synchronization. Separated Explorer root changes, listings, navigation, search, Git marks and file actions. |
| 17 | [Explorer View](../crates/rakit-app/src/explorer/view/) · [Terminal Selection](../crates/rakit-app/src/pane/select/) · [Docker Detail](../crates/rakit-app/src/docker/detail/) | Split Explorer tree, keyboard, results and menu code. Separated pointer handling, tokens, paths and row highlights from selection ranges. Moved composer pairing into its own module. Split Compose projects, containers and overview rendering. Cancel stale container reads and reset visibility on exit. |
| 18 | [Agent Dashboard](../crates/rakit-app/src/workspace/dashboard/) · [PostgreSQL Edit](../crates/rakit-core/src/database/postgres/edit/) · [SSH Core](../crates/rakit-core/src/ssh/) · [Git commit action tests](../crates/rakit-terminal/src/git/tests/commit_actions/) | Separated session observation, filters and rendering. Split PostgreSQL access checks, validation and writes. Separated SSH models, persistence, credentials and suggestions. Consolidated Git fixtures and grouped tests by scenario. |
| 19 | [History privacy](../crates/rakit-core/src/history.rs) · [Docker](../crates/rakit-app/src/docker/lifecycle.rs) · [Agent Inbox](../crates/rakit-app/src/workspace/dashboard/tests.rs) · [Sticky headers](../crates/rakit-app/src/pane/block_tools.rs) | Filter recognized agent commands and credentials. Clear sensitive Docker details and cancel late Inspect results on navigation. Test live and stopped Inbox targets. Respect the global sticky setting on keyboard actions. |
| 20 | [Shared close control](../crates/rakit-app/src/ui/buttons.rs) · [Grid reads](../crates/rakit-app/src/database/loading.rs) · [PostgreSQL errors](../crates/rakit-core/src/database/postgres/query/errors.rs) · [Watcher](../scripts/live-rebuild.zsh) | Share compact close controls, page parameters and common server errors. Forward the legacy watcher to the isolated development target. |
| 21 | [Checks](../.github/workflows/check.yml) · [Contributing](../CONTRIBUTING.md) · [Security](../SECURITY.md) | Added a Linux and macOS workflow, issue and pull request templates, isolated macOS tests and a Linux SFTP test prerequisite check. |
| 22 | [License](../LICENSE) · [Notices](../scripts/notices) · [README](../README.md) | Applied AGPL-3.0-only to every workspace crate, retained source credits, bundled notices and added a GPUI screenshot from an isolated Linux profile. Verified a local publication snapshot. |

### Pass 15 verification

- **Settings** — Reproduced partial writes and invalid override replacement before the fix. Tested invalid and oversized files, dangling links, failed mixed saves and reset rollback. [Storage limits](data.md) include a possible interruption between file replacements.
- **Attachments** — Reproduced ordinary uploads following a final symlink. Image and file uploads now share bounded reads and reject that link. Covered batch limits, local SFTP cancellation and delivery after session replacement. The agent bar uses shared action buttons.
- **Grid** — Reused the shared row selector with accessible labels and a mixed header state. The headless SQLite test selects and clears filtered rows while preserving a hidden selection.
- **Checks** — 29 focused Linux tests passed across the app, core, SSH and terminal crates. Clippy with warnings denied, rustfmt and whitespace checks passed. Windowed macOS, assistive technology and live SSH checks remain open.

### Pass 16 verification

- **Database Wizard** — Tested SQLite file selection, Enter, returning from review, connection testing, saving and filtered grid selection. Tested PostgreSQL setup, connection testing, returning from review, saving without remembering the password, clipboard and CSV export against an isolated PostgreSQL 17 container.
- **Workspace** — Verified shortcut rebinding, page switching, a delayed close event, long-command notification thresholds, tab ordering, pane geometry and preview drag and restore.
- **Explorer** — Switched from a local folder to an SSH context without a tools channel and back to a different local folder while work was pending. Confirmed cancellation of stale results without cancelling the upload flag.
- **Checks** — 19 focused Linux tests passed with no skips. Clippy with warnings denied, rustfmt and whitespace checks passed. Live SSH and windowed macOS checks remain open.

### Pass 17 verification

- **Explorer View** — After switching roots, focused the tree and used End and Left to select the new file and its parent. Tree rendering and keyboard navigation share the same visible entries.
- **Terminal Selection** — Tested a backward drag across UTF-8 text, a soft wrap and a blank line. Checked selected text after a scroll request and tested highlight clipping at row boundaries.
- **Docker Detail** — Used a stand-in Docker CLI to verify cancellation when switching or closing containers and cleanup of command and environment details when a refresh removes the selected container.
- **Checks** — 35 focused Linux tests passed with no skips. Clippy with warnings denied, rustfmt and whitespace checks passed. Windowed macOS, live SSH and a real Docker daemon remain unverified for this pass.

### Pass 18 verification

- **Agent Dashboard** — Six Dashboard and SSH workspace tests passed. Simulated agents exercised filter reset after exit, stale navigation, focus on the remaining pane, and cleanup of Git jobs and subscriptions.
- **PostgreSQL Edit** — Four tests passed, including an isolated PostgreSQL 17.12 run. Checked input limits, locked columns, stale rows, rollback, deferred constraint failures and connection loss around commit.
- **SSH Core** — Nine tests passed using temporary profiles and in-memory credentials. Checked stored host order, legacy references, failed saves, endpoint binding and input validation. The profile format is unchanged.
- **Git commit actions** — 38 tests passed in temporary repositories using real Git. Split root squash and fixup from rebase conflict recovery. Verified cancellation of the signing process group, ignored files, rewording, stash locks and linked worktrees.
- **Checks** — 57 focused Linux tests passed. Clippy with warnings denied covered all targets of the three changed crates. Formatting and whitespace checks passed. Windowed macOS, live CLI agents, live SSH and PostgreSQL over TLS remain unverified for this pass.

### Passes 19–22 verification

- **History** — Synthetic markers stayed out of SQLite. Checked legacy rows, imported commands, aliases, custom agents and normal recall. Filtering is pattern-based. [History privacy](data.md#command-history-privacy) explains the limits.
- **UI and Docker** — Verified split restoration separately from simulated Agent Inbox navigation. Tested Ctrl+S with the global setting enabled and disabled. Mock Docker tests covered exit, minimize, timeout, list loss and late Inspect results.
- **Local checkout** — Cloned `8c53ab1` locally and applied the tracked diff and untracked sources in that separate clone. Rebuilt the workspace crates with cached dependencies and the host’s native XKB library link. The Linux install checks, rustfmt, workspace Clippy with warnings denied and whitespace checks passed.
- **Tests** — 692 passed with six ignored by default. Five more passed separately, including the animation rendering test, three tests using PostgreSQL 17.12 over TLS and the local Docker lifecycle test with disposable resources. Kiri discovery remains untested.
- **Publication** — Actionlint passed. Gitleaks findings in local Git history and the candidate changes matched synthetic test fixtures. All six manifests reported AGPL-3.0-only. Staging tests used a placeholder executable and simulated codesign to compare the Debian and macOS notices. Native signing, distribution archives and hosted checks remain open.

## Fresh checkout validation

On December 30, 2026, a separate local clone checked out `bc3755460a94c82ef1c63bdc06ae83e1e138d3b7` on Ubuntu 22.04 with Rust 1.100.0. The checkout was clean before and after testing. The build started without a `target` directory or copied build artifacts. A local symlink in `target/agent/native` pointed to the installed `libxkbcommon-x11.so.0` because this host lacked the development symlink. Tests used temporary profile and shell configuration directories.

- **Workspace** — `scripts/doctor-linux`, `scripts/test-linux`, rustfmt and Clippy across all targets with warnings denied passed. `scripts/cargo-agent test --workspace --locked --no-fail-fast` passed 692 tests and skipped six by default.
- **Additional tests** — Five of the six passed separately. They covered animation rendering, the PostgreSQL wizard, copy and CSV export, backend edits on PostgreSQL 17.12 over TLS, and a local Docker lifecycle with disposable resources. In total, 697 distinct tests passed and none failed. Only `discover_kiri_from_desktop` remains untested. It requires Kiri and a desktop PATH without another Docker CLI.
- **Repository** — Git integrity and whitespace checks, Actionlint, all 447 local documentation links, workspace license declarations and the generated notices passed inspection. All four Gitleaks matches across 130 commits were synthetic test fixtures.

## Updating this tracker

When starting a pass, mark the active area in the summary. After verification, move completed work from the queue into the next numbered history row, record the checks and any open limits, and refresh the date, counts and next recommendation. Keep unfinished items visible. Record user-facing behavior and verification status in [Features](features.md).
