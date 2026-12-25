# Adapted from RaKit src-tauri/src/terminal/explorer/remote.sh.
function _rakit_explorer_search() {
  local query=$1 visible_only=${2-} directory item relative candidate needle=$1 depth count=0 scanned=0 size=0 limited=0 stop=0 cursor=0 slot=0 started=$SECONDS
  [ -n "$query" ] && [ "${#query}" -le 256 ] || return 1
  case $query in *[[:cntrl:]]*) return 1;; esac
  unset GLOBIGNORE
  if [ -n "${ZSH_VERSION-}" ]; then
    setopt local_options nonomatch
    unsetopt globdots ksharrays
    needle=${query:l}
  else
    builtin shopt -u dotglob failglob nocaseglob
    builtin shopt -s nullglob nocasematch
  fi
  local -a directories depths
  directories=(.)
  depths=(0)
  while [ "$cursor" -lt "${#directories[@]}" ]; do
    slot=$cursor
    [ -z "${ZSH_VERSION-}" ] || slot=$((cursor + 1))
    directory=${directories[$slot]}; depth=${depths[$slot]}
    cursor=$((cursor + 1))
    [ ! -L "$directory" ] && [ -r "$directory" ] && [ -x "$directory" ] || { limited=1; continue; }
    # shortcut: shell globs expand before the visit cap; the outer worker deadline remains enforced.
    for item in "$directory"/* "$directory"/.[!.]* "$directory"/..?*; do
      [ -e "$item" ] || [ -L "$item" ] || continue
      if [ "$stop" -eq 1 ] || [ "$scanned" -ge 20000 ] || [ "$((SECONDS - started))" -ge 2 ]; then limited=1; break; fi
      scanned=$((scanned + 1))
      if [ -n "$visible_only" ]; then case ${item##*/} in .*) continue;; esac; fi
      [ ! -L "$item" ] || continue
      relative=${item#./}
      case $relative in *[[:cntrl:]]*) limited=1; continue;; esac
      if [ "${#relative}" -gt 8192 ]; then limited=1; continue; fi
      if [ -d "$item" ]; then
        if [ "$depth" -lt 32 ]; then directories+=("$item"); depths+=("$((depth + 1))"); else limited=1; fi
      elif [ -f "$item" ]; then
        candidate=$relative
        [ -z "${ZSH_VERSION-}" ] || candidate=${relative:l}
        [[ "$candidate" = *"$needle"* ]] || continue
        if [ "$count" -ge 500 ] || [ "$((size + ${#relative} + 3))" -gt 60000 ]; then limited=1; stop=1; break; fi
        builtin printf 'f\037%s\036' "$relative"
        count=$((count + 1)); size=$((size + ${#relative} + 3))
      fi
    done
    if [ "$stop" -eq 1 ] || [ "$scanned" -ge 20000 ] || [ "$((SECONDS - started))" -ge 2 ] || [ "$count" -ge 500 ] || [ "$size" -ge 60000 ]; then limited=1; break; fi
  done
  builtin printf 'status\037%s\036' "$limited"
}
