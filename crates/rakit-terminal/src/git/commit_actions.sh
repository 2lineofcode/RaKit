# Fixed commit operations shared by local Git and the owned SSH transport.
function _rakit_commit_action_run() {
  local payload=$1 git_path=$2 work=$3 action head branch ids destination name mode rest current actual id first last parent count=0 line git_item action_pid result_code message_hex decoded pair repo_root rewrite_target affected_path affected_count affected_bytes probe_bytes probe previous_path metadata selection expected operation_paths operation_count
  local -a selected ordered args rewrite_targets
  action=${payload%%:*}; rest=${payload#*:}; head=${rest%%:*}; rest=${rest#*:}; branch=${rest%%:*}; rest=${rest#*:}; ids=${rest%%:*}; rest=${rest#*:}; destination=${rest%%:*}; rest=${rest#*:}; name=${rest%%:*}; mode=${rest#*:}; mode=${mode%%:*}
  function _rakit_commit_git() { "$git_path" --no-pager --no-optional-locks -c core.fsmonitor=false "$@"; }
  function _rakit_commit_error() { builtin printf 'commit-action-v1\n%s\n' "$1"; }
  case $action in context|message|info|compare|patch|checkout|reword|stash-apply|stash-delete|reset|revert|rebase|delete|squash|fixup|branch|tag) ;; *) _rakit_commit_error invalid; return;; esac
  if [ "$action" = context ]; then
    head=$(_rakit_commit_git rev-parse --verify HEAD 2>/dev/null) || { _rakit_commit_error unavailable; return; }
    branch=$(_rakit_commit_git symbolic-ref -q HEAD 2>/dev/null) || branch=-
    builtin printf 'commit-context-v1\n%s\n%s\n' "$head" "$branch"; return
  fi
  while [ -n "$ids" ]; do
    id=${ids%%,*}; if [ "$ids" = "$id" ]; then ids=''; else ids=${ids#*,}; fi
    case $id in ''|*[!0-9a-fA-F]*) _rakit_commit_error invalid; return;; esac
    if [ "${#id}" -ne 40 ] && [ "${#id}" -ne 64 ]; then _rakit_commit_error invalid; return; fi
    selected+=("$id"); count=$((count+1)); [ "$count" -le 10 ] || { _rakit_commit_error limit; return; }
    [ "$count" -ne 1 ] || first=$id
    last=$id
  done
  [ "$count" -gt 0 ] || { _rakit_commit_error invalid; return; }
  metadata=$(_rakit_commit_git log --no-walk=unsorted --no-follow --no-show-signature --no-notes --no-color '--format=%H %P' "${selected[@]}" -- 2>/dev/null) || { _rakit_commit_error unavailable; return; }
  [ "${#metadata}" -le 262144 ] || { _rakit_commit_error unavailable; return; }
  selection=${payload#*:*:*:}; selection=${selection%%:*}
  while IFS= builtin read -r line; do
    expected=${selection%%,*}
    case $line in "$expected "*) ;; *) _rakit_commit_error invalid; return;; esac
    if [ "$selection" = "$expected" ]; then selection=''; else selection=${selection#*,}; fi
  done <<<"$metadata"
  [ -z "$selection" ] || { _rakit_commit_error invalid; return; }

  case $action in
    message)
      builtin printf 'commit-message-v1\n'
      ordered=()
      for id in "${selected[@]}"; do ordered=("$id" "${ordered[@]}"); done
      _rakit_commit_git show --no-patch --no-show-signature --no-notes --no-color --format=%B "${ordered[@]}" --; return;;
    info) _rakit_commit_git show --no-patch --no-show-signature --no-notes --no-color --format=fuller "${selected[@]}" --; return;;
    compare) [ "$count" -eq 2 ] || { _rakit_commit_error invalid; return; }; _rakit_commit_git diff --no-ext-diff --no-textconv --no-color --no-relative --no-renames "$last" "$first" --; return;;
  esac
  if [ "$action" != patch ]; then
    actual=$(_rakit_commit_git rev-parse --verify HEAD 2>/dev/null)
    current=$(_rakit_commit_git symbolic-ref -q HEAD 2>/dev/null) || current=-
    if [ "$head" != "$actual" ] || [ "$branch" != "$current" ]; then _rakit_commit_error stale; return; fi
    operation_paths=$(_rakit_commit_git rev-parse --git-path MERGE_HEAD --git-path CHERRY_PICK_HEAD --git-path REVERT_HEAD --git-path rebase-merge --git-path rebase-apply --git-path sequencer 2>/dev/null) || { _rakit_commit_error unavailable; return; }
    operation_count=0
    while IFS= builtin read -r actual; do
      operation_count=$((operation_count+1))
      [ -n "$actual" ] || { _rakit_commit_error unavailable; return; }
      if [ -e "$actual" ]; then _rakit_commit_error ongoing; return; fi
    done <<<"$operation_paths"
    [ "$operation_count" -eq 6 ] || { _rakit_commit_error unavailable; return; }
    if [ "$action" = stash-delete ]; then
      : # Deleting a backup never writes the working tree or index.
    elif [ "$action" = reword ] && [ -z "${_rakit_stash_policy-}" ]; then
      # Reword keeps the HEAD tree and index unchanged; unresolved conflicts still block it.
      # Older Git porcelain refreshes the index even with --no-optional-locks.
      local diff_command=diff
      if [ "$0" = rakit-commit-linux ]; then diff_command=diff-files; fi
      _rakit_commit_git "$diff_command" --no-ext-diff --no-textconv --quiet --diff-filter=U -- >/dev/null 2>&1 || { _rakit_commit_error ongoing; return; }
    else
      # Other actions still require a clean tree, or an explicitly confirmed stash.
      line=$(_rakit_commit_git status --porcelain --untracked-files=normal 2>/dev/null) || { _rakit_commit_error unavailable; return; }
      if [ -n "$line" ]; then
        [ "$action" != stash-apply ] || { _rakit_commit_error stash-dirty; return; }
        if [ -z "${_rakit_stash_policy-}" ]; then _rakit_commit_error dirty; return; fi
        _rakit_commit_save_changes "$work" "$git_path" || { _rakit_commit_error stash-failed; return; }
        line=$(_rakit_commit_git status --porcelain --untracked-files=normal 2>/dev/null) || { _rakit_commit_error stash-failed; return; }
        [ -z "$line" ] || { _rakit_commit_error stash-failed; return; }
        operation_paths=$(_rakit_commit_git rev-parse --git-path MERGE_HEAD --git-path CHERRY_PICK_HEAD --git-path REVERT_HEAD --git-path rebase-merge --git-path rebase-apply --git-path sequencer) || { _rakit_commit_error ongoing; return; }
        while IFS= builtin read -r actual; do
          if [ -z "$actual" ] || [ -e "$actual" ]; then _rakit_commit_error ongoing; return; fi
        done <<<"$operation_paths"
      fi
    fi
  fi
  case $action in
    checkout|reset|branch|tag|reword|stash-apply|stash-delete) [ "$count" -eq 1 ] || { _rakit_commit_error invalid; return; };;
    *)
      actual=$first
      while IFS= builtin read -r line; do
        id=${line%% *}; line=${line#* }
        [ "$id" = "$actual" ] || { _rakit_commit_error linear; return; }
        case $line in *' '*) _rakit_commit_error linear; return;; esac
        actual=$line
      done <<<"$metadata"
      parent=$actual
      case $action in squash|fixup)
        [ "$count" -ge 2 ] && [ "$branch" != - ] || { _rakit_commit_error edit-range; return; };;
      rebase|delete)
        [ "$head" = "$first" ] && [ "$branch" != - ] || { _rakit_commit_error suffix; return; };;
      esac;;
  esac
  case $action in
    patch)
      args=(format-patch --stdout --no-signature --no-stat --no-ext-diff --no-textconv --no-relative --no-renames)
      if [ -n "$parent" ]; then args+=("$parent..$first"); else args+=(--root "$first"); fi
      _rakit_commit_git "${args[@]}"; return;;
    checkout) args=(switch --detach --no-recurse-submodules --no-overwrite-ignore -- "$first");;
    reset) case $mode in soft|mixed|hard) ;; *) _rakit_commit_error invalid; return;; esac; args=(reset "--$mode" "$first" --);;
    branch|tag)
      case $name in ''|-*|*[[:cntrl:]]*) _rakit_commit_error name; return;; esac
      if [ "$action" = branch ]; then git_item=heads; else git_item=tags; fi
      _rakit_commit_git check-ref-format "refs/$git_item/$name" >/dev/null 2>&1 || { _rakit_commit_error name; return; }
      if [ "$action" = branch ]; then args=(branch --no-track -- "$name" "$first"); else args=(tag -- "$name" "$first"); fi;;
    revert) args=(revert --no-edit -- "${selected[@]}");;
    delete) [ -n "$parent" ] || { _rakit_commit_error root; return; }; args=(reset --hard "$parent" --);;
    rebase)
      actual=$(_rakit_commit_git rev-parse --verify --end-of-options "${destination}^{commit}" 2>/dev/null) || { _rakit_commit_error destination; return; }
      for id in "${selected[@]}"; do [ "$id" != "$actual" ] || { _rakit_commit_error destination; return; }; done
      if [ "$0" = rakit-commit-linux ]; then
        # Git before 2.38 has no --no-update-refs and ignores this config key.
        args=(-c rebase.updateRefs=false rebase --no-autostash --no-autosquash --onto "$actual")
      else
        args=(rebase --no-autostash --no-update-refs --no-autosquash --onto "$actual")
      fi
      if [ -n "$parent" ]; then args+=("$parent"); else args+=(--root); fi;;
  esac
  case "$action:$mode" in rebase:*|squash:*|fixup:*|delete:*|reset:hard|stash-apply:*)
    # Replay and hard resets can overwrite ignored files absent from status.
    repo_root=$(_rakit_commit_git rev-parse --show-toplevel 2>/dev/null) || { _rakit_commit_error unsafe-tree; return; }
    case $action in
      reset|stash-apply) rewrite_targets=("$first");;
      delete) rewrite_targets=("$parent");;
      *) rewrite_targets=("${selected[@]}"); [ -z "$parent" ] || rewrite_targets+=("$parent"); [ "$action" != rebase ] || rewrite_targets+=("$actual");;
    esac
    for rewrite_target in "${rewrite_targets[@]}"; do
      if ! (set -o pipefail
        _rakit_commit_git diff --no-ext-diff --no-textconv --no-relative --no-renames --name-only -z "$head" "$rewrite_target" -- | (
          affected_count=0; affected_bytes=0; probe_bytes=0; previous_path=''
          while IFS= builtin read -r -d '' affected_path; do
            affected_count=$((affected_count+1)); affected_bytes=$((affected_bytes+${#affected_path}))
            [ "$affected_count" -le 500 ] && [ "$affected_bytes" -le 262144 ] || exit 1
            probe=$affected_path
            while [ -n "$probe" ]; do
              # Ancestors shared with the previous path are already in the batch.
              if [ "$probe" != "$affected_path" ]; then
                case $previous_path in "$probe"|"$probe"/*) break;; esac
              fi
              if [ -e "$repo_root/$probe" ] || [ -L "$repo_root/$probe" ]; then
                probe_bytes=$((probe_bytes+${#probe}+1))
                [ "$probe_bytes" -le 262144 ] || exit 1
                builtin printf '%s\0' "$probe" || exit 1
              fi
              case $probe in */*) probe=${probe%/*};; *) break;; esac
            done
            previous_path=$affected_path
          done
        ) >"$work/commit-paths"
      ); then _rakit_commit_error unsafe-tree; return; fi
      # One Git process checks the bounded NUL-delimited batch, including parent paths.
      _rakit_commit_git --no-literal-pathspecs -C "$repo_root" check-ignore -q -z --stdin <"$work/commit-paths" >/dev/null 2>&1
      [ "$?" -eq 1 ] || { _rakit_commit_error unsafe-tree; return; }
    done;;
  esac
  actual=$(_rakit_commit_git rev-parse --verify HEAD 2>/dev/null)
  current=$(_rakit_commit_git symbolic-ref -q HEAD 2>/dev/null) || current=-
  if [ "$head" != "$actual" ] || [ "$branch" != "$current" ]; then _rakit_commit_error stale; return; fi
  case $action in stash-apply|stash-delete)
    _rakit_commit_stash_action "$action" "$first" "$git_path"; return;;
  esac
  case $action in
    reword) _rakit_commit_rewrite "$first" "$head" "$branch" "$work" "$first" "${metadata#* }" "$count"; return;;
    squash|fixup) _rakit_commit_rewrite "$first" "$head" "$branch" "$work" "$last" "$parent" "$count"; return;;
  esac
  export GIT_TERMINAL_PROMPT=0
  trap 'case $action_pid in ""|*[!0-9]*) ;; *) builtin kill -KILL "$action_pid" 2>/dev/null; builtin wait "$action_pid" 2>/dev/null;; esac; exit 143' TERM HUP
  "$git_path" --no-pager --no-optional-locks -c core.fsmonitor=false "${args[@]}" >/dev/null 2>&1 &
  action_pid=$!
  builtin wait "$action_pid"; result_code=$?; action_pid=''
  if [ "$result_code" -ne 0 ]; then _rakit_commit_error failed; return; fi
  trap - TERM HUP
  _rakit_commit_error ok
}

# Rewrite a bounded linear chain using immutable trees; never checkout source files.
function _rakit_commit_rewrite() {
  local target=$1 head=$2 branch=$3 work=$4 author=$5 base=$6 descendants chain row id author_id original_parent previous='' count=$(($7 - 1)) message_hex decoded='' pair tree signing code pid='' replacement='' new_parent actual current message header_bytes header_done
  local -a commit_args
  export GIT_TERMINAL_PROMPT=0
  [ "$branch" != - ] || { _rakit_commit_error edit-range; return; }
  _rakit_commit_git merge-base --is-ancestor "$target" "$head" >/dev/null 2>&1 || { _rakit_commit_error edit-range; return; }
  descendants=$(_rakit_commit_git rev-list --parents --reverse --max-count=1000 --ancestry-path "$target..$head" --) || { _rakit_commit_error edit-range; return; }
  [ "${#descendants}" -le 262144 ] || { _rakit_commit_error edit-range; return; }
  chain="$target $base"
  [ -z "$descendants" ] || chain="$chain"$'\n'"$descendants"
  while IFS= builtin read -r row; do
    id=${row%% *}; original_parent=${row#* }
    count=$((count+1))
    [ "$count" -le 1000 ] || { _rakit_commit_error edit-range; return; }
    case $original_parent in *' '*) _rakit_commit_error edit-range; return;; esac
    if [ -n "$previous" ] && [ "$original_parent" != "$previous" ]; then _rakit_commit_error edit-range; return; fi
    previous=$id
  done <<<"$chain"
  [ "$previous" = "$head" ] || { _rakit_commit_error edit-range; return; }
  if [ "$action" != fixup ]; then
    message_hex=${RAKIT_COMMIT_MESSAGE_HEX-}
    case $message_hex in ''|*[!0-9a-f]*) _rakit_commit_error message; return;; esac
    [ "${#message_hex}" -le 16384 ] && [ "$(( ${#message_hex} % 2 ))" -eq 0 ] || { _rakit_commit_error message; return; }
    while [ -n "$message_hex" ]; do pair=${message_hex%"${message_hex#??}"}; message_hex=${message_hex#??}; decoded="$decoded\\x$pair"; done
    builtin printf '%b' "$decoded" >"$work/commit-edited-message" || { _rakit_commit_error message; return; }
  fi
  signing=$(_rakit_commit_git config --bool --get commit.gpgsign); code=$?
  if [ "$code" -ne 0 ] && [ "$code" -ne 1 ]; then _rakit_commit_error failed; return; fi
  trap 'case $pid in ""|*[!0-9]*) ;; *) builtin kill -KILL "$pid" 2>/dev/null; builtin wait "$pid" 2>/dev/null;; esac; exit 143' TERM HUP
  while IFS= builtin read -r row; do
    id=${row%% *}; original_parent=${row#* }
    tree=$(_rakit_commit_git rev-parse --verify "${id}^{tree}") || { _rakit_commit_error failed; return; }
    author_id=$id
    [ -n "$replacement" ] || author_id=$author
    GIT_AUTHOR_NAME=$(_rakit_commit_git show --no-patch --no-show-signature --no-notes --format=%an "$author_id" --) || { _rakit_commit_error failed; return; }
    GIT_AUTHOR_EMAIL=$(_rakit_commit_git show --no-patch --no-show-signature --no-notes --format=%ae "$author_id" --) || { _rakit_commit_error failed; return; }
    GIT_AUTHOR_DATE=$(_rakit_commit_git show --no-patch --no-show-signature --no-notes --format=%aI "$author_id" --) || { _rakit_commit_error failed; return; }
    export GIT_AUTHOR_NAME GIT_AUTHOR_EMAIL GIT_AUTHOR_DATE
    message="$work/commit-edited-message"; new_parent=$original_parent
    [ -z "$replacement" ] || new_parent=$replacement
    if [ -n "$replacement" ] || [ "$action" = fixup ]; then
      message="$work/commit-message"
      if ! (set -o pipefail
        _rakit_commit_git cat-file commit "$author_id" | (
          header_bytes=0; header_done=0
          while IFS= builtin read -r decoded; do
            header_bytes=$((header_bytes+${#decoded}+1))
            [ "$header_bytes" -le 262144 ] || exit 1
            if [ -z "$decoded" ]; then header_done=1; break; fi
          done
          [ "$header_done" -eq 1 ] || exit 1
          command head -c 131073
        ) >"$message"
      ); then _rakit_commit_error failed; return; fi
      code=$(command wc -c <"$message") || { _rakit_commit_error failed; return; }
      [ "$code" -le 131072 ] || { _rakit_commit_error failed; return; }
      if IFS= builtin read -r -d '' decoded <"$message"; then _rakit_commit_error failed; return; fi
    fi
    commit_args=(commit-tree "$tree" -F "$message")
    [ -z "$new_parent" ] || commit_args+=(-p "$new_parent")
    [ "$signing" != true ] || commit_args+=(-S)
    "$git_path" --no-pager --no-optional-locks -c core.fsmonitor=false "${commit_args[@]}" >"$work/commit-result" 2>/dev/null &
    pid=$!; builtin wait "$pid"; code=$?; pid=''
    [ "$code" -eq 0 ] || { _rakit_commit_error failed; return; }
    IFS= builtin read -r replacement <"$work/commit-result" || { _rakit_commit_error failed; return; }
    case $replacement in ''|*[!0-9a-fA-F]*) _rakit_commit_error failed; return;; esac
    if [ "${#replacement}" -ne 40 ] && [ "${#replacement}" -ne 64 ]; then _rakit_commit_error failed; return; fi
  done <<<"$chain"
  case $action in squash|fixup)
    # Signing can run long enough for another Git client to start work.
    while IFS= builtin read -r row; do
      if [ -e "$row" ]; then _rakit_commit_error ongoing; return; fi
    done <<<"$operation_paths"
    row=$(_rakit_commit_git status --porcelain --untracked-files=normal 2>/dev/null) || { _rakit_commit_error unavailable; return; }
    [ -z "$row" ] || { _rakit_commit_error dirty; return; };;
  esac
  actual=$(_rakit_commit_git rev-parse --verify HEAD); current=$(_rakit_commit_git symbolic-ref -q HEAD) || current=-
  if [ "$actual" != "$head" ] || [ "$current" != "$branch" ]; then _rakit_commit_error stale; return; fi
  "$git_path" --no-pager --no-optional-locks -c core.fsmonitor=false update-ref -m "rakit $action" "$branch" "$replacement" "$head" >/dev/null 2>&1 &
  pid=$!; builtin wait "$pid"; code=$?; pid=''
  trap - TERM HUP
  if [ "$code" -eq 0 ]; then _rakit_commit_error ok; else _rakit_commit_error failed; fi
}

# Keep the exact stash as a recovery copy, even after successful reapplication.
function _rakit_commit_save_changes() {
  export GIT_TERMINAL_PROMPT=0
  local work=$1 git_path=$2 before after subject label decoded='' pair data=$_rakit_stash_hex
  _rakit_commit_git diff --no-ext-diff --no-textconv --quiet --diff-filter=U -- || return 1
  before=$(_rakit_commit_git rev-parse -q --verify refs/stash 2>/dev/null) || before=''
  while [ -n "$data" ]; do pair=${data%"${data#??}"}; data=${data#??}; decoded="$decoded\\x$pair"; done
  label="RaKit (${work##*/})"
  [ -z "$decoded" ] || label="$label: $(builtin printf '%b' "$decoded")"
  trap 'case $action_pid in ""|*[!0-9]*) ;; *) builtin kill -KILL "$action_pid" 2>/dev/null; builtin wait "$action_pid" 2>/dev/null;; esac; exit 143' TERM HUP
  "$git_path" --no-pager --no-optional-locks -c core.fsmonitor=false --no-literal-pathspecs stash push --include-untracked --message "$label" >/dev/null 2>&1 &
  action_pid=$!; builtin wait "$action_pid"; local stash_code=$?; action_pid=''
  trap - TERM HUP
  [ "$stash_code" -eq 0 ] || return 1
  after=$(_rakit_commit_git rev-parse --verify refs/stash 2>/dev/null) || return 1
  [ "$before" != "$after" ] || return 1
  subject=$(_rakit_commit_git show --no-patch --no-show-signature --no-notes --format=%s "$after" --) || return 1
  case $subject in *": $label") ;; *) return 1;; esac
  _rakit_stash_oid=$after
}

