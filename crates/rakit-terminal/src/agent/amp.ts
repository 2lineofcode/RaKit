// RaKit status for Amp. Outside a RaKit pane it does nothing.
// Frames: rakit-notify;agent;<pane token>;amp;<event>
import { writeFileSync } from "node:fs"

export default function (amp) {
  const token = process.env.RAKIT_AGENT_TOKEN ?? ""
  const tty = process.env.RAKIT_AGENT_TTY ?? ""
  if (!/^[0-9a-f]{32}$/.test(token) || !/^\/dev\/(ttys|pts\/)[0-9]+$/.test(tty)) return
  const report = (event) => {
    try {
      writeFileSync(tty, `\x1b]777;rakit-notify;agent;${token};amp;${event}\x07`)
    } catch {}
  }
  amp.on("agent.start", () => {
    report("prompt")
  })
  amp.on("tool.result", () => {
    report("resume")
  })
  amp.on("agent.end", (event) => {
    report({ error: "failed", cancelled: "cancelled" }[event.status] ?? "done")
  })
}
