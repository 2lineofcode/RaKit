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

### macOS local terminal readiness, 30 December 2026

Release builds at `a22e526` (includes `ce9c98e`) and the same revision with local Zsh catalog, theme detection and TTY lookup changes. Apple M1 MacBook Pro, 8 GB, macOS 26.7.1, battery, Rust 1.100.0 and system Zsh 5.9. The harness ran natively on arm64. System Zsh is universal, and the installed mise, Node and gitstatus executables have arm64 code. No Rosetta transition was needed for these tools. This is a latency pilot, outside the AC-powered release gate.

All cells give **median / p95 / min / max in milliseconds** over 20 sessions per build and condition. The p95 is the 19th sorted observation. Each PTY pair ran consecutively, reversing build order across rounds. The temporary release harness used the home directory, a minimal launch environment with system PATH, isolated RaKit data, a 100 × 36 PTY and the workspace's data directory check. It polled every 200 µs from `Terminal::start_local` until the decoder published an idle prompt, submitted `:` immediately and required a new idle revision with status zero. This includes the cost of delivering and decoding the catalog. No shell output was recorded. These PTY measurements exclude app startup, window rendering and human input.

The final daily comparison below reached **173.81 ms warm** and **180.01 ms cold** with the existing completion dump. Without a dump it took **392.02 ms**. Warm readiness missed the 150 ms target. The daily shell control alone took 153.69 ms. Cold p95 increased for completed commands and for readiness with an empty completion dump.

#### Local PTY comparison

Cold means a fresh profile and XDG cache with access to the existing gitstatus executable. Warm reuses a separate primed profile and cache per arm. Neither flushes the OS page cache nor removes user caches. The daily configuration uses Antigen's own existing completion dump outside XDG. The separate completion experiment below isolates that cost. Empty uses an empty user dot directory with macOS global startup files. The theme fixture loads the installed Powerlevel10k theme and user theme settings directly, without the daily plugin manager. Warm theme runs required a compiled dump after an idle priming session.

| Zsh configuration | Build | First idle prompt | Start to successful command | Prompt to successful command |
|---|---|---:|---:|---:|
| Daily warm | Before | 185.08 / 206.35 / 182.29 / 229.66 | 225.03 / 247.28 / 221.40 / 270.88 | 39.07 / 45.00 / 38.43 / 51.41 |
| Daily warm | After | 174.80 / 190.92 / 171.69 / 191.26 | 208.58 / 225.23 / 202.77 / 290.49 | 31.70 / 43.77 / 30.57 / 117.74 |
| Daily cold | Before | 191.81 / 226.18 / 186.49 / 314.90 | 232.72 / 270.32 / 225.43 / 359.35 | 40.47 / 46.06 / 38.19 / 46.14 |
| Daily cold | After | 180.12 / 192.17 / 171.49 / 204.88 | 211.67 / 225.38 / 202.49 / 238.37 | 31.94 / 34.25 / 30.95 / 35.94 |
| Empty warm | Before | 24.90 / 26.15 / 23.02 / 37.26 | 25.70 / 26.94 / 23.82 / 38.30 | 0.79 / 1.04 / 0.77 / 1.07 |
| Empty warm | After | 20.10 / 21.66 / 19.21 / 21.71 | 20.76 / 22.19 / 19.73 / 22.51 | 0.52 / 0.80 / 0.51 / 0.82 |
| Empty cold | Before | 24.85 / 26.77 / 22.71 / 28.12 | 25.72 / 27.79 / 23.54 / 28.90 | 0.79 / 1.04 / 0.77 / 1.09 |
| Empty cold | After | 19.87 / 21.14 / 18.49 / 30.78 | 20.49 / 21.66 / 19.02 / 31.31 | 0.53 / 0.78 / 0.51 / 0.80 |
| Theme warm | Before | 65.66 / 77.37 / 62.77 / 78.52 | 71.49 / 84.48 / 68.60 / 84.66 | 5.88 / 6.25 / 5.74 / 7.29 |
| Theme warm | After | 59.88 / 76.11 / 55.11 / 101.49 | 64.41 / 80.65 / 59.63 / 106.45 | 4.54 / 5.25 / 4.38 / 5.78 |
| Theme cold | Before | 95.41 / 108.23 / 91.18 / 114.26 | 101.37 / 114.13 / 96.98 / 120.30 | 5.83 / 6.57 / 5.68 / 6.61 |
| Theme cold | After | 89.31 / 94.92 / 85.54 / 122.87 | 93.78 / 99.53 / 89.98 / 127.44 | 4.51 / 4.74 / 4.40 / 4.89 |