function _rakit_commit_action() {
  local git_path=$2 _rakit_stash_policy='' _rakit_stash_hex='' _rakit_stash_oid='' options outcome current_status restore_pid='' restore_code restore_head restore_ref restore_current restore_paths restore_path
  case $1 in *:stash-v1:*)
    options=${1#*:stash-v1:}; _rakit_stash_policy=${options%%:*}; options=${options#*:}; _rakit_stash_hex=${options%%:*}
    case $_rakit_stash_policy in keep|apply) ;; *) builtin printf 'commit-action-v1\ninvalid\n'; return;; esac
    case $_rakit_stash_hex in *[!0-9a-f]*) builtin printf 'commit-action-v1\ninvalid\n'; return;; esac
    [ "${#_rakit_stash_hex}" -le 256 ] && [ "$(( ${#_rakit_stash_hex} % 2 ))" -eq 0 ] || { builtin printf 'commit-action-v1\ninvalid\n'; return; };;
    *) _rakit_commit_action_run "$@"; return;;
  esac
  _rakit_commit_action_run "$@" >"$3/commit-action-output"
  outcome=$(command cat "$3/commit-action-output")
  if [ -z "$_rakit_stash_oid" ]; then builtin printf '%s\n' "$outcome"; return; fi
  if [ "$outcome" != $'commit-action-v1\nok' ]; then
    case $outcome in $'commit-action-v1\nstash-failed') builtin printf '%s\n' "$outcome";; *) builtin printf 'commit-action-v1\nstash-saved\n';; esac
    return
  fi
  if [ "$_rakit_stash_policy" = keep ]; then builtin printf 'commit-action-v1\nok-stashed\n'; return; fi
  restore_head=$(_rakit_commit_git rev-parse --verify HEAD) || { builtin printf 'commit-action-v1\nstash-restore-failed\n'; return; }
  restore_ref=$(_rakit_commit_git symbolic-ref -q HEAD) || restore_ref=-
  restore_paths=$(_rakit_commit_git rev-parse --git-path MERGE_HEAD --git-path CHERRY_PICK_HEAD --git-path REVERT_HEAD --git-path rebase-merge --git-path rebase-apply --git-path sequencer) || { builtin printf 'commit-action-v1\nstash-restore-failed\n'; return; }
  while IFS= builtin read -r restore_path; do
    if [ -z "$restore_path" ] || [ -e "$restore_path" ]; then builtin printf 'commit-action-v1\nstash-restore-failed\n'; return; fi
  done <<<"$restore_paths"
  current_status=$(_rakit_commit_git status --porcelain --untracked-files=normal 2>/dev/null) || { builtin printf 'commit-action-v1\nstash-restore-failed\n'; return; }
  [ -z "$current_status" ] || { builtin printf 'commit-action-v1\nstash-restore-failed\n'; return; }
  restore_current=$(_rakit_commit_git symbolic-ref -q HEAD) || restore_current=-
  if [ "$restore_ref" != "$restore_current" ] || [ "$restore_head" != "$(_rakit_commit_git rev-parse --verify HEAD)" ]; then builtin printf 'commit-action-v1\nstash-restore-failed\n'; return; fi
  trap 'case $restore_pid in ""|*[!0-9]*) ;; *) builtin kill -KILL "$restore_pid" 2>/dev/null; builtin wait "$restore_pid" 2>/dev/null;; esac; exit 143' TERM HUP
  "$2" --no-pager --no-optional-locks -c core.fsmonitor=false --no-literal-pathspecs stash apply --index "$_rakit_stash_oid" >/dev/null 2>&1 &
  restore_pid=$!; builtin wait "$restore_pid"; restore_code=$?; restore_pid=''
  trap - TERM HUP
  if [ "$restore_code" -eq 0 ]; then builtin printf 'commit-action-v1\nok-restored\n'; else builtin printf 'commit-action-v1\nstash-restore-failed\n'; fi
}

