# Benchmark protocol

Run the release gate before shipping. Compare RaKit revisions against each other under the same conditions, as specified in [D36](decisions.md#d36-rakit-stands-on-its-own). The historical pilots below do not establish a release baseline.

## Test conditions

- Build in release mode. Record the commit, any local changes, toolchain, and method. Include the app and all its helpers. Exclude the shell and programs running inside PTYs.
- Use the same 8 GB M1 MacBook Pro, internal 60 Hz display, AC power, and nominal thermal state.
- Keep the 1040 × 738 pt window fully visible in front on the same Space.
- Match font and size. Override the [profile defaults](features.md#settings-windows-and-agents) of 1.1× line height and 10,000 lines of scrollback. Set line height to 1×, scrollback to 20,000 lines, window opacity to 100%, and blur to zero. Disable the terminal background, AI, and menu bar item.
- Set `RAKIT_DATA_DIR` to a dedicated absolute temporary directory for each run. See [profile isolation](data.md). Run one instance at a time and report the median and range across at least three runs.

## Scenarios

| ID | Workload | Record |
| --- | --- | --- |
| S0 | Launch one tab and idle for 30 seconds | Time until prompt ready, footprint, CPU |
| S1 | Six tabs, four panes in the active tab, nine PTYs total, full scrollback in every pane, idle | Total footprint, idle CPU, idle frames |
| S2 | S1 with four active panes printing 1,200 lines per second each | CPU, peak footprint, frame intervals |
| S3 | 120,000 ASCII lines, 100,000 ANSI lines, 100,000 Unicode lines, and a `tree` listing of 76,800 files | Elapsed time, CPU seconds, peak footprint, last line visible |
| S4 | Type 100 characters in the composer and 100 in a TUI, first idle and then with output in another pane | Key-to-pixel latency p50 and p95 |
| S5 | Scroll 20,000 lines using trackpad and page jumps, idle and with output in another pane | Frame interval p50, p95, p99 and dropped frames |
| S6 | Switch tabs 60 times, drag a split divider, resize the window | Time to the correct final frame p50 and p95 |
| S7 | From S1, open and close 30 tabs | Return to within 10% of S1 footprint and check for orphan processes |

## Measurement

- **Memory.** Collect `phys_footprint` with `footprint -p` for every included PID. RSS misses compressed memory and misrepresents GPU and IOSurface allocations. At S1 also record columns per pane and estimate grid memory separately. At 20,000 lines the grid can outweigh the UI (D3).
- **CPU.** Sum CPU time deltas from `proc_pid_rusage` and express usage as a percentage of one core. Report WindowServer separately.
- **Latency.** Send events with `CGEventPostToPid` and detect the first pixel change with ScreenCaptureKit. Grant Accessibility and Screen Recording access to the test tools. See [GPUI issue 209](https://github.com/zed-industries/gpui/issues/209). ScreenCaptureKit observes compositor frames, so the measurement excludes the physical display response.
- **Scrolling.** Use ScreenCaptureKit for visible frames. Use internal counters only to diagnose problems.
- **Output.** In the terminal under test, run [the PTY fixture](../scripts/terminal-fixture) separately with `ascii`, `ansi`, and `unicode`. Confirm that `RAKIT_FIXTURE_END` and the corresponding mode appear. Prepare the `tree` workload separately.

The [Swift capture tool](../scripts/latency.swift) and [marker fixture](../scripts/latency-fixture) support latency experiments. The [Phase 0 launcher](../scripts/run-phase0-latency) is a historical two-bundle comparison. It writes settings under a temporary Documents directory but passes a different native profile path. Do not treat its defaults as the release conditions above.

## Release gates

The former relative thresholds in [D9](decisions.md#d9-terminal-status-bar-and-benchmark-thresholds-approved) were retired. S1 idle CPU must stay at or below 1% of one core. S5 p95 frame interval must be at most 17.5 ms. S7 must meet both recovery conditions. Set absolute footprint, latency, and throughput thresholds after the first formal measurement and record the decision.

## Historical results

Formal macOS measurements remain outstanding. The [framework prototypes](decisions.md#d1-choose-gpui-over-cpui) excluded PTYs and shells.

### Linux local terminal readiness, 30 December 2026

A temporary release harness compared `e162d8b` with the local completion catalog and Zsh startup changes on Ubuntu 22.04.5, i7-12700KF, Rust 1.100.0 and Zsh 5.8.1. Each pair alternated build order. Each sample used a fresh isolated RaKit profile, the home directory and a 100 × 36 PTY. Timing began at `Terminal::start` with the workspace's data directory check. The harness polled every 200 µs for the first idle prompt revision, submitted the Zsh builtin `:` and checked for a second idle prompt with exit status zero. This includes the shell, excludes app launch and GPUI rendering, and measures elapsed time only.

Median milliseconds (range) for 21 pairs with the user's login files, Oh My Zsh, Powerlevel10k, NVM and an existing Ubuntu completion cache.

| Interval | Original | Changed |
|---|---:|---:|
| Session start to first prompt | 1736 (1081–1978) | 1541 (832–1929) |
| Session start to completed command | 1866 (1211–2109) | 1567 (860–1957) |
| First prompt to completed command | 131 (128–139) | 26 (26–28) |

With a temporary Zsh configuration defining 3,000 functions and no completion cache, median first prompt time fell from 328 to 143 ms over 11 pairs. With empty user files and no cache it fell from 134 to 126 ms. Ubuntu still runs global completion initialization in both cases.

In separate diagnostic runs of the changed build, temporary startup files sourced the daily configuration with selected NVM lines omitted and the same completion cache available. Removing the explicit `nvm use --silent default` after loading NVM gave a median of 870 ms (781–1060). Skipping both steps gave 180 ms (103–208). Each variant ran seven times. Startup files can change Node version selection, so RaKit leaves those choices to the shell.

#### RaKit lazy NVM follow-up

On the same Linux machine and toolchain, a release harness at `e162d8b` plus the startup, catalog and lazy NVM changes loaded the original login files with the explicit default selection restored. Each run alternated the order of seven pairs of local PTYs, changing only the saved `terminal.lazyNvm` setting in temporary profiles. Time ran from `Terminal::start_local` to the first idle prompt with the same size and polling interval as above. The harness checked NVM load state, Node.js through `env`, and CLI availability. It also switched from Node 26 to 22 and back on the first optimized session of each run.

| Run | Off, median ms (range) | On, median ms (range) |
|---|---:|---:|
| 1 | 1424 (1210–1678) | 368 (366–382) |
| 2 | 1299 (1090–1447) | 108 (106–112) |

The cache experiment below reproduced both timing ranges. These are PTY timings, excluding window rendering and the first explicit NVM invocation. macOS remains unmeasured.

#### Generalized NVM loader comparison

A temporary harness linked the release terminal library at `719e7f0` on the same Linux machine and toolchain. It ran 30 rounds, cycling through all six orders five times. Two arms used equivalent temporary Zsh startup wrappers with the built-in option off. Each restored the normal dot directory before running either the original loader from the previous release harness or the generalized loader from this revision. The third arm used the built-in generalized loader directly. All 90 sessions used the same unmodified user configuration, completion cache, fresh isolated RaKit profiles, 100 × 36 PTY and 200 µs polling interval. After timing the first prompt and successful `:` command, each session verified that NVM was still deferred and `env node -v` returned v26.8.2.

| Loader | First prompt median ms (range) | First prompt p95 ms | Start to completed command median ms |
|---|---:|---:|---:|
| Original wrapper | 108.1 (103.9–391.3) | 391.1 | 134.8 |
| Generalized wrapper | 108.6 (104.8–378.0) | 375.7 | 134.4 |
| Built-in generalized | 109.2 (104.6–389.4) | 384.3 | 135.2 |

The median within-round difference between wrappers was +0.19 ms. All three arms had first-prompt medians near 370 ms in the first ten rounds and 106–109 ms in each subsequent group of ten. The original runs did not record Powerlevel10k cache state. These measurements exclude GPUI rendering, app launch and the first explicit NVM call.

#### Powerlevel10k cache investigation

A follow-up on the same machine and release terminal library at `719e7f0` used the built-in loader and the same PTY timing method. A temporary Zsh wrapper timed startup phases with `EPOCHREALTIME`. The first 98 sessions had a median of 111 ms to the first prompt. The next 22 took 372.5 ms. In both groups the user startup file finished at 56 ms and the next command took 26 ms. The first prompt hooks went from 35 to 295.5 ms. Individual hook timing located the extra work in Powerlevel10k's `_p9k_precmd`. The compiled theme dump disappeared at the transition.

Eight pairs with a temporary `XDG_CACHE_HOME` and a fixed gitstatus cache compared the same shell with and without the Powerlevel10k state dump. Removing only the temporary theme dump raised median readiness from 108 ms (104–113) to 370 ms (361–382). Holding the shell idle for 500 ms after readiness let the theme write its cache for the next session. Rapid submission and teardown can prevent that write.

Powerlevel10k includes `TERM_PROGRAM` in its cache signature. Changing only that identifier in a temporary login file and switching back reproduced a slow first RaKit prompt (361–381 ms) followed by a fast one (106–110 ms) in three trials. This demonstrates one invalidation mechanism. The original benchmark did not establish which process invalidated or rebuilt the cache. Record cache state and allow an idle prompt between runs when measuring warm startup.

#### Separate Powerlevel10k cache

The same Linux release harness compared `719e7f0` with the local Powerlevel10k cache change. Eight paired rounds alternated build order. Each arm ran a simulated second terminal (the original build with a different `TERM_PROGRAM`), two RaKit sessions and the simulated terminal again. Sessions shared an isolated profile and temporary cache root with an existing gitstatus installation and no `GITSTATUS_CACHE_DIR` override. Each prompt remained idle for 500 ms after timing. The harness checked that the original cache root was restored, Node 26 was available, NVM remained deferred and the changed build left the other terminal's compiled dump timestamp unchanged.

| Time to first idle prompt, median ms (range) | Shared | Separate |
|---|---:|---:|
| RaKit after the other terminal | 372.5 (363–384) | 113.0 (108–134) |
| Consecutive RaKit session | 108.4 (107–114) | 113.3 (108–116) |
| Other terminal after RaKit | 372.9 (361–380) | 112.3 (107–116) |

The first session with an empty RaKit cache took 367 ms before the paired rounds. These are PTY timings, excluding GUI rendering and app launch. No macOS run was performed.

#### Empty Powerlevel10k cache with lazy NVM

The Linux release harness at `719e7f0` with separate theme caches compared nine alternating pairs with and without the local NVM segment optimization. Each arm began with a fresh temporary XDG cache and an existing gitstatus installation. The harness submitted `:` immediately after the first idle prompt, verified deferred NVM and Node v26.8.2, and allowed extra sessions for cache generation when needed. Warm samples required a compiled theme dump. The same isolated profile, PTY size and polling interval were used throughout.

| Median elapsed ms (range) | Before | After |
|---|---:|---:|
| Empty cache to first prompt | 373 (362–428) | 210 (198–227) |
| Empty cache to completed command | 400 (388–453) | 236 (225–263) |
| Warm cache to first prompt | 132 (113–149) | 132 (118–141) |

Separate Zsh profiling attributed about 178 ms to the Node cache lookup on a cold prompt and about 64 ms to the Kubernetes context segment. The latter remains enabled. Results exclude GUI rendering and may vary with Node binary size and prompt configuration.

#### Deferred Kubernetes context

On the same Linux host, release builds at `719e7f0` with the separate Powerlevel10k cache and lazy Node version changes compared nine alternating pairs before and after deferring the Kubernetes segment. Each arm used a fresh temporary XDG cache, an existing gitstatus installation, an isolated RaKit profile and the user's Zsh configuration. The harness measured a 100 × 36 PTY from `Terminal::start_local` to its first idle prompt and then submitted `:`. It verified Node and deferred NVM, allowing extra sessions if needed to produce a compiled theme dump before warm measurement. Times exclude GPUI rendering.

| Median milliseconds (range) | Before | Deferred |
|---|---:|---:|
| Empty cache to first prompt | 187 (183–232) | 139 (128–170) |
| Empty cache to completed command | 214 (209–259) | 166 (154–196) |
| Warm cache to first prompt | 125 (109–156) | 119 (110–134) |

A third arm in each round requested the context for a `kubectl get pods` draft without submitting it. From the first composer request to a result (including no configured context) took a median 66 ms (64–72) with an initially empty theme cache and 8 ms (7–8) with a compiled dump. Separate checks used a temporary kubeconfig to verify the returned context and the rendered raw Zsh prompt. No cluster calls were required. macOS remains unmeasured.

### macOS composer Git watcher pilot, 30 December 2026

A temporary release harness used `7d8ce03` plus the local composer Git watcher changes on an 8 GB Apple M1, macOS 26.7.1, battery power, Rust 1.100.0 and Apple Git 2.54.0. Each of three runs paired a watcher and a control against the same fresh local copy of the commit (612 tracked files) with separate temporary profiles. Both read the initial Git summary before measurement. The control then waited without a watcher or prompt events. The harness used the app's file event filter and refresh loop, the release terminal crate and native FSEvents, with a Tokio timer in place of GPUI. It excluded the UI, startup, the file writer and the separate running development app.

Values are medians (ranges). CPU is the percentage of one core over each interval from `proc_pid_rusage` user and system time, including reaped child times converted with `mach_timebase_info`. Memory is `phys_footprint` in MiB, checked with `footprint -p` at idle. Peaks sum the harness and live descendants sampled at nominal 1 ms intervals during edits and 10 ms otherwise. Brief peaks can be missed.

| Workload | Refreshes | CPU (%) | End footprint (MiB) | Observed peak (MiB) |
| --- | ---: | ---: | ---: | ---: |
| Idle, 30 s | 0 | 0.00 | 2.34 (2.33–2.38) | 2.34 (2.34–2.38) |
| 1,000 ignored 4 KiB files under `target/`, 5 s | 0 | 0.34 (0.32–0.36) | 2.47 (2.45–2.50) | 2.52 (2.52–2.53) |
| 9 tracked file saves one second apart, 10 s | 9 | 6.92 (5.94–7.33) | 2.67 (2.53–2.69) | 5.86 (5.75–5.91) |
| 100 saves in one second, 3 s observation | 1 | 2.86 (2.82–2.98) | 2.67 (2.53–2.69) | 5.85 (5.75–5.86) |

The control used 1.72 (1.67–1.75) MiB at idle. The paired idle increase was 0.63 (0.61–0.67) MiB. For separate saves, Git children accounted for 96.2 (96.2–96.6)% of CPU time. The median time from write start to summary delivery was 418 (398–425) ms across runs. The burst produced one refresh with the final count in every run. The measurements cover a single worktree and do not establish full-window S0 or S1 performance.

### Linux terminal pilot, 29 December 2026

Release builds used `5f4e1ca` and the same revision with local changes to the PTY worker, shell decoder, and grid archive. The test ran on an i7-12700KF under x86_64 Linux, XRDP X11 at 50 Hz, in a 1040 × 709 px window with DejaVu Sans Mono 13. Each run used a fresh temporary profile with cursor blink and background disabled. A temporary driver injected XTest input and sampled window pixels with XGetImage roughly every 4 ms. CPU came from user and kernel time deltas in `/proc` across the app and helpers, excluding shells and PTY programs.

The table shows medians and ranges for three local runs before the last short-line optimization. Latency ends at the first pixel change. Scroll figures measure response to individual inputs. Frame pacing, dropped frames, trackpad behavior, and `phys_footprint` still need macOS measurements.

| Scenario | Result |
| --- | --- |
| S0 window detected and Zsh startup marker reached | 368 ms (367–381) |
| S0 idle for 30 seconds | 0.83% (0.67–0.87) of one core |
| S1 idle for 30 seconds, six tabs and nine PTYs after 20,500 lines per pane | 0.93% (0.90–0.93) of one core |
| S3 Enter to color marker after listing 76,800 files with `tree` | 193 ms (191–206) |
| S4 p95 for 100 composer keys, idle / busy sibling | 22.3 ms (22.0–22.3) / 23.7 ms (23.6–24.5) |
| S4 p95 for 100 TUI keys, idle / busy sibling | 22.2 ms (22.2–22.3) / 22.5 ms (22.4–22.8) |
| S5 p95 for 60 wheel steps while idle / Shift+PageUp with a busy sibling | 22.3 ms (21.6–22.3) / 24.3 ms (23.2–24.3) |
| S6 p95 for 60 tab switches | 21.9 ms (21.8–22.7) |
| S7 open and close 30 tabs | Child PID list returned to the original nine after every cycle |

Four window resizes and one divider drag per S6 run changed PTY column counts. The pilot did not verify time to the correct final frame or S7 memory recovery.

#### Final local build comparison

Compilation overlapped some early baseline runs. The following measurements exclude compilation. Baseline runs alternated with an intermediate build, followed by three final runs using the same procedure. Each S3 run used the median of three executions per fixture from Enter to the post-output color marker. Values show medians and ranges across three runs per build.

| Metric | `5f4e1ca` | Final local changes |
| --- | --- | --- |
| S1 idle CPU over 12 seconds (% of one core) | 1.25 (1.25–1.33) | 1.00 (0.92–1.00) |
| S2 CPU over five seconds, four panes × 1,200 lines/s (% of one core) | 36.73 (34.93–38.17) | 35.36 (33.34–35.74) |
| S3 ASCII, 120,000 lines (ms) | 170.1 (167.2–182.0) | 186.8 (184.3–187.9) |
| S3 ANSI, 100,000 lines (ms) | 153.7 (153.0–177.8) | 140.8 (139.5–174.0) |
| S3 Unicode, 100,000 lines (ms) | 207.2 (206.7–209.6) | 165.2 (152.1–174.2) |

ASCII was slower without CPU affinity. To check scheduling effects, the pilot pinned the PTY worker to logical CPU 2 and ran baseline, final, final, baseline, baseline, final with eight executions per run. Median display time changed from 182.6 ms (170.6–188.3) to 179.2 ms (170.3–181.1). Median worker CPU time from `/proc/<pid>/task/<tid>/schedstat` fell from 149.9 to 143.6 ms. The effect on ASCII display time was inconclusive.

### Linux workspace pilot, 29 December 2026

Both release builds used `5f4e1ca` with the local terminal optimizations above. The final build also virtualized the SSH host grid and changed Markdown range lookup in Notes. The test ran on Xvfb at 1440 × 900 with xfwm4 compositing disabled and a 1040 × 738 window. Each fresh profile held 500 synthetic hosts, 200 notes, and a 100,000-row SQLite table. A temporary XTest driver sampled the target area with XGetImage roughly every 4 ms.

Values are milliseconds to the first pixel change, with medians and ranges across three runs. Each scroll run used the median of 24 wheel steps. The filter test typed four digits to leave one host and included the initial filter response. Some early measurements overlapped compilation. The final three runs followed completion of builds and tests.

| Interaction | Initial | Final |
| --- | --- | --- |
| Scroll SSH host grid | 64.3 (47.9–64.8) | 16.2 (14.5–17.7) |
| Filter SSH hosts | 140.5 (115.4–151.3) | 18.2 (17.9–27.2) |
| Open a 3,500-item note of about 56 KB | 136.0 (134.1–137.0) | 95.1 (92.1–95.7) |
| Scroll a long note | 81.0 (81.0–81.2) | 32.8 (31.3–34.3) |
| Scroll the note list with a long note open | 81.0 (79.8–81.0) | 34.3 (32.7–34.7) |
| Double-click a SQLite table until results change, 100-row page | 62.9 (58.4–67.6) | 59.2 (58.0–66.9) |
| Scroll SQLite results | 15.2 (15.1–17.2) | 15.3 (15.2–15.6) |

Final initial responses were 14.1 ms (10.6–20.8) for Network Tools, 13.2 ms (8.8–17.3) for Local Ports, 18.1 ms (13.7–20.5) for System Monitor, and 18.8 ms (14.7–29.1) for Settings. Over five seconds with System Monitor open, the app and observed helpers used 2.6% of one core (2.6–3.0%). Short-lived processes between samples may have escaped detection. The pilot did not time network data collection to completion.

Notes still laid out every line. Scrolling a long note took roughly twice as long as scrolling SQLite results. The pilot covered local Linux interactions only. It did not exercise live SSH, SFTP, PostgreSQL, AI, or macOS memory accounting.