The daily warm median improved by 10.3 ms to ready and 16.5 ms to the completed command. One changed warm command took 117.7 ms after readiness. The median cold prompt met 200 ms with Antigen's cache present. The warm daily result still exceeds 150 ms.

#### Shell controls

A separate 20-round alternating control used `forkpty` with the system login shell, the same dimensions, environment and directory, temporary startup wrappers and a final `precmd` marker. History was disabled before the first input. The daily wrappers restored the home dot directory while sourcing the user files. The control has a different launcher and marker reader, so differences from RaKit include harness overhead.

| Control | First marker | Start to second marker after successful command | Between markers |
|---|---:|---:|---:|
| Empty user files | 14.29 / 17.36 / 13.54 / 17.64 | 14.40 / 17.46 / 13.63 / 17.76 | 0.10 / 0.12 / 0.07 / 0.12 |
| Daily files | 153.69 / 164.86 / 145.62 / 259.56 | 175.04 / 188.38 / 167.10 / 284.21 | 21.25 / 24.65 / 20.62 / 27.67 |

#### Repeat runs and completion cache

After adding a tracing guard and correcting a substring expansion for catalogs above 64 KiB, a second release build repeated the daily comparison. A separate control redirected only the Antigen precmd function's completion dump to the test cache and checked that the dump was created. The cold completion rows include a full rebuild. The warm completion rows reuse that generated dump. They do not clear the plugin manager's own compiled loader. RaKit leaves both compinit and its security checks intact.

| Configuration | Build | First idle prompt | Start to successful command | Prompt to successful command |
|---|---|---:|---:|---:|
| Daily warm | Before | 188.90 / 209.67 / 183.22 / 225.52 | 229.97 / 249.94 / 223.21 / 265.63 | 39.45 / 43.18 / 38.26 / 44.31 |
| Daily warm | After | 173.81 / 190.57 / 170.40 / 218.90 | 206.96 / 222.03 / 202.84 / 253.25 | 32.18 / 39.00 / 30.85 / 42.86 |
| Daily cold | Before | 190.24 / 206.41 / 184.66 / 213.45 | 230.67 / 246.32 / 224.18 / 252.79 | 39.56 / 41.36 / 38.56 / 42.33 |
| Daily cold | After | 180.01 / 203.42 / 172.34 / 296.09 | 211.90 / 262.15 / 203.29 / 329.84 | 31.87 / 40.01 / 30.95 / 86.18 |
| Empty completion dump | Before | 406.69 / 494.63 / 394.45 / 546.83 | 445.88 / 534.40 / 432.84 / 593.99 | 39.20 / 47.71 / 38.39 / 50.59 |
| Empty completion dump | After | 392.02 / 521.36 / 383.60 / 526.38 | 424.65 / 559.15 / 415.82 / 561.56 | 31.96 / 35.19 / 30.77 / 37.79 |
| Reused completion dump | Before | 186.70 / 224.06 / 180.35 / 225.91 | 226.41 / 266.70 / 218.60 / 281.57 | 40.10 / 46.84 / 38.20 / 57.51 |
| Reused completion dump | After | 175.93 / 196.41 / 169.83 / 213.27 | 207.69 / 228.58 / 200.88 / 246.58 | 31.49 / 37.51 / 30.64 / 44.27 |

One additional run overlapped other Rust builds. These figures illustrate scheduling variability on the shared machine. The changed warm tail was worse in this run.

| Concurrent builds | Build | First idle prompt | Start to successful command | Prompt to successful command |
|---|---|---:|---:|---:|
| Daily warm | Before | 233.75 / 287.91 / 189.03 / 296.02 | 283.31 / 350.18 / 229.02 / 380.34 | 46.48 / 84.32 / 38.84 / 96.65 |
| Daily warm | After | 219.27 / 619.50 / 171.70 / 944.66 | 280.35 / 725.59 / 202.71 / 1042.07 | 45.06 / 97.41 / 31.02 / 106.09 |
| Daily cold | Before | 235.10 / 348.44 / 194.22 / 627.06 | 287.05 / 427.44 / 234.59 / 823.66 | 50.77 / 109.90 / 40.37 / 196.60 |
| Daily cold | After | 223.15 / 354.73 / 177.92 / 644.80 | 262.54 / 404.16 / 208.94 / 706.26 | 39.98 / 54.21 / 31.02 / 61.46 |

