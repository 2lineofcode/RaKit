# Detached Codex hooks need the owned slave device rather than their own /dev/tty.
unset RAKIT_CODEX_NOTIFY_TOKEN RAKIT_CODEX_NOTIFY_TTY RAKIT_AGENT_TOKEN RAKIT_AGENT_TTY
# Zsh already knows its controlling terminal. Verify stdin still points there.
if [[ -t 0 ]] && {
  [[ -n ${ZSH_VERSION-} && ${TTY-} == /dev/* && /dev/fd/0 -ef $TTY ]] && _rakit_codex_tty=$TTY ||
    _rakit_codex_tty=$(command -p tty 2>/dev/null)
} &&
  [[ $_rakit_codex_tty == /dev/* && -c $_rakit_codex_tty ]]; then
  export RAKIT_CODEX_NOTIFY_TOKEN=RAKIT_NOTIFY_MARKER
  export RAKIT_CODEX_NOTIFY_TTY="$_rakit_codex_tty"
  export RAKIT_AGENT_TOKEN=RAKIT_NOTIFY_MARKER
  export RAKIT_AGENT_TTY="$_rakit_codex_tty"
fi
unset _rakit_codex_tty
