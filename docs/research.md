# Framework research

**Historical snapshot · 24 December 2026.** At the time, RaKit meant the Tauri application and `rakit-rs` meant the native project now called RaKit. The team selected GPUI in [D1](decisions.md). This archive preserves the versions, observations, and open questions behind that choice. Use the [benchmark protocol](benchmark.md) for current release work.

## Frameworks at the time of the study

| Capability | CPUI 0.4.3 | GPUI 0.3.0 with GPUI Kit 1.1.0 |
| --- | --- | --- |
| Origin | DEEIX-AI, developed independently of GPUI | Zed Industries, Kit by Longbridge |
| Rendering on macOS | CPU, immediate mode, IOSurface | GPU via Metal, retained elements |
| Adoption | About four weeks old, used by Winc | Used by Zed |
| Contributors | One dominant contributor with 189 commits, next highest 23 | Zed team and community |
| API stability | Frequent changes | Pre-1.0, about 45 pending change notes on `main` |
| Minimum Rust observed | 1.89 | 1.100, because `drop_guard` was unstable on 1.99.1 |
| License | Apache-2.0 | Apache-2.0 |
| Terminal cells | Dedicated `cell_ascii_run` and ligatures | General `shape_line` with fixed cell widths |
| Code editor | Text area with highlighting | Tree-sitter and completion |
| Tabs, splits, docking | Splits only | Dock with persistent layouts |
| Virtual tables | Yes | Yes |
| Markdown | Winc implements its own | Included |
| Non-activating Quake panel | Unavailable | `WindowKind::PopUp` |
| Window blur | Unavailable | Available |
| Tray and global shortcuts | `cpui-desktop` | Requires an adapter |
| Headless UI tests | `cpui-test` | `test-support` |

## Prototype measurements

Two small applications used identical terminal workloads. Each held nine 74 × 22 Alacritty grids with 10,000 lines each. Four panes were visible in a 1200 × 740 window. The test machine was an 8 GB M1 MacBook Pro with a 60 Hz display. Rust 1.100 release builds ran in C–G–G–C–C–G order. Values are medians of three runs per application. The original notes did not record prototype commit IDs.

| Phase | Metric | CPUI | GPUI |
| --- | --- | ---: | ---: |
| Idle | Footprint | 191 MB | 229 MB |
| Idle | CPU, one core | 0.0% | 0.3% |
| Four panes printing five lines per frame | Footprint | 218 MB | 236 MB |
| Output | CPU | 41% | 27% |
| Output | Frame interval p95 | 17.7 ms | 17.2 ms |
| Typing in one pane | CPU | 26% | 24% |
| Typing | Frame interval p95 | 17.3 ms | 17.1 ms |
| Scrolling one pane three lines per frame | CPU | 26% | 26% |
| Scrolling | Frame interval p95 | 17.2 ms | 17.2 ms |
| Entire run | Peak footprint | 218 MB | 242 MB |
| Build | Binary size | 4.4 MB | 7.2 MB |

Both prototypes sustained 60 fps. During activity, WindowServer used about 42–48% of one core for either application.

### Grid memory

The grids alone used 161 MB in the first configuration. Subtracting that figure from idle footprint left about 30 MB for CPUI and 68 MB for GPUI.

| Nine grids | Memory |
| --- | ---: |
| 74 columns, 10,000 lines | 161 MB |
| 120 columns, 10,000 lines | 287 MB |
| 120 columns, 20,000 lines | 572 MB |

Lines containing 10 and 70 characters used the same memory at a fixed width. That observation prompted a separate [scrollback decision](decisions.md) and predates the compact storage implementation.

### Limits

Output came from inside the process. The test omitted PTYs, shells, and trackpad input. It counted frame intervals inside the application and did not measure key-to-pixel latency. Neither renderer had been optimized. The 60 Hz display could not reveal 120 Hz issues. The study did not run a controlled comparison against the original RaKit.

### GPUI Kit examples

Each bundled Kit 1.1.0 example ran once in release mode. Measurements were taken eight seconds after launch without interaction.

| Example | Footprint | Stripped binary |
| --- | ---: | ---: |
| `hello_world` | 44 MB | 53 MB |
| Code editor | 91 MB | 81 MB |
| Dock with several panels | 105 MB | 77 MB |

The team estimated 90–105 MB for a full Kit UI before adding terminal grids. The Tauri bundle occupied 39 MB. Constant data accounted for 38 MB of `hello_world`. The study proposed inspecting that data and testing feature flags. Building the three examples for the first time took 11 minutes.

## Visual reference

[Winc](https://github.com/DEEIX-AI/Winc) demonstrated a substantial CPUI application with terminal, Git, SSH, and Markdown features. Its vendor reported 95 ms to first frame, 35 MB with a 100 MB file open, and a 7.83 MB binary. These claims were not independently verified.

Winc implements its editor, Markdown, and diff components in its own GPL-3.0 crates. CPUI alone would not supply them. The card layout and other visible patterns informed RaKit's [design](design.md).

## Observation of the former Tauri application

A single uncontrolled observation was made about two hours after launch with one SSH session.

| Process | Recorded `phys_footprint` |
| --- | ---: |
| rakit | 106 MB |
| WebKit WebContent | 306 MB |
| WebKit GPU | 48 MB |
| WebKit Networking | 7 MB |
| **Reported total** | **466 MB** |

The individually rounded values sum to 467 MB. The study attributed about 77% to WebKit. An earlier AppKit/Metal experiment reported 151–161 MiB peak RSS for the main process with 16 PTYs. The metrics and process coverage differ, so the results cannot be compared directly.

## Risks identified during selection

| Risk at the time | Source | Proposed check |
| --- | --- | --- |
| Additional 18 ms key-to-screen latency at 120 Hz | [#209](https://github.com/zed-industries/gpui/issues/209), [#682](https://github.com/zed-industries/gpui/issues/682) | Phase 0 with a 120 Hz display if available |
| Misplaced IME candidate window in terminals | [#165](https://github.com/zed-industries/gpui/issues/165) | Phase 0 |
| Google Japanese Input crash | [#160](https://github.com/zed-industries/gpui/issues/160) | Phase 0 |
| IME in a non-activating panel | [#134](https://github.com/zed-industries/gpui/issues/134) | Phase 2 before Quake |
| Pre-1.0 API churn | Release notes | Pin versions and schedule upgrades |
| Kit lagging behind GPUI | Kit pinned GPUI 0.3.0 | Check compatibility at each upgrade |

## Other options considered

| Option | Reason for passing |
| --- | --- |
| Community fork `gpui-ce` | Smaller project, while Kit followed official GPUI |
| `gpui-terminal` 0.1 | Older, with fewer capabilities than RaKit's engine |
| Direct AppKit/Metal | Previous work showed the cost of building every UI component |
| Reusing Winc source | GPL-3.0 and the project's visual-reference-only policy |

## Sources

- [CPUI repository](https://github.com/DEEIX-AI/cpui), [website](https://cpui.io), and [Winc](https://github.com/DEEIX-AI/Winc). The vendor's 28 MB idle claim used an 800 × 600 window on an M4 Pro. Its comparison used GPUI 0.2.2 and could not be reproduced.
- [GPUI](https://github.com/zed-industries/gpui), [GPUI Kit](https://github.com/longbridge/gpui-kit), and [Zed at 120 fps](https://zed.dev/blog/120fps).
- [Dan Luu on terminal latency](https://danluu.com/term-latency/).
- Historical RaKit source and documentation, including the GPUI Local Ports pilot on `experiment/local-ports-gpui` at `07a1ee22`.