#### Startup phases

Separate alternating release probes timestamped the PTY worker and Zsh startup files with wall time and `EPOCHREALTIME`. Each row is a duration. The global intervals include the transitions between wrapper files. The catalog interval ends immediately before writing the ready OSC. The totals above use the decoded prompt instead. Probe overhead and separately sampled medians prevent summing the rows to reconstruct a session.

| Phase | Before | After |
|---|---:|---:|
| Synchronous session creation (daily warm repeat, overlaps worker) | 0.06 / 0.07 / 0.05 / 0.08 | 0.06 / 0.09 / 0.05 / 0.11 |
| Open PTY and configure descriptors | 1.47 / 1.72 / 1.37 / 3.31 | 1.50 / 1.89 / 1.27 / 2.56 |
| Prepare files, cwd and command | 1.35 / 1.67 / 1.28 / 2.66 | 1.36 / 1.86 / 1.20 / 1.98 |
| Spawn process | 0.60 / 0.70 / 0.54 / 2.78 | 0.63 / 0.71 / 0.50 / 1.22 |
| Spawn return to user .zshenv wrapper | 5.16 / 6.39 / 4.54 / 9.05 | 5.01 / 6.42 / 4.22 / 6.70 |
| .zshenv | 0.30 / 0.33 / 0.28 / 0.86 | 0.31 / 0.34 / 0.28 / 0.38 |
| Global profile including path_helper | 2.43 / 2.86 / 2.23 / 5.58 | 2.36 / 2.62 / 2.19 / 2.64 |
| .zprofile | 0.20 / 0.24 / 0.18 / 0.50 | 0.19 / 0.24 / 0.17 / 0.46 |
| Global zshrc including locale check | 6.68 / 7.36 / 6.16 / 16.24 | 6.47 / 7.06 / 6.19 / 7.20 |
| .zshrc including theme detection | 93.10 / 108.71 / 89.60 / 174.43 | 91.26 / 98.31 / 85.16 / 131.71 |
| Transition to .zlogin | 0.17 / 0.18 / 0.13 / 0.19 | 0.16 / 0.20 / 0.14 / 0.25 |
| .zlogin before integration | 0.06 / 0.26 / 0.06 / 0.31 | 0.07 / 0.24 / 0.06 / 0.25 |
| Source integration | 6.74 / 7.15 / 6.38 / 7.25 | 3.63 / 3.89 / 3.47 / 3.93 |
| Transition to first hook | 0.12 / 0.16 / 0.08 / 0.16 | 0.08 / 0.11 / 0.06 / 0.11 |
| First precmd hooks before catalog | 52.47 / 58.63 / 50.38 / 59.69 | 53.92 / 62.26 / 50.44 / 64.69 |
| Catalog through write | 17.19 / 17.90 / 16.95 / 21.24 | 9.54 / 9.80 / 9.31 / 10.38 |

An additional 20 sessions with Zsh profiling enabled measured inclusive plugin times through the first precmd. For each family the largest inclusive function time was used. Nested times overlap, including compaudit inside compinit.

| Function or family | Changed build |
|---|---:|
| Antigen | 59.41 / 75.44 / 54.32 / 75.86 |
| mise | 24.41 / 42.81 / 22.81 / 47.31 |
| compaudit | 17.04 / 19.29 / 16.40 / 20.54 |
| compinit | 26.30 / 29.30 / 25.53 / 33.26 |
| Autosuggestions | 10.86 / 13.64 / 10.50 / 14.49 |
| Syntax highlighting | 3.79 / 4.62 / 3.64 / 6.02 |

In the separate Powerlevel10k fixture, Zsh profiling at the first preexec measured `_p9k_precmd` at 49.39 / 56.64 / 45.38 / 58.48 ms cold and 18.88 / 23.29 / 17.85 / 24.26 ms warm in the changed build. These 20 alternating pairs used the same cache rules as the theme comparison.

#### Scope and compatibility

