function _rakit_git_branch_action() {
  local payload=$1 checkout=0 force=0 action rest expected reference new_name actual current worktrees base upstream remote_name dirty target_reference target_hash head fetch_pid fetched operation_paths operation_path operation_count upstream_data
  local -a action_args
  builtin printf 'branch-action-v1\n'
  action=${payload%%:*}; rest=${payload#*:}; expected=${rest%%:*}; rest=${rest#*:}; reference=${rest%%:*}; new_name=${rest#*:}
  case $action in create-checkout) action=create; checkout=1;; delete-force) action=delete; force=1;; esac
  case $action in pull|push|rename|delete|checkout|create|merge) ;; *) builtin printf 'invalid\n'; return;; esac
  case $expected in ''|*[!0-9a-fA-F]*) builtin printf 'invalid\n'; return;; esac
  if [ "${#expected}" -ne 40 ] && [ "${#expected}" -ne 64 ]; then builtin printf 'invalid\n'; return; fi
  case $reference in refs/heads/?*) ;; refs/remotes/?*) { [ "$action" = create ] || [ "$action" = merge ]; } || { builtin printf 'invalid\n'; return; };; *) builtin printf 'invalid\n'; return;; esac
  "$git_path" check-ref-format "$reference" >/dev/null 2>&1 || { builtin printf 'invalid\n'; return; }
  actual=$("$git_path" rev-parse --verify --end-of-options "$reference" 2>/dev/null)
  [ "$actual" = "$expected" ] || { builtin printf 'stale\n'; return; }
  operation_paths=$("$git_path" rev-parse --git-path MERGE_HEAD --git-path CHERRY_PICK_HEAD --git-path REVERT_HEAD --git-path rebase-merge --git-path rebase-apply --git-path sequencer 2>/dev/null) || { builtin printf 'failed\n'; return; }
  operation_count=0
  while IFS= builtin read -r operation_path; do
    operation_count=$((operation_count+1))
    [ -n "$operation_path" ] || { builtin printf 'failed\n'; return; }
    if [ -e "$operation_path" ]; then builtin printf 'ongoing\n'; return; fi
  done <<<"$operation_paths"
  [ "$operation_count" -eq 6 ] || { builtin printf 'failed\n'; return; }
  current=$("$git_path" symbolic-ref -q HEAD 2>/dev/null)
  case $action in
    rename|create)
      case $new_name in ''|-*|*[[:cntrl:]]*) builtin printf 'name\n'; return;; esac
      [ "${#new_name}" -le 256 ] && "$git_path" check-ref-format "refs/heads/$new_name" >/dev/null 2>&1 || { builtin printf 'name\n'; return; }
      if [ "$action" = create ] && [ "$checkout" -eq 1 ]; then
        action_args=(switch --create "$new_name" --no-track --no-guess --no-recurse-submodules --no-overwrite-ignore -- "$expected")
      elif [ "$action" = create ]; then
        action_args=(branch --no-track -- "$new_name" "$expected")
      else
        action_args=(branch -m -- "${reference#refs/heads/}" "$new_name")
      fi;;
    merge)
      target_reference=${new_name%:*}; target_hash=${new_name##*:}
      case $target_reference in refs/heads/?*) ;; *) builtin printf 'merge-target\n'; return;; esac
      case $target_hash in ''|*[!0-9a-fA-F]*) builtin printf 'merge-target\n'; return;; esac
      head=$("$git_path" rev-parse --verify HEAD 2>/dev/null)
      if [ "$current" != "$target_reference" ] || [ "$head" != "$target_hash" ] || [ "$reference" = "$target_reference" ]; then builtin printf 'merge-target\n'; return; fi
      dirty=$("$git_path" --no-optional-locks -c core.fsmonitor=false status --porcelain --untracked-files=normal 2>/dev/null) || { builtin printf 'failed\n'; return; }
      [ -z "$dirty" ] || { builtin printf 'merge-dirty\n'; return; }
      action_args=(merge --no-edit --no-autostash --ff --no-squash --no-overwrite-ignore -- "$expected");;
    checkout)
      action_args=(switch --no-guess --no-recurse-submodules --no-overwrite-ignore -- "${reference#refs/heads/}");;
    delete)
      [ "$current" != "$reference" ] || { builtin printf 'current\n'; return; }
      worktrees=$("$git_path" worktree list --porcelain 2>/dev/null) || { builtin printf 'failed\n'; return; }
      case "