# Resolve one explicit reflog entry; never trust a UI-supplied ordinal.
function _rakit_commit_stash_action() {
  local operation=$1 target=$2 git_path=$3 catalog check row selector='' position=0 matches=0 stash_pid='' code actual current
  catalog=$(_rakit_commit_git reflog show --format=%H --max-count=1001 refs/stash 2>/dev/null) || { _rakit_commit_error stash-stale; return; }
  [ -n "$catalog" ] && [ "${#catalog}" -le 65536 ] || { _rakit_commit_error stash-stale; return; }
  while IFS= builtin read -r row; do
    if [ "$row" = "$target" ]; then selector="stash@{$position}"; matches=$((matches+1)); fi
    position=$((position+1)); [ "$position" -le 1000 ] || { _rakit_commit_error stash-limit; return; }
  done <<<"$catalog"
  [ "$matches" -ne 0 ] || { _rakit_commit_error stash-stale; return; }
  [ "$matches" -eq 1 ] || { _rakit_commit_error stash-ambiguous; return; }
  check=$(_rakit_commit_git reflog show --format=%H --max-count=1001 refs/stash 2>/dev/null) || { _rakit_commit_error stash-stale; return; }
  [ "$check" = "$catalog" ] && [ "$(_rakit_commit_git rev-parse --verify "$selector" 2>/dev/null)" = "$target" ] || { _rakit_commit_error stash-stale; return; }
  actual=$(_rakit_commit_git rev-parse --verify HEAD); current=$(_rakit_commit_git symbolic-ref -q HEAD) || current=-
  if [ "$actual" != "$head" ] || [ "$current" != "$branch" ]; then _rakit_commit_error stale; return; fi
  if [ "$operation" = stash-delete ]; then
    trap 'case $stash_pid in ""|*[!0-9]*) ;; *) builtin kill -TERM "$stash_pid" 2>/dev/null; builtin wait "$stash_pid" 2>/dev/null;; esac; exit 143' TERM HUP
    _rakit_commit_delete_stash "$target" &
    stash_pid=$!; builtin wait "$stash_pid"; stash_pid=''
    trap - TERM HUP
    return
  fi
  export GIT_TERMINAL_PROMPT=0
  trap 'case $stash_pid in ""|*[!0-9]*) ;; *) builtin kill -KILL "$stash_pid" 2>/dev/null; builtin wait "$stash_pid" 2>/dev/null;; esac; exit 143' TERM HUP
  "$git_path" --no-pager --no-optional-locks -c core.fsmonitor=false --no-literal-pathspecs stash apply --index "$target" >/dev/null 2>&1 &
  stash_pid=$!; builtin wait "$stash_pid"; code=$?; stash_pid=''
  trap - TERM HUP
  if [ "$code" -eq 0 ]; then _rakit_commit_error ok; elif [ "$operation" = stash-apply ]; then _rakit_commit_error stash-apply-failed; else _rakit_commit_error stash-delete-failed; fi
}