The session allocates its grid and bounded channels before returning. The PTY worker validates the data directory and cwd, creates the PTY, writes integration files and launches the login shell. New Tab and Split use the same local path. The output observer waits on the channel without a fixed timer. The default RaKit composer can focus and accept draft text before an idle prompt. Submission requires an actual shell cwd and a non-busy shell. No ready marker moved, and no shell or plugin was prestarted.

The catalog now filters arrays in bulk, joins alias pairs once and still cuts oversized catalogs between complete names. Notification setup reuses Zsh's controlling TTY only when stdin identifies the same device, falling back to `tty`. The Powerlevel10k check uses a Zsh pattern for small regular files and retains streaming grep for large files or tracing. These changes add no resident service or cache.

The Linux-specific global completion link does not apply to macOS. Here `/etc/zprofile` invokes `path_helper` and `/etc/zshrc` checks the locale. The login files had no direct Homebrew shellenv, NVM, SDKMAN, pyenv, rbenv or conda loader. The daily session used mise. No NVM selection, Node hashing shortcut or deferred Kubernetes hook was active. The daily prompt had no Powerlevel10k precmd or gitstatus function in either control or integrated runs, despite a theme reference. A separate theme fixture confirmed cache reuse. The local Instant Prompt guards remain enabled. No timings for inactive optimizations are inferred from the Linux measurements.

#### New Tab and Split Pane

A temporary release window at the same revision alternated the original and optimized startup scripts in one process before the history shutdown fix below. The development app was stopped. The isolated window started in the RaKit repository using the daily Zsh configuration and a temporary login wrapper. The driver called the workspace's New Tab and horizontal Split actions, kept the original pane open, closed each new pane after 750 ms and left 250 ms between actions. Each action ran 20 times per variant. History persistence was disabled by profile isolation.

Times start inside the workspace action, excluding keyboard delivery and app launch. ScreenCaptureKit observed a colored marker attached to the focused pane with an editable composer. Only timestamps were retained. The first frame can accept a draft while the shell is still starting. The workspace observer sent `:` through the pane on the first decoded prompt and checked status zero on the next prompt. The event-loop row measures the interval from OSC decoding to the observer. All other rows are cumulative. Values are median / p95 / min / max in ms.

| Milestone | Tab before | Tab after | Split before | Split after |
|---|---:|---:|---:|---:|
| Session returned | 0.28 / 0.32 / 0.21 / 0.37 | 0.28 / 0.35 / 0.12 / 0.37 | 0.21 / 0.32 / 0.07 / 0.34 | 0.21 / 0.33 / 0.10 / 0.38 |
| Pane constructed | 0.41 / 0.49 / 0.30 / 0.57 | 0.41 / 0.53 / 0.17 / 0.56 | 0.33 / 0.46 / 0.12 / 0.52 | 0.34 / 0.54 / 0.17 / 0.65 |
| Composer focus | 0.47 / 0.57 / 0.33 / 0.62 | 0.46 / 0.60 / 0.20 / 0.65 | 0.38 / 0.53 / 0.15 / 0.62 | 0.40 / 0.65 / 0.20 / 0.76 |
| Action returned | 0.47 / 0.59 / 0.33 / 0.63 | 0.47 / 0.62 / 0.20 / 0.66 | 0.39 / 0.54 / 0.15 / 0.62 | 0.40 / 0.66 / 0.21 / 0.79 |
| First render callback | 14.03 / 15.51 / 1.29 / 15.55 | 13.93 / 14.45 / 5.46 / 14.50 | 14.40 / 14.80 / 4.83 / 15.29 | 14.60 / 15.58 / 1.85 / 16.12 |
| First visible composer frame | 37.01 / 55.64 / 24.70 / 56.05 | 36.42 / 54.42 / 27.64 / 54.51 | 36.92 / 38.86 / 29.13 / 43.23 | 36.93 / 54.90 / 26.49 / 56.08 |
| Ready OSC decoded | 232.09 / 248.50 / 197.63 / 349.09 | 218.15 / 239.69 / 194.58 / 240.57 | 228.87 / 234.52 / 195.70 / 235.67 | 216.11 / 224.38 / 187.58 / 233.38 |
| Command submitted | 232.18 / 248.55 / 197.71 / 349.20 | 218.76 / 239.77 / 194.70 / 240.69 | 229.05 / 234.65 / 195.74 / 235.78 | 217.38 / 226.01 / 187.66 / 233.47 |
| Event-loop interval | 0.07 / 0.10 / 0.05 / 0.11 | 0.12 / 1.22 / 0.05 / 1.27 | 0.06 / 1.52 / 0.03 / 1.82 | 0.10 / 1.51 / 0.04 / 8.64 |
| Command completed | 284.20 / 303.70 / 251.74 / 415.22 | 263.63 / 285.05 / 238.10 / 287.62 | 282.33 / 287.52 / 251.06 / 299.74 | 262.04 / 272.32 / 233.60 / 278.66 |

