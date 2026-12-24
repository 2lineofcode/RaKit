# Scope the local notification relay to ordinary Codex TUI launches in this pane.
if (( ! ${+functions[codex]} && ! ${+aliases[codex]} )); then
  function codex() {
    local _rakit_codex_arg
    local _rakit_codex_home=${CODEX_HOME:-$HOME/.codex}
    if [[ -z ${RAKIT_CODEX_NOTIFY_TOKEN-} || $_rakit_codex_home != "$_rakit_codex_expected_home" ]]; then
      command codex "$@"
      return $?
    fi
    # shortcut: preserve invocations with subcommands, prompts, or explicit overrides until a full CLI parser is needed.
    for _rakit_codex_arg in "$@"; do
      case $_rakit_codex_arg in
        --yolo|--dangerously-bypass-approvals-and-sandbox|--full-auto|--no-alt-screen|--search) ;;
        *) command codex "$@"; return $? ;;
      esac
    done
    local _rakit_codex_help
    _rakit_codex_help=$(command codex --help </dev/null 2>/dev/null)
    if [[ $_rakit_codex_help != *--no-daemon* ]]; then
      command codex "$@"
      return $?
    fi
    command codex --no-daemon -c "$_rakit_codex_notify" "$@"
  }
fi