# Git's files backend serializes reflog writers with the reference lock.
function _rakit_commit_delete_stash() (
  local target=$1 storage ref_path log_path packed_path ref_owner='' log_owner='' packed_owner='' new_tip old_tip actual current packed_changed=0
  storage=$(_rakit_commit_git config --get extensions.refStorage 2>/dev/null)
  case $storage in ''|files) ;; *) _rakit_commit_error stash-storage; return;; esac
  ref_path=$(_rakit_commit_git rev-parse --git-path refs/stash) || { _rakit_commit_error stash-delete-failed; return; }
  log_path=$(_rakit_commit_git rev-parse --git-path logs/refs/stash) || { _rakit_commit_error stash-delete-failed; return; }
  packed_path=$(_rakit_commit_git rev-parse --git-path packed-refs) || { _rakit_commit_error stash-delete-failed; return; }
  # Keep an inode link so cleanup never removes a lock subsequently owned by Git.
  trap 'for pair in ref log packed; do
    case $pair in ref) owner=$ref_owner; lock=$ref_path.lock;; log) owner=$log_owner; lock=$log_path.lock;; packed) owner=$packed_owner; lock=$packed_path.lock;; esac
    if [ -n "$owner" ]; then [ ! "$owner" -ef "$lock" ] || command rm -f -- "$lock"; command rm -f -- "$owner"; fi
  done' EXIT
  trap 'exit 143' TERM HUP INT
  if [ -L "$ref_path" ] || [ -L "$log_path" ] || [ -L "$packed_path" ]; then _rakit_commit_error stash-delete-failed; return; fi
  command mkdir -p -- "${ref_path%/*}" "${log_path%/*}" || { _rakit_commit_error stash-delete-failed; return; }
  ref_owner=$(umask 077; command mktemp "$ref_path.rakit.XXXXXXXX") || { _rakit_commit_error stash-delete-failed; return; }
  if [ -d "$ref_path.lock" ] || ! command ln -- "$ref_owner" "$ref_path.lock" 2>/dev/null; then _rakit_commit_error stash-locked; return; fi
  packed_owner=$(umask 077; command mktemp "$packed_path.rakit.XXXXXXXX") || { _rakit_commit_error stash-delete-failed; return; }
  if [ -d "$packed_path.lock" ] || ! command ln -- "$packed_owner" "$packed_path.lock" 2>/dev/null; then _rakit_commit_error stash-locked; return; fi
  log_owner=$(umask 077; command mktemp "$log_path.rakit.XXXXXXXX") || { _rakit_commit_error stash-delete-failed; return; }
  if [ -d "$log_path.lock" ] || ! command ln -- "$log_owner" "$log_path.lock" 2>/dev/null; then _rakit_commit_error stash-locked; return; fi
  [ -f "$log_path" ] && [ "$(command wc -c <"$log_path")" -le 8388608 ] || { _rakit_commit_error stash-stale; return; }
  if _rakit_commit_git symbolic-ref -q refs/stash >/dev/null 2>&1; then _rakit_commit_error stash-stale; return; fi
  old_tip=$(_rakit_commit_git rev-parse --verify refs/stash 2>/dev/null) || { _rakit_commit_error stash-stale; return; }
  command cp -p -- "$log_path" "$log_owner" 2>/dev/null || { _rakit_commit_error stash-delete-failed; return; }
  if [ -f "$ref_path" ]; then command cp -p -- "$ref_path" "$ref_owner" 2>/dev/null; else command cp -p -- "$log_path" "$ref_owner" 2>/dev/null; fi || { _rakit_commit_error stash-delete-failed; return; }
  # Preserve identities, dates and messages verbatim; rewrite only predecessor hashes.
  command awk -v target="$target" -v tip="$old_tip" '
    BEGIN { zero=target; gsub(/./,"0",zero); previous=zero }
    { if (++count>1000 || length($1)!=length(target) || length($2)!=length(target) || $1 ~ /[^0-9a-f]/ || $2 ~ /[^0-9a-f]/ || NF<6) exit 2
      last=$2
      if ($2==target) { matches++; next }
      print previous substr($0,length($1)+1); previous=$2
    }
    END { if (count>1000 || matches!=1 || last!=tip) exit 2 }
  ' "$log_path" >"$log_owner" || { _rakit_commit_error stash-stale; return; }
  new_tip=$(command awk 'END { print $2 }' "$log_owner") || { _rakit_commit_error stash-delete-failed; return; }
  if [ -z "$new_tip" ] && [ -f "$packed_path" ]; then
    [ "$(command wc -c <"$packed_path")" -le 8388608 ] || { _rakit_commit_error stash-delete-failed; return; }
    command cp -p -- "$packed_path" "$packed_owner" 2>/dev/null || { _rakit_commit_error stash-delete-failed; return; }
    command awk '$2=="refs/stash" { skip=1; next } skip && /^\^/ { skip=0; next } { skip=0; print }' "$packed_path" >"$packed_owner" || { _rakit_commit_error stash-delete-failed; return; }
    packed_changed=1
  fi
  actual=$(_rakit_commit_git rev-parse --verify HEAD); current=$(_rakit_commit_git symbolic-ref -q HEAD) || current=-
  if [ "$actual" != "$head" ] || [ "$current" != "$branch" ]; then _rakit_commit_error stale; return; fi
  if [ -n "$new_tip" ]; then
    builtin printf '%s\n' "$new_tip" >"$ref_owner" || { _rakit_commit_error stash-delete-failed; return; }
  fi
  command mv -f -- "$log_path.lock" "$log_path" || { _rakit_commit_error stash-delete-failed; return; }
  if [ -n "$new_tip" ]; then
    command mv -f -- "$ref_path.lock" "$ref_path" || { _rakit_commit_error stash-delete-failed; return; }
  else
    if [ "$packed_changed" -eq 1 ]; then command mv -f -- "$packed_path.lock" "$packed_path" || { _rakit_commit_error stash-delete-failed; return; }; fi
    command rm -f -- "$ref_path" "$log_path" || { _rakit_commit_error stash-delete-failed; return; }
  fi
  _rakit_commit_error ok
)
