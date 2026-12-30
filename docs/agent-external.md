# External sessions in Agent Inbox

RaKit can show local CLI agents running in other applications alongside agents in RaKit panes. Tracking and external notifications are independent opt-ins. Both default to off.

## Setup

1. Open a normal profile and go to **Settings → Terminal → Agents**. Turn on **Track agents outside RaKit**.
2. Choose **Install hooks** for each agent you use, including agents with hooks installed before external tracking was added. The installer replaces RaKit's old commands. It leaves unrelated hooks in place. Restart the agent. For Codex, review and trust the hooks in `/hooks`.
3. Optionally enable **External agent notifications** for requests for input, completed turns and failures. The **Agent notifications** switch controls RaKit panes separately. When RaKit is active it shows a toast, otherwise it requests a system notification.
4. Press **Option+A** or enter `agents:` in the Command Palette. An existing external agent appears on its next hook event.

Shell hooks require `/usr/bin/nc` with Unix socket support. On Ubuntu install `netcat-openbsd` and check that `/usr/bin/nc` selects it. Linux sessions must share the same absolute `XDG_RUNTIME_DIR`. Amp uses Node's socket API.

## Development profile

1. Stop any existing watcher and app before running `make run-isolated`. Keep that watcher running.
2. Enable **Settings → Terminal → Agents → Track agents outside RaKit**. Optionally enable **External agent notifications**. Open Agent Inbox.
3. In another terminal in this checkout, run one of the following commands. Use separate terminals to see both agents at once.

```sh
scripts/dev-agent claude
scripts/dev-agent codex
```

The launcher needs Python 3, the selected CLI on `PATH` and the same `nc` support as normal shell hooks. It preserves the current directory and forwards additional arguments. For a different isolated profile, set the same absolute `RAKIT_DATA_DIR` for RaKit and the launcher.

RaKit writes two hook templates in the isolated profile's private `agents/` directory. The launcher checks the listener, creates a temporary `CLAUDE_CONFIG_DIR` or `CODEX_HOME` there and removes it when the CLI exits. It clears inherited pane markers and leaves your normal CLI files untouched. Review and approve the RaKit hooks in `/hooks` on each Codex launch. A fresh CLI configuration may also require sign-in or workspace trust. As with any CLI invocation, the agent still has access to the working directory and inherited environment. Use a disposable project and test account. After a forced launcher termination, a temporary directory may remain.

## Using Agent Inbox

When RaKit detects a local or tracked external agent, **Agent Inbox** appears on the right of the composer’s folder and branch row. The badge counts only agents waiting for input and disappears at zero. Click the button to open the searchable list above it. When the composer is hidden, use **Option+A** (**Alt+A** on Linux) or the Command Palette.

Agents waiting for input appear first. Type after `agents:` to search the displayed name, status or location. RaKit sessions show their tab and pane numbers and the tab title. External entries show the source application or **Outside RaKit**, plus the working directory when available.

Select an entry with the arrow keys and Enter or click it. For RaKit panes, selection switches to the agent's tab and focuses its pane. On macOS and Linux X11, selecting a recognized external application requests focus for that app. The desktop decides which window receives focus. RaKit cannot select a specific tab in another application. Press Escape or **Option+A** to dismiss the list.

External agents cannot receive context from RaKit. Disabling tracking clears external entries and stops the listener. It leaves installed hooks and running agents alone.

## Event delivery and privacy

[Shell hooks](../crates/rakit-terminal/src/agent/hooks/config.rs) discard standard input. Inside RaKit, hooks and the [Amp plugin](../crates/rakit-terminal/src/agent/amp.ts) use the pane token and TTY. Only local hooks with no pane token attempt external delivery. **Copy for SSH** keeps the pane-only behavior.

Each connection carries a line of up to 64 bytes, for example `v1;claude;prompt;12345` followed by a newline. The fields are version, agent name, event kind and PID. Shell hooks report the parent PID. Amp reports its own PID. No prompts, responses or conversation IDs are sent. RaKit keeps up to 64 live external sessions in memory.

| Platform | Unix socket |
| --- | --- |
| macOS | `~/Library/Application Support/RaKit Native/agent.sock` |
| Linux | `$XDG_RUNTIME_DIR/rakit/agent.sock` |
| Isolated profile on either platform | `$RAKIT_DATA_DIR/agents/agent.sock` (default `target/dev-profile/agents/agent.sock`) |

The [listener](../crates/rakit-terminal/src/agent/external.rs) requires a private directory owned by the current user. It checks peer credentials and process ancestry, derives the working directory from the process and uses agent, PID and process start time as the identity. A reset such as `/clear` keeps the same card. Every five seconds while sessions exist, the listener checks for exited processes. It keeps no session history or on-disk event queue.

## Limitations and troubleshooting

- Events while RaKit is closed are lost. A sandbox, missing hook trust or a launcher that skips user hooks can prevent delivery. Check the hook installation and restart the agent.
- If the listener cannot start, check the socket directory owner and permissions (0700) and whether another instance owns the socket. Toggle tracking off and back on after resolving the problem.
- An app launched from a RaKit pane can inherit the pane token and keep reporting to that pane. Remote agents started outside RaKit are outside the scope of tracking.
- Status depends on [provider events](../crates/rakit-terminal/src/agent/hooks/events.rs). Claude Code cancellation may leave **Running** until the next event. Codex reports interrupts. Amp and Antigravity do not report requests for approval.
- A terminal multiplexer or an intermediate launcher can obscure the source application. Wayland sessions display source labels without activation. Window managers can decline focus requests.
