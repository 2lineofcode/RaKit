// RaKit status for Amp. The SSH copy only reports to a RaKit pane.
import { lstatSync, writeFileSync } from "node:fs"
import { createConnection } from "node:net"

const local = true

function reporter() {
  const token = process.env.RAKIT_AGENT_TOKEN
  if (local && token === undefined) {
    const mac = process.platform === "darwin"
    const base = mac ? process.env.HOME : process.env.XDG_RUNTIME_DIR
    if (!base?.startsWith("/")) return
    const dir = mac ? "Library/Application Support/RaKit Native" : "rakit"
    const path = `${base}/${dir}/agent.sock`
    return (event) => {
      try {
        const file = lstatSync(path)
        if (!file.isSocket() || file.uid !== process.getuid()) return
        const socket = createConnection(path)
        socket.on("error", () => socket.destroy())
        socket.setTimeout(1000, () => socket.destroy())
        socket.end(`v1;amp;${event};${process.pid}\n`)
      } catch {}
    }
  }
  const tty = process.env.RAKIT_AGENT_TTY ?? ""
  if (!token || !/^[0-9a-f]{32}$/.test(token) || !/^\/dev\/(ttys|pts\/)[0-9]+$/.test(tty)) return
  return (event) => {
    try {
      writeFileSync(tty, `\x1b]777;rakit-notify;agent;${token};amp;${event}\x07`)
    } catch {}
  }
}

export default function (amp) {
  const report = reporter()
  if (!report) return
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
