#!/usr/bin/env zsh
# Rebuild rakit-app on source change and restart the live dev app.
# macOS-compatible: uses polling instead of inotifywait.
set -eu

ROOT=/Users/adit/Workspaces/@personal/rakit-rs
cd "$ROOT"
BIN=target/debug/rakit-app
LOG=".rakit-live.log"
PROFILE=/tmp/rakit-live-profile
MARKER=/tmp/rakit-live-marker

# Kill all rakit-app processes so a fresh build can start cleanly.
kill_app() {
  local pids
  pids=$(ps -Ao pid,comm | rg 'rakit-app' | awk '{print $1}')
  if [ -n "$pids" ]; then
    kill $pids 2>/dev/null || true
    sleep 0.5
  fi
}

# Start the live app with an isolated dev profile.
start_app() {
  mkdir -p "$PROFILE/zsh"
  env RAKIT_DATA_DIR="$PROFILE/data" ZDOTDIR="$PROFILE/zsh" \
    "$BIN" >/dev/null 2>&1 &
  echo "[$(date +%H:%M:%S)] Started $BIN pid $!" | tee -a "$LOG"
}

# Build once and restart the app if it succeeds.
rebuild() {
  local out
  out=$(cargo build -p rakit-app -j 4 2>&1 | tail -5)
  if [[ "$out" == *"Finished"* ]] || [ -z "$out" ]; then
    kill_app
    start_app
  else
    echo "[$(date +%H:%M:%S)] Build failed, app not restarted." | tee -a "$LOG"
    echo "$out" | head -5 >> "$LOG"
  fi
}

# Initial build
echo "[$(date +%H:%M:%S)] Initial build..." | tee -a "$LOG"
rebuild

# Record the newest source mtime as a baseline for change detection.
touch "$MARKER"

echo "[$(date +%H:%M:%S)] Watching crates/ for changes (poll every 3s)..." | tee -a "$LOG"
while true; do
  sleep 3
  # Rebuild if any .rs file is newer than the marker.
  if find crates -name "*.rs" -newer "$MARKER" -print -quit | grep -q .; then
    touch "$MARKER"
    echo "[$(date +%H:%M:%S)] Change detected, rebuilding..." | tee -a "$LOG"
    rebuild
  fi
done
