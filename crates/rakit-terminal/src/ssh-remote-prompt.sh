# Markers go to the terminal itself. A prompt theme may capture stdout while the
# shell starts (Powerlevel10k's instant prompt), and then takes most of a minute
# to process a catalog this large.
function _rakit_ssh_catalog() {
  [[ ${_rakit_ssh_last_path-} == "$PATH" && ${_rakit_ssh_last_path+x} ]] && return
  _rakit_ssh_last_path=$PATH
  local names exported
  if [[ -n ${ZSH_VERSION-} ]]; then
    rehash
    names=$(builtin printf '%s\n' "${(@k)commands}" "${(@k)aliases}" "${(@k)functions}" "${(@k)builtins}" |
      LC_ALL=C command awk '!/^[^a-zA-Z0-9_.+-]|[[:cntrl:]]/ && NF && !seen[$0]++ { n+=length($0)+1; if (n>60000 || ++c>4096) exit; printf "%s%c", $0, 31 }')
    exported=$(builtin printf '%s\n' "${(@k)parameters[(R)*export*]}" |
      LC_ALL=C command awk '/^[A-Za-z_][A-Za-z0-9_]*$/ && ++c<=256 { printf "%s%c", $0, 31 }')
  else
    names=$(builtin compgen -c |
      LC_ALL=C command awk '!/^[^a-zA-Z0-9_.+-]|[[:cntrl:]]/ && NF && !seen[$0]++ { n+=length($0)+1; if (n>60000 || ++c>4096) exit; printf "%s%c", $0, 31 }')
    exported=$(builtin compgen -e |
      LC_ALL=C command awk '/^[A-Za-z_][A-Za-z0-9_]*$/ && ++c<=256 { printf "%s%c", $0, 31 }')
  fi
  builtin printf '\033]777;rakit;RAKIT_REMOTE_TOKEN;catalog;\036%s\036%s\036\007' "$names" "$exported" >/dev/tty
}

# Which file holds the shell's history, sent only when it changes.
function _rakit_ssh_history_file() {
  local kind=bash file=${HISTFILE-}
  [[ -z ${ZSH_VERSION-} ]] || kind=zsh
  [[ -n ${HISTFILE+x} ]] || file=${HOME-}/.${kind}_history
  [[ $file != *[[:cntrl:]]* && ${#file} -le 4096 ]] || file=''
  [[ ${_rakit_ssh_history_sent-} == "$kind:$file" ]] && return
  _rakit_ssh_history_sent=$kind:$file
  builtin printf '\033]777;rakit;RAKIT_REMOTE_TOKEN;history;%s\036%s\007' "$kind" "$file" >/dev/tty
}

function _rakit_ssh_history_host() {
  [[ ${_rakit_ssh_history_host_sent-} == 1 ]] && return
  _rakit_ssh_history_host_sent=1
  local kind=bash login_name host_name
  [[ -z ${ZSH_VERSION-} ]] || kind=zsh
  login_name=$(command id -un 2>/dev/null) || return
  host_name=$(command hostname 2>/dev/null) || return
  [[ -n $login_name && -n $host_name && $login_name != *[[:cntrl:]]* && $host_name != *[[:cntrl:]]* &&
     ${#login_name} -le 256 && ${#host_name} -le 256 ]] || return
  builtin printf '\033]777;rakit;RAKIT_REMOTE_TOKEN;history-host;%s\036%s\036%s\007' "$kind" "$login_name" "$host_name" >/dev/tty
}

function _rakit_ssh_prompt() {
  local command_status=$?
  local LC_ALL=C
  if [[ $PWD == /* && $PWD != *[[:cntrl:]]* && ${#PWD} -le 4096 ]]; then
    local home=${HOME-}
    [[ $home == /* && $home != *[[:cntrl:]]* && ${#home} -le 4096 ]] || home=''
    _rakit_ssh_catalog
    _rakit_ssh_history_host
    _rakit_ssh_history_file
    builtin printf '\033]777;rakit;RAKIT_REMOTE_TOKEN;ready;%s\036%s\036%d\007' "$PWD" "$home" "$command_status" >/dev/tty
  fi
  return "$command_status"
}

if [[ -n ${ZSH_VERSION-} ]]; then
  # macOS derives HISTFILE from the temporary startup directory.
  if [[ -n ${_rakit_integration_dir-} && ${HISTFILE-} == "$_rakit_integration_dir/.zsh_history" ]]; then
    HISTFILE=${ZDOTDIR:-$HOME}/.zsh_history
  fi
  function _rakit_ssh_busy() {
    builtin printf '\033]777;rakit;RAKIT_REMOTE_TOKEN;busy\007' >/dev/tty
  }
  precmd_functions=(_rakit_ssh_prompt "${precmd_functions[@]}")
  preexec_functions+=(_rakit_ssh_busy)
else
  PS0=$'\033]777;rakit;RAKIT_REMOTE_TOKEN;busy\007'${PS0-}
  if [[ $(declare -p PROMPT_COMMAND 2>/dev/null) == 'declare -a '* ]]; then
    PROMPT_COMMAND=(_rakit_ssh_prompt "${PROMPT_COMMAND[@]}")
  else
    PROMPT_COMMAND="_rakit_ssh_prompt"${PROMPT_COMMAND:+$'\n'$PROMPT_COMMAND}
  fi
fi