$worktrees
" in *"
branch $reference
"*) builtin printf 'worktree\n'; return;; esac
      if [ "$force" -eq 1 ]; then
        action_args=(branch -D -- "${reference#refs/heads/}")
      else
        base=$("$git_path" rev-parse --verify --quiet "${reference}@{upstream}" 2>/dev/null) || base=HEAD
        "$git_path" merge-base --is-ancestor "$expected" "$base" >/dev/null 2>&1 || { builtin printf 'unmerged\n'; return; }
        action_args=(branch -d -- "${reference#refs/heads/}")
      fi;;
    pull|push)
      if [ "$action" = pull ] && [ "$current" != "$reference" ]; then builtin printf 'pull-current\n'; return; fi
      upstream_data=$("$git_path" for-each-ref '--format=%(upstream:remotename)%0a%(upstream:remoteref)' "$reference" 2>/dev/null) || { builtin printf 'upstream\n'; return; }
      case $upstream_data in *$'\n'*) remote_name=${upstream_data%%$'\n'*}; upstream=${upstream_data#*$'\n'};; *) builtin printf 'upstream\n'; return;; esac
      case $remote_name in ''|-*|*[[:cntrl:]]*) builtin printf 'upstream\n'; return;; esac
      case $upstream in refs/heads/?*) ;; *) builtin printf 'upstream\n'; return;; esac
      "$git_path" check-ref-format "$upstream" >/dev/null 2>&1 || { builtin printf 'upstream\n'; return; }
      if [ "$action" = pull ]; then
        dirty=$("$git_path" --no-optional-locks -c core.fsmonitor=false status --porcelain --untracked-files=normal 2>/dev/null) || { builtin printf 'failed\n'; return; }
        [ -z "$dirty" ] || { builtin printf 'dirty\n'; return; }
        export GIT_TERMINAL_PROMPT=0
        trap 'case $fetch_pid in ""|*[!0-9]*) ;; *) builtin kill -KILL "$fetch_pid" 2>/dev/null; builtin wait "$fetch_pid" 2>/dev/null;; esac; exit 143' TERM HUP
        "$git_path" --no-pager --no-optional-locks -c core.fsmonitor=false fetch --no-tags --no-recurse-submodules -- "$remote_name" "$upstream" >/dev/null 2>&1 &
        fetch_pid=$!
        if ! builtin wait "$fetch_pid"; then fetch_pid=''; trap - TERM HUP; builtin printf 'failed\n'; return; fi
        fetch_pid=''; trap - TERM HUP
        fetched=$("$git_path" rev-parse --verify FETCH_HEAD 2>/dev/null) || { builtin printf 'failed\n'; return; }
        actual=$("$git_path" rev-parse --verify --end-of-options "$reference" 2>/dev/null)
        current=$("$git_path" symbolic-ref -q HEAD 2>/dev/null)
        if [ "$actual" != "$expected" ] || [ "$current" != "$reference" ]; then builtin printf 'stale\n'; return; fi
        action_args=(merge --ff-only --no-edit --no-autostash --no-overwrite-ignore -- "$fetched")
      else
        action_args=(push --no-follow-tags --no-mirror --recurse-submodules=no -- "$remote_name" "$expected:$upstream")
      fi;;
  esac
  builtin printf 'ok\n'
  export GIT_TERMINAL_PROMPT=0
  exec "$git_path" --no-pager --no-optional-locks -c core.fsmonitor=false "${action_args[@]}" >/dev/null 2>&1
}
