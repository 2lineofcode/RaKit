# Interface design

RaKit opens on the terminal. Tabs, split panes, the composer and command history organize the workspace. Explorer and local previews open alongside the terminal when needed. Keep the active directory and branch easy to reach. System metrics belong in System Monitor and desktop integrations.

This repository defines behavior, shortcuts and information order. Use the [feature inventory](features.md) and [decisions](decisions.md) when resolving a conflict. [Winc](https://winc.si) provides a visual reference for density, spacing and interaction patterns visible in its UI and [manual](https://winc.si/manual/). Its code is GPL-3.0. Do not copy its code, assets, theme names or color values.

## Frame and hierarchy

Use a neutral window frame and rounded content cards. Let the gaps separate Explorer, terminal panes and previews. Keep tabs level with the window controls where the platform allows it. On macOS, leave room for the traffic lights in the leftmost card. Place the slim status bar below the cards, with the working path on the left and feature actions on the right.

Use spacing, weight and surface contrast to group related controls. Reserve the accent for primary actions, focus, selection and enabled toggles. A selected list row normally has a neutral fill. Secondary icons stay quiet until hovered. Keep row actions discoverable from the keyboard.

## Shared measurements

[ui.rs](../crates/rakit-app/src/ui.rs) exports shared controls and defines dimensions. The [control modules](../crates/rakit-app/src/ui/) group related components such as buttons, dialogs, fields and navigation. Use [shortcut hints](../crates/rakit-app/src/ui/shortcuts.rs) to show the current binding in the relevant page context. Values below are logical units before scaling.

| Token or component | Value | Use |
| --- | --- | --- |
| `GAP` | 6 | Window inset and space between cards |
| `CONTROL_RADIUS` | 6 | Buttons, inputs and list rows |
| `CARD_RADIUS` | 10 | Content cards and groups |
| `COMPACT_HEIGHT` | 24 | Header icons, compact tabs and tree rows |
| `CONTROL_HEIGHT` | 28 | Standard buttons, fields and value controls |
| `toggle` | 32 × 18 | Binary setting |
| `popup` | Radius 12 | Floating history and picker surfaces |
| `dialog` | Radius 14, padding 20, gap 12 | Modal frame, with width set by its content |
| Card grids | Padding 16, gap 8 | Responsive cards with a target width of 248 |

For new layouts, prefer spacing steps of 4, 8, 12, 16 and 24. Use 12–16 for content padding and 24 between major groups. The usual hierarchy is a medium 18 title, 13 body text and 12 metadata, descriptions and group labels. Keep group labels in sentence case. Use scaled UI text and Codicons, typically 14 in compact controls and 16 elsewhere.

## Theme roles

Use the [Theme](../crates/rakit-core/src/theme.rs) roles so built-in and community themes share the same hierarchy. Keep palette values out of screen code.

| Purpose | Roles |
| --- | --- |
| Window, content and grouped surfaces | `frame`, `surface`, `card`, `panel` |
| Input, hover, selection and separators | `control`, `control_border`, `raised`, `line` |
| Titles, body text, secondary labels and metadata | `heading`, `text`, `secondary`, `muted` |
| Primary actions, tinted highlights and foreground on the accent | `accent`, `accent_soft`, `accent_contrast` |
| Feedback and terminal cursor | `success`, `warning`, `error`, `cursor` |

Horizontal terminal tabs use the surface color when active unless the theme supplies an `active-tab` color. Rosé Pine and Rosé Pine Moon use the same dark frame behind the header and rounded cards. With an explicit `title-bar` color, idle tabs are transparent. Only manually assigned tab colors add an underline.

Community themes preserve terminal colors (D64). Apply contrast corrections to UI text and accents only. Use explicit toolbar, panel, card, control and hover colors where provided, otherwise derive each missing role from the background and foreground.

Check light and dark themes together. Keep text legible over photos and translucent surfaces. Pair color with a label, icon or other visible cue. Give icon actions tooltips and accessible names. Check focus visibility, keyboard navigation and dismissal as well as pointer interaction.

## Choosing a control

| Need | Shared implementation and behavior |
| --- | --- |
| Actions | `button`, `primary_button`, `icon_button` and `icon_toggle`. Use `compact_close` for tab and dialog close buttons. Prefer one primary action per dialog. Use `tooltip` for hints and `hover_card` for richer tab details. Both use the default GPUI tooltip delay. |
| Text and forms | `text_field`, `form_field`, `form_area` and `text_area_control`. The standard text field changes fill and shows a one-unit accent border on focus. Keep search icons and trailing actions inside the field. |
| Settings | `group`, `toggle`, `toggle_row`, `checkbox` and `value_button`. Keep the label and optional description together, with the control on the right. Disable controls that cannot affect the current configuration. |
| Lists and grids | `list_row` for neutral hover and selection. Use `grid_card` inside `card_grid` or `virtual_card_grid`. Virtualize complete rows so a partial final row keeps the same column widths. |
| Navigation | `page_tabs` and `page_tab` for sections, `segmented` or `icon_segment` for local modes, `sliding_segments` for Git, `document_tab` for preview files. |
| Menus and pickers | [Dropdown](../crates/rakit-app/src/dropdown.rs) uses `menu` and `menu_item`. Use `popup` for history and folder or branch pickers. Anchor the surface near its trigger. |
| Dialogs | Combine `scrim`, `dialog`, `dialog_header`, `dialog_close`, `dialog_field`, `dialog_footer` and `dialog_button`. Put Cancel before the primary action. Route Escape through the safe cancellation path. |
| Layout and feedback | `card`, `resize_handle` and `between_cards` for panes and gaps. Use `badge`, `chip`, `keycap` and `empty_state` for concise feedback and next steps. |

Extend the shared component when a variant is missing. A shared change affects every caller. The [migration inventory](../AGENTS.md#ui-components) tracks remaining local controls, including SFTP breadcrumbs, the Database result grid, and the SSH tunnel host selector.

## Destructive confirmations

Use `ui::confirm_destructive` for a choice between Cancel and an action that stops work, deletes data or discards edits. Name the action and its target, for example **Stop Compose Project**. Keep paths, endpoints and consequences in the detail text. On macOS the helper presents an asynchronous AppKit sheet with the destructive button role. AppKit chooses the button layout from the labels. Escape cancels and Return does not trigger the destructive action. Linux uses the shared themed prompt.

## Screen patterns

### Terminal

- Give each pane a card. In a split, keep headers subdued and make the active pane identifiable. Keep tab labels compact in both horizontal and vertical layouts.
- The workspace menu and tab context menu use the shared popup surface. They keep one keyboard and pointer highlight across commands and tab color swatches.
- An empty, unsplit terminal can show a greeting at the upper left and six read-only shortcut hints at the upper right. Use 11 pt bold uppercase text with normal word spacing and show the username in a shared keycap after the greeting. The greeting, shortcuts and checkbox use 55% opacity. Left-align the IT joke below the greeting in 12 pt italics at about 30% effective opacity. Keep the shared **Don’t show again** checkbox at the bottom right above the composer. Truncate long usernames to keep the hints visible. The command palette aligns shortcuts with their actions.
- RaKit mode uses a floating `composer_card`. Place the Agent Inbox button at the right edge of the folder and branch row while sessions exist. Anchor the Inbox popup above the button at a maximum width of 340 units. Use a warning badge for the waiting count only when positive. Focus adds a subtle accent border and glow with one sweep around the edge. Shell (PS1) places the editor beside an integrated idle prompt. Shell (Raw) leaves editing to the shell. Running CLI agents own their input. See [terminal input routing](architecture.md#input-and-history).
- Terminal AI uses shared chips for **Terminal context** and **Project snippets** and a shared action button for **Send to AI**.
- Keep command blocks and sticky headers readable. Failed blocks get a red edge. A failure after at least five seconds can flash red. Successful commands stay unmarked. Jump actions use floating pills and smooth scrolling.
- Keep grid drawing independent of decorative motion. The [background picker](../crates/rakit-app/src/background.rs) offers Custom Image, 35 ASCII animations and Off. Obsolete choices fall back to the first animation without rewriting the setting. The [animation clock](../crates/rakit-app/src/background/ascii.rs) ticks every 90 ms while active and rests after 30 seconds of inactivity. Hide backgrounds during CLI agent and full-screen sessions.

### Settings, Notes and Database

Settings pairs search and category navigation with grouped controls. Keep input mode under Terminal → Input and agent commands, external tracking, notifications, relay and hooks under Terminal → Agents. Menu bar behavior belongs under General → Menu Bar. The theme drawer uses labeled icon segments for System, Light and Dark.

Notes and Database each arrange navigation and detail in two resizable cards. Notes uses a custom editor for inline Markdown, selection, IME and undo. Database keeps one connection open at a time and groups Data, Properties and ER views in a segmented control. Its connection wizard and editing dialogs share the form controls. The query toolbar uses a value button for the connection selector. Explorer uses shared list rows and an icon toggle for the object filter. The result footer uses the shared dropdown for rows per page and `ui::page_number` for numbered links.

### SSH, Network Tools and Git

SSH Hosts uses virtualized card rows. Port Forwarding uses a responsive grid. Removing a tunnel uses the shared destructive confirmation. The editor keeps a searchable host selector. SFTP has two independently navigable panels. Shared list rows retain grid roles and a separate keyboard cursor. The transfer button applies to the visible selection. Network Tools uses [shared page helpers](../crates/rakit-app/src/network/ui.rs) for toolbars, run actions, statistics, tables and empty states. Keep host suggestions consistent with Explorer selection.

Git Changes displays old and new lines side by side with curves connecting hunks. History can show a unified diff. Keep changes, history and commit actions within the Git dialog. Git commit, branch, pull request and changed-file rows use `ui::list_row`. History uses `ui::badge` for refs and status labels and `ui::action_button` to copy a commit hash. Hunk and review actions use `ui::inline_action`.

A conflicted file replaces the diff with the resolver: Current and Incoming (Base on request) above an editable Result, separated by a resize handle. When the pane is narrower than 640 or the window shorter than 700, the versions and Result take turns behind a segmented control. Unresolved conflicts use `warning`, resolved ones `success`, and the current one a stronger fill.

System Monitor uses [shared menu actions](../crates/rakit-app/src/ui/menus.rs) with a leading icon slot. Disabled actions stay out of keyboard navigation. The menu bar popup uses shared icon and text actions for Close and Open RaKit.

### Docker

Docker uses two `ui::card` surfaces separated by a gap, like Notes and Database. The sidebar uses `list_row` with resource counts. The daemon card slides open and closed over 140 ms unless Reduce Motion is enabled. The card at the bottom shows running and total containers, host capacity and a memory bar when samples are available. The panel-left button beside the title or ⌘B toggles an icon-only sidebar with `icon_segment` and tooltips. Below 820 units the sidebar stays compact and the button disappears. The header shows the current page and context. The footer shows the endpoint and Engine and CLI versions. See D60 for motion.

Dashboard shows CPU and memory capacity cards, status filters with colored dots and the Compose container tree. Filters update the tree in place. Compose projects start collapsed and expand independently. Search shows matching containers automatically. Standalone containers follow without tree lines. Containers lists only standalone containers and links to Compose when all containers belong to projects. Rows show linked published ports, the image without its digest, memory and CPU usage, Restart, Start/Stop/Resume and a ⋯ menu.

Compose connects projects to containers with tree lines. Use filter pills in the toolbar, `ui::outlined` row actions (green Start and red Stop) and a ⋯ menu. Images, Volumes and Networks use tables with checkboxes, tag pills, outlined actions such as Run, Pull and Remove, and a selection bar in the toolbar.

Click a project name to open it or its arrow to collapse it. Click a container row to open its page. On both detail pages, breadcrumbs replace the header title. Keep identity and summary within two lines and place filters or container actions to the right of the underlined tabs. Container properties use two plain columns with monospaced values.

Structure places service cards in columns by startup order. The diagram scrolls from the top left. Compose file uses a read-only editor. Its toolbar shows a lock beside Copy path and omits the full path. Logs wrap by default and use level colors regardless of the output stream. With Wrap off, logs scroll horizontally using `ui::sideways_list`. Inspect uses the same control and replaces the page contents. Back, breadcrumbs and Escape return one level.

## Toasts

Use `ui::Toast` for success, info, warning (`warn`) and error messages. Optional methods include `title`, `dismiss_after` and `sticky`. Toasts appear at the top right below the title bar with a close button. Click anywhere to dismiss or drag to select text for copying (⌘C). Success and info disappear after three seconds and warnings after six. Errors stay until dismissed or resolved.

## Motion

Use [shared transitions](../crates/rakit-app/src/motion.rs) for panels and drawers. Keep movement short and preserve focus. Git dialogs and the macOS menu bar popup combine fading and movement. Quake transitions depend on desktop capabilities, as described in [desktop integration](architecture.md#desktop-integration). Check interruption, dismissal and focus return when changing motion.

## Ideas to revisit after validation

Check existing support before considering tab status via OSC 7501 or OSC 9;4, confirmation for multiline paste outside bracketed paste mode, or automatic forwarding of localhost links opened from SSH.