#### Repeated split closure and Zsh history

This follow-up uses the optimized startup scripts in both arms. Only the local shutdown path and history coordination changed. Zsh reads a nonempty history file after `.zlogin` and can save it again on hangup. The default lock is a sibling `.LOCK` symlink. Closing the master during the read or killing Zsh mid-save can leave that lock behind. The next Zsh waits for stale lock recovery before its first prompt. See Zsh 5.9 [startup](https://github.com/zsh-users/zsh/blob/zsh-5.9/Src/init.c) and [history locking](https://github.com/zsh-users/zsh/blob/zsh-5.9/Src/hist.c).

To reproduce it without touching personal history, the temporary login wrapper pointed `HISTFILE` at 18,000 generated lines in a fresh test directory and enabled Zsh history only in that child. The release harness closed an 83 × 34 PTY via `Worker::stop` and `join` when the lock appeared, then started the next session in the same directory. Two independent lanes ran 20 pairs total with alternating order and separate files. This deliberately targets a race and uses minimal user startup files. The times do not predict typical daily startup.

| Measure | Before | After |
|---|---:|---:|
| Lock left behind | 20 of 20 | 0 of 20 |
| Close to worker joined, ms | 55.91 / 56.04 / 51.78 / 56.05 | 8.14 / 10.29 / 6.96 / 10.92 |
| Next session ready, ms | 10131.37 / 11157.93 / 9438.06 / 11308.25 | 24.06 / 30.77 / 22.43 / 35.81 |
| Next command completed, ms | 10132.72 / 11158.72 / 9439.07 / 11309.28 | 24.83 / 32.12 / 23.22 / 36.97 |

Waiting only for the initial read still stranded locks in 12 of 20 attempts. The worker now signals cancellation through the private integration directory before checking whether a read is underway. It allows up to 250 ms for the read before closing the PTY, then up to 250 ms for Zsh to exit after hangup. Both waits run on the retiring worker. The normal process and descendant cleanup still runs. RaKit never removes a history lock or switches locking protocols. A stalled filesystem or shell can exceed these bounds.

A separate stress test kept a base session and repeated 120 opens and closes in the repository in one process per build. The first and last 20 waited for readiness. The middle 80 repeated three early cancellations at 30, 90 and 140 ms and one full session. With synthetic history, 41 of 60 completed-session attempts timed out at three seconds before the fix and none after. The changed build took 22.98 / 39.18 / 22.42 / 51.63 ms to ready and 23.77 / 40.23 / 23.22 / 52.97 ms through the command. The censored baseline cannot give an exact median. The daily control with isolated history disabled had zero timeouts and took 175.53 / 200.62 / 169.77 / 256.68 ms to ready and 218.09 / 248.18 / 210.23 / 312.27 ms through the command. These stress runs were sequential. The paired comparison above controls build order.

#### Release window after the history fix

The changed build repeated 40 pairs of horizontal splits in one isolated window, using the daily login files, repository working directory and 50,000 synthetic history entries in a private file. A background observer checked for the Zsh lock every 250 µs. On each of the 40 detections it scheduled closure of the first split on the UI thread. After 70 ms the driver opened the second split, submitted `:` through the pane at the first idle prompt and allowed 800 ms before closing. All 40 second splits returned status zero and the final lock was absent. Detection precedes the UI close callback, so the lock can be released in between. This is a separate workload from the history-disabled window above.

| Milestone from Split action | Median / p95 / min / max, ms |
|---|---:|
| Composer focus | 0.15 / 0.20 / 0.13 / 0.23 |
| First visible composer frame | 35.18 / 48.81 / 25.57 / 55.47 |
| Ready OSC decoded | 194.27 / 198.40 / 187.46 / 230.42 |
| Command submitted | 194.46 / 199.90 / 187.55 / 230.52 |
| Command completed | 239.85 / 245.88 / 233.08 / 291.55 |

Linux was not rerun.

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
