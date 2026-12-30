# External sessions in Agent Dashboard

**Proposal only.** The current [shell hooks](../crates/rakit-terminal/src/agent/hooks.rs) and [Amp extension](../crates/rakit-terminal/src/agent/amp.ts) use a RaKit pane token. The socket, setting and external cards described below are proposed work.

## Goal

Show hook status for Claude Code, Codex and other agents running in iTerm, Terminal.app, VS Code or another local app. Keep existing RaKit pane sessions working as they do today.

This proposal excludes agents on remote hosts connected outside RaKit, sending text to external agents and session history.

## Event flow

```text
agent -> hook (sh)
          |- RAKIT_AGENT_TOKEN present -> OSC to the pane TTY (existing behavior)
          '- token absent -> one line over a Unix socket -> RaKit -> Agent Dashboard
```

## Message format

Each connection would carry one line of at most 64 bytes.

```text
v1;<agent>;<event>;<ppid>
```

Example external branch for a Claude hook

```sh
[ -S "$sock" ] && [ -O "$sock" ] || exit 0
printf 'v1;claude;prompt;%s\n' "$PPID" | /usr/bin/nc -U -w1 "$sock" >/dev/null 2>&1
exit 0
```

- Reuse the existing events (`start`, `end`, `prompt`, `resume`, `blocked`, `done`, `failed`, `cancelled`).
- Discard hook input with `cat >/dev/null`. Never extract prompts, responses or session IDs.
- Get the working directory from the agent process using `proc_pidinfo` on macOS or `/proc/<pid>/cwd` on Linux. This avoids a helper binary and shell-side JSON parsing.
- For Amp, use `node:net` in `amp.ts` and send `process.pid`.

In a macOS experiment with a mock listener, `/bin/sh` sent a message via `nc -U -w1` in about 11 ms. `$PPID` identified the caller. Without a listener the command failed in about 7 ms. The experiment did not cover real agent hooks or Linux.

## Socket

- Use `~/Library/Application Support/RaKit Native/agent.sock` on macOS and `$XDG_RUNTIME_DIR/rakit/agent.sock` on Linux.
- Keep the socket outside `~/Documents/RaKit`. Hooks in other terminals could trigger Documents permission prompts, and Documents may sync.
- Set directory permissions to `0700` and verify the peer UID with `getpeereid` or the platform equivalent.
- Remove a stale socket only if no listener responds. Remove the app's socket on quit.
- Keep the listener off for isolated profiles. Tests supply a separate path.

## Session identity and lifetime

Walk up the process tree from the supplied PID using the same name matching as [agent_named](../crates/rakit-app/src/pane/attach/agent.rs). Ignore mismatches and processes owned by another UID.

Identify a session by agent, PID and process start time. Keep the same card across `/clear`. While external sessions exist, check every five seconds for exited agents and remove their cards even if no `end` event arrived. Keep up to 64 external sessions and a bounded event queue in memory.

## Limitations

| Situation | Expected behavior |
| --- | --- |
| RaKit is closed | Events are lost. Nothing queues on disk. |
| The agent started before RaKit | Its card appears on the next event. |
| A Claude Code turn is cancelled with Esc or Ctrl+C | The card may stay **Running** until the next prompt. RaKit cannot see these keystrokes and Claude Code has no corresponding hook. Codex has an `Interrupt` hook. |
| An agent lacks a permission hook, as with Antigravity | It never enters **Waiting for you**. |
| Another app or a headless process launches an agent | The session appears if the launcher loads user hooks. |
| An app starts from a RaKit pane, for example via `code .` | The app inherits the pane token. As today, its agent reports to the originating pane. |

## Dashboard and settings

Reuse `agent_card` with an **Outside RaKit** badge from `ui::badge` in place of “Tab n · Pane n”. Apply the same status, agent and project filters, search and Git summary. Initially, external cards would be read-only, with no click action, Manage Worktree button, agent inbox entry or notification.

Add **Track agents outside RaKit** to Settings, off by default. Store the switch in a new optional key in `native-settings.json`. Leave the socket closed when disabled.

Updated hook commands would require a one-time reinstall through Settings. Preserve `MARK` so installation replaces older commands without duplicating them.

## Proposed implementation

| Location under `crates/` | Responsibility |
| --- | --- |
| `rakit-terminal/src/agent/hooks.rs` and `amp.ts` | External branch in each hook |
| New `rakit-terminal/src/agent/external.rs` | Listener, parser, process lookup and session registry using `AgentState` |
| `rakit-app/src/workspace/dashboard.rs` | Combine pane sessions and external sessions |
| `rakit-app/src/settings.rs` | Opt-in switch |

The app would own the listener thread and stop it when the user disables tracking or quits.

## Rollout

1. Implement the listener, hooks, setting and read-only cards. Test parsing, size limits, non-agent senders, process exit, stale sockets and hook commands run via `sh` against a test listener.
2. Verify each agent, starting with Claude Code and Codex. Check whether `$PPID` identifies the agent, which process name appears and whether the sandbox permits `nc`.
3. Consider **Waiting for you** notifications, displaying the source app name and focusing that app when a card is clicked.

## Proposed decision

If implemented, add a new entry to [the decision log](decisions.md) extending D22. Today hooks stay silent outside RaKit panes. With explicit opt-in, they would send only the agent name, event type and PID to a local socket. RaKit would neither inspect nor store conversation content.
