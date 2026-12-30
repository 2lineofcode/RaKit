function _rakit_native_prompt() {
  local command_status=$?
  local LC_ALL=C
  local directory=$PWD home_dir=$HOME
  local cd_path=${CDPATH-}
  [[ $directory != *[[:cntrl:]]* && ${#directory} -le 4096 ]] || directory=''
  [[ $home_dir != *[[:cntrl:]]* && ${#home_dir} -le 4096 ]] || home_dir=''
  [[ $cd_path != *[[:cntrl:]]* && ${#cd_path} -le 4096 ]] || cd_path=''
  if [[ -z ${_rakit_native_history_sent-} ]]; then
    typeset -g _rakit_native_history_sent=1
    if [[ $_rakit_native_history_default == 1 ]]; then
      if [[ -z ${RAKIT_DATA_DIR-}${RAKIT_NATIVE_ISOLATED_HISTORY-} ]]; then
        builtin printf '\033]777;rakit;RAKIT_NATIVE_TOKEN;history-default\007'
      fi
    elif [[ $_rakit_native_history_file != *[[:cntrl:]]* && ${#_rakit_native_history_file} -le 4096 ]]; then
      builtin printf '\033]777;rakit;RAKIT_NATIVE_TOKEN;history;%s\007' "$_rakit_native_history_file"
    fi
  fi
  _rakit_native_catalog
  builtin printf '\033]777;rakit;RAKIT_NATIVE_TOKEN;ready;%s\036%s\036%s\036%d\007' "$directory" "$home_dir" "$cd_path" "$command_status"
}

# Names for completion, sent again only when they change.
function _rakit_native_catalog() {
  local LC_ALL=C item paths_text='' commands_text='' environment_text='' aliases_text=''
  local -i count
  for item in "${path[@]}"; do
    [[ $item == *[[:cntrl:]]* ]] || (( ${#paths_text} + ${#item} >= 4096 )) && continue
    paths_text+="${item:-.}"$'\x1f'
  done
  # Filter in bulk and trim oversized catalogs at a complete name.
  local -a names
  names=("${(@k)aliases}" "${(@k)functions}" "${(@k)builtins}")
  names=("${(@)names:#_rakit*}")
  names=("${(@)names:#*[[:cntrl:]]*}")
  commands_text="${(pj:\x1f:)names[1,4096]}"$'\x1f'
  if (( ${#commands_text} > 65536 )); then
    local -i bytes=0
    for item in "${names[@]}"; do
      (( bytes + ${#item} >= 65536 )) && break
      (( bytes += ${#item} + 1 ))
    done
    commands_text=${commands_text:0:$bytes}
  fi
  count=0
  for item in "${(@k)parameters[(R)*export*]}"; do
    [[ $item == _rakit* || $item != [A-Za-z_]* || $item == *[^A-Za-z0-9_]* ]] && continue
    (( count >= 256 || ${#environment_text} + ${#item} >= 8192 )) && continue
    environment_text+="$item"$'\x1f'
    (( count += 1 ))
  done
  count=0
  local alias_value
  local -a pairs
  local -i alias_bytes=0
  for item in "${(@k)aliases}"; do
    (( count >= 256 )) && break
    alias_value=${aliases[$item]}
    if [[ $item == *[[:cntrl:]]* || $alias_value == *[[:cntrl:]]* ]] || (( alias_bytes + ${#item} + ${#alias_value} > 16384 )); then continue; fi
    pairs+=("$item" "$alias_value")
    (( alias_bytes += ${#item} + ${#alias_value} + 2 ))
    (( count += 1 ))
  done
  (( count )) && aliases_text="${(pj:\x1f:)pairs}"$'\x1f'
  local catalog="$paths_text"$'\x1e'"$commands_text"$'\x1e'"$environment_text"$'\x1e'"$aliases_text"
  [[ $catalog == ${_rakit_native_sent-} ]] && return
  typeset -g _rakit_native_sent=$catalog
  builtin printf '\033]777;rakit;RAKIT_NATIVE_TOKEN;catalog;%s\007' "$catalog"
}

function _rakit_native_command() {
  builtin printf '\033]777;rakit;RAKIT_NATIVE_TOKEN;busy\007'
}

# macOS can derive a default from the temporary startup directory.
if [[ ${HISTFILE-} == "$_rakit_integration_dir/.zsh_history" ]]; then
  HISTFILE=${_rakit_user_dotdir:-$HOME}/.zsh_history
fi
typeset -g _rakit_native_history_file=${HISTFILE-}
typeset -gi _rakit_native_history_default=$(( ! ${+HISTFILE} ))
if [[ -n ${RAKIT_DATA_DIR-}${RAKIT_NATIVE_ISOLATED_HISTORY-} ]]; then
  unset HISTFILE
  SAVEHIST=0
else
  if (( _rakit_native_history_default )); then
    HISTFILE=$HOME/.zsh_history
    [[ -e $HISTFILE || ! -e $HOME/.zhistory ]] || HISTFILE=$HOME/.zhistory
  fi
  (( HISTSIZE > 0 )) || HISTSIZE=10000
  (( SAVEHIST > 0 )) || SAVEHIST=10000
  setopt append_history hist_ignore_space
  if [[ ! -o share_history && ! -o inc_append_history_time ]]; then setopt inc_append_history; fi
fi
# Zsh reads history after .zlogin. A hangup during that read strands HISTFILE.LOCK.
if [[ -o rcs && ! -o hist_fcntl_lock && -n ${HISTFILE-} && -s $HISTFILE ]]; then
  builtin true >| "$_rakit_integration_dir/reading-history"
  if [[ -e $_rakit_integration_dir/closing ]]; then
    unset HISTFILE
  else
    function _rakit_history_read() {
      builtin print -rn -- 1 >> "$_rakit_integration_dir/reading-history"
      precmd_functions=("${(@)precmd_functions:#_rakit_history_read}")
      unfunction _rakit_history_read
    }
    precmd_functions=(_rakit_history_read "${precmd_functions[@]}")
  fi
fi
precmd_functions+=(_rakit_native_prompt)
preexec_functions+=(_rakit_native_command)
