# Fixed Changes mutations; requests contain NUL-separated data, never shell code.
function _rakit_git_changes() {
  local git_path=$1 work=$2 action group item_path original record pair x y code message clean root extra count=0 i j found bytes=0 child='' result
  local -a paths groups originals requested_paths requested_groups targets restored removed
  if [ -n "${ZSH_VERSION-}" ]; then setopt localoptions ksharrays; fi
  function _rakit_changes_error() { builtin printf 'changes-v1\n%s\n' "$1"; }
  function _rakit_changes_git() { "$git_path" --no-pager --no-optional-locks --literal-pathspecs -c core.fsmonitor=false "$@"; }
  function _rakit_changes_path() {
    [ -n "$1" ] && [ "${#1}" -le 8192 ] || return 1
    case $1 in /*|.|..|./*|../*|*/../*|*/./*|*/..|*/.|*//*|*[[:cntrl:]]*) return 1;; esac
  }
  exec 6<&0
  IFS= builtin read -r -d '' action <&6 || { _rakit_changes_error invalid; return; }
  case $action in
    stage-all|unstage-all) ;;
    stage|discard|stage-selected|unstage-selected|stash)
      while IFS= builtin read -r -d '' group <&6; do
        IFS= builtin read -r -d '' item_path <&6 || { _rakit_changes_error invalid; return; }
        _rakit_changes_path "$item_path" || { _rakit_changes_error invalid; return; }
        case "$action:$group" in stage:staged|stage:modified|stage:untracked|discard:modified|discard:untracked|stage-selected:modified|stage-selected:untracked|unstage-selected:staged|stash:modified|stash:untracked) ;; *) _rakit_changes_error invalid; return;; esac
        for extra in "${requested_paths[@]}"; do [ "$extra" != "$item_path" ] || { _rakit_changes_error invalid; return; }; done
        requested_paths+=("$item_path"); requested_groups+=("$group")
        [ "${#requested_paths[@]}" -le 500 ] || { _rakit_changes_error limit; return; }
      done
      [ -z "$group" ] && [ "${#requested_paths[@]}" -gt 0 ] || { _rakit_changes_error invalid; return; }
      [ "$action" != stage ] || [ "${#requested_paths[@]}" -eq 1 ] || { _rakit_changes_error invalid; return; };;
    commit)
      IFS= builtin read -r -d '' message <&6 || { _rakit_changes_error invalid; return; }
      [ "${#message}" -le 8192 ] || { _rakit_changes_error message; return; }
      case $message in *[![:space:]]*) ;; *) _rakit_changes_error message; return;; esac
      clean=${message//$'\n'/}; clean=${clean//$'\t'/}
      case $clean in *[[:cntrl:]]*) _rakit_changes_error message; return;; esac;;
    *) _rakit_changes_error invalid; return;;
  esac
  if IFS= builtin read -r -d '' extra <&6 || [ -n "$extra" ]; then _rakit_changes_error invalid; return; fi
  exec 6<&-
  root=$(_rakit_changes_git rev-parse --show-toplevel 2>/dev/null) || { _rakit_changes_error unavailable; return; }
  builtin cd -P -- "$root" || { _rakit_changes_error unavailable; return; }; root=$PWD
  if [ "$action" = stash ]; then
    _rakit_changes_git diff --cached --quiet --ignore-submodules=none -- 2>/dev/null || { _rakit_changes_error stash-index; return; }
  fi
  _rakit_changes_git status --porcelain=v1 -z --untracked-files=all --ignore-submodules=all >"$work/changes-status" 2>/dev/null || { _rakit_changes_error unavailable; return; }
  [ "$(command wc -c <"$work/changes-status")" -le 262144 ] || { _rakit_changes_error limit; return; }
  while IFS= builtin read -r -d '' record; do
    [ "${#record}" -ge 4 ] && [ "${record:2:1}" = ' ' ] || { _rakit_changes_error unavailable; return; }
    pair=${record:0:2}; item_path=${record:3}; original=''
    _rakit_changes_path "$item_path" || { _rakit_changes_error invalid; return; }
    case $pair in *R*|*C*) IFS= builtin read -r -d '' original && _rakit_changes_path "$original" || { _rakit_changes_error invalid; return; };; esac
    case $pair in
      '??') paths+=("$item_path"); groups+=(untracked); originals+=('');;
      DD|AU|UD|UA|DU|AA|UU) paths+=("$item_path"); groups+=(conflicts); originals+=('');;
      *) for j in 0 1; do
        code=${pair:$j:1}; [ "$code" != ' ' ] || continue
        case $code in M|A|D|R|C|T) ;; *) _rakit_changes_error unavailable; return;; esac
        group=modified; [ "$j" -ne 0 ] || group=staged
        paths+=("$item_path"); groups+=("$group"); if [ "$code" = R ] || { [ "$action" = stash ] && [ "$code" = C ]; }; then originals+=("$original"); else originals+=(''); fi
      done;;
    esac
    count=${#paths[@]}; [ "$count" -le 500 ] || { _rakit_changes_error limit; return; }
  done <"$work/changes-status"
  for ((i=0;i<count;i++)); do
    item_path=${paths[i]}; group=${groups[i]}; original=${originals[i]}; found=0
    if [ "$action" = stash ]; then
      case $group in staged|conflicts) _rakit_changes_error stash-index; return;; esac
    fi
    case $action in
      stage-all) case $group in modified|untracked) found=1;; esac;;
      unstage-all) [ "$group" != staged ] || found=1;;
      commit)
        [ "$group" != conflicts ] || { _rakit_changes_error conflicts; return; }
        [ "$group" != staged ] || targets+=("$item_path"); continue;;
      *) for ((j=0;j<${#requested_paths[@]};j++)); do
        if [ "$item_path" = "${requested_paths[j]}" ] && [ "$group" = "${requested_groups[j]}" ]; then found=1; break; fi
      done;;
    esac
    [ "$found" -ne 0 ] || continue
    if [ -d "$item_path" ] && [ ! -L "$item_path" ]; then _rakit_changes_error directory; return; fi
    if [ "$action" = stash ] && [ -n "$original" ]; then _rakit_changes_error invalid; return; fi
    targets+=("$item_path"); bytes=$((bytes+${#item_path}+1))
    if [ "$action" = discard ]; then
      if [ "$group" = untracked ]; then removed+=("$item_path"); else restored+=("$item_path"); fi
    elif [ -n "$original" ]; then targets+=("$original"); bytes=$((bytes+${#original}+1)); fi
  done
  [ "$bytes" -le 65536 ] || { _rakit_changes_error limit; return; }
  # Every explicitly requested file must still have the captured status group.
  case $action in stage|discard|stage-selected|unstage-selected|stash)
    for ((j=0;j<${#requested_paths[@]};j++)); do
      found=0
      for ((i=0;i<count;i++)); do
        if [ "${paths[i]}" = "${requested_paths[j]}" ] && [ "${groups[i]}" = "${requested_groups[j]}" ]; then found=1; break; fi
      done
      [ "$found" -eq 1 ] || { _rakit_changes_error stale; return; }
    done;;
  esac
  if [ "$action" = commit ]; then
    [ "${#targets[@]}" -gt 0 ] || { _rakit_changes_error staged; return; }
    builtin printf '%s' "$message" >"$work/changes-message" || { _rakit_changes_error failed; return; }
  fi
  export GIT_TERMINAL_PROMPT=0
  trap 'case $child in ""|*[!0-9]*) ;; *) builtin kill -KILL "$child" 2>/dev/null; builtin wait "$child" 2>/dev/null;; esac; exit 143' TERM HUP
  case $action in
    commit) "$git_path" --no-pager --no-optional-locks --literal-pathspecs -c core.fsmonitor=false commit --quiet --cleanup=verbatim --file "$work/changes-message" >/dev/null 2>&1 &;;
    stash) _rakit_changes_git stash push --include-untracked -- "${targets[@]}" >/dev/null 2>&1 &;;
    stage|stage-all|unstage-all|stage-selected|unstage-selected)
      if [ "${#targets[@]}" -eq 0 ]; then trap - TERM HUP; _rakit_changes_error ok; return; fi
      if [ "$action" = unstage-all ] || [ "$action" = unstage-selected ] || { [ "$action" = stage ] && [ "${requested_groups[0]}" = staged ]; }; then
        "$git_path" --no-pager --no-optional-locks --literal-pathspecs -c core.fsmonitor=false reset --quiet -- "${targets[@]}" >/dev/null 2>&1 &
      else
        "$git_path" --no-pager --no-optional-locks --literal-pathspecs -c core.fsmonitor=false add -- "${targets[@]}" >/dev/null 2>&1 &
      fi;;
    discard)
      # Pin the physical parent before unlinking; rm -f never removes directories.
      for item_path in "${removed[@]}"; do
        (builtin cd -P -- "${item_path%/*}" && [ "$PWD" = "$root/${item_path%/*}" ]) 2>/dev/null || { case $item_path in */*) _rakit_changes_error directory; return;; esac; }
      done
      if [ "${#restored[@]}" -gt 0 ]; then "$git_path" --no-pager --no-optional-locks --literal-pathspecs -c core.fsmonitor=false restore --worktree -- "${restored[@]}" >/dev/null 2>&1 &
      else child=''; fi;;
  esac
  case $action in discard) [ "${#restored[@]}" -eq 0 ] || child=$!;; *) child=$!;; esac
  result=0; [ -z "$child" ] || { builtin wait "$child"; result=$?; }; child=''
  [ "$result" -eq 0 ] || { trap - TERM HUP; _rakit_changes_error failed; return; }
  if [ "$action" = discard ]; then
    for item_path in "${removed[@]}"; do
      (case $item_path in */*) builtin cd -P -- "${item_path%/*}" && [ "$PWD" = "$root/${item_path%/*}" ] || exit 1; item_path=${item_path##*/};; esac
        command rm -f -- "./$item_path") >/dev/null 2>&1 &
      child=$!; builtin wait "$child"; result=$?; child=''
      [ "$result" -eq 0 ] || { trap - TERM HUP; _rakit_changes_error failed; return; }
    done
  fi
  trap - TERM HUP
  _rakit_changes_error ok
}
