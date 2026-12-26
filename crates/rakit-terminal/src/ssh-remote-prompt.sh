# Markers go to the terminal itself. A prompt theme may capture stdout while the
# shell starts (Powerlevel10k's instant prompt), and then takes most of a minute
# to process a catalog this large.
function _rakit_ssh_catalog() {
  local names exported key value alias_text='' catalog
  local -a alias_keys
  local count=0
  if [[ -n ${ZSH_VERSION-} ]]; then
    if [[ ${_rakit_ssh_last_path-} != "$PATH" || -z ${_rakit_ssh_last_path+x} ]]; then
      rehash
      _rakit_ssh_last_path=$PATH
    fi
    alias_keys=("${(@k)aliases}")
    names=$(builtin printf '%s\n' "${(@k)commands}" "${(@k)aliases}" "${(@k)functions}" "${(@k)builtins}" |
      LC_ALL=C command awk '!/^[^a-zA-Z0-9_.+-]|[[:cntrl:]]/ && NF && !seen[$0]++ { n+=length($0)+1; if (n>60000 || ++c>4096) { printf "!%c", 31; exit } printf "%s%c", $0, 31 }')
    exported=$(builtin printf '%s\n' "${(@k)parameters[(R)*export*]}" |
      LC_ALL=C command awk '/^[A-Za-z_][A-Za-z0-9_]*$/ { n+=length($0)+1; if (n>8192 || ++c>256) exit; printf "%s%c", $0, 31 }')
  else
    alias_keys=("${!BASH_ALIASES[@]}")
    names=$(builtin compgen -c |
      LC_ALL=C command awk '!/^[^a-zA-Z0-9_.+-]|[[:cntrl:]]/ && NF && !seen[$0]++ { n+=length($0)+1; if (n>60000 || ++c>4096) { printf "!%c", 31; exit } printf "%s%c", $0, 31 }')
    exported=$(builtin compgen -e |
      LC_ALL=C command awk '/^[A-Za-z_][A-Za-z0-9_]*$/ { n+=length($0)+1; if (n>8192 || ++c>256) exit; printf "%s%c", $0, 31 }')
  fi
  for key in "${alias_keys[@]}"; do
    if [[ -n ${ZSH_VERSION-} ]]; then value=${aliases[$key]}; else value=${BASH_ALIASES[$key]}; fi
    [[ $key != *[[:cntrl:]]* && $value != *[[:cntrl:]]* ]] || continue
    (( count < 256 && ${#alias_text} + ${#key} + ${#value} + 2 <= 16384 )) || continue
    alias_text+=$key$'\x1f'$value$'\x1f'
    (( count += 1 ))
  done
  catalog=$'\x1e'$names$'\x1e'$exported$'\x1e'$alias_text
  [[ $catalog == "${_rakit_ssh_last_catalog-}" ]] && return
  _rakit_ssh_last_catalog=$catalog
  builtin printf '\033]777;rakit;RAKIT_REMOTE_TOKEN;catalog;%s\007' "$catalog" >/dev/tty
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
  # Minimal images ship no `hostname`.
  host_name=$(command hostname 2>/dev/null) || host_name=$(command uname -n 2>/dev/null) || return
  [[ -n $login_name && -n $host_name && $login_name != *[[:cntrl:]]* && $host_name != *[[:cntrl:]]* &&
     ${#login_name} -le 256 && ${#host_name} -le 256 ]] || return
  builtin printf '\033]777;rakit;RAKIT_REMOTE_TOKEN;history-host;%s\036%s\036%s\007' "$kind" "$login_name" "$host_name" >/dev/tty
}

function _rakit_ssh_prompt() {
  local command_status=$?
  local LC_ALL=C
  if [[ -n ${_rakit_ssh_postedit+x} ]]; then
    POSTEDIT=$_rakit_ssh_postedit
    unset _rakit_ssh_postedit
  fi
  if [[ -n ${BASH_VERSION-} && -n ${HISTFILE-} ]]; then
    builtin history -a 2>/dev/null
  fi
  if [[ $PWD == /* && $PWD != *[[:cntrl:]]* && ${#PWD} -le 4096 ]]; then
    local home=${HOME-}
    [[ $home == /* && $home != *[[:cntrl:]]* && ${#home} -le 4096 ]] || home=''
    _rakit_ssh_catalog
    _rakit_ssh_history_host
    _rakit_ssh_history_file
    # Not named `cdpath`, which zsh ties to CDPATH.
    local cd_search=${CDPATH-}
    [[ $cd_search != *[[:cntrl:]]* && ${#cd_search} -le 1024 ]] || cd_search=''
    builtin printf '\033]777;rakit;RAKIT_REMOTE_TOKEN;ready;%s\036%s\036%s\036%d\007' "$PWD" "$home" "$cd_search" "$command_status" >/dev/tty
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
  function _rakit_ssh_valid_input() {
    emulate -L zsh
    local LC_ALL=C
    local cleaned=${1//$'\n'/}
    cleaned=${cleaned//$'\t'/}
    (( ${#1} == $2 )) && [[ $cleaned != *[[:cntrl:]]* ]]
  }
  function _rakit_ssh_submit() {
    emulate -L zsh
    local header='' digit request size payload trailer
    while builtin read -r -k 1 -t 2 digit; do
      [[ $digit == ';' ]] && break
      [[ $digit == [0-9:] && ${#header} -lt 26 ]] || { zle .send-break; return; }
      header+=$digit
    done
    request=${header%%:*} size=${header#*:}
    if [[ $digit != ';' || $request != [1-9]* || $request == *[!0-9]* ||
          $size != [1-9]* || $size == *[!0-9]* || ${#size} -gt 5 ||
          $header != *:* || ${(t)POSTEDIT} == *readonly* ]] || (( size > 65535 )); then
      zle .send-break
      return
    fi
    builtin printf '\033]777;rakit;RAKIT_REMOTE_TOKEN;input-ready;%s\007' "$request" >/dev/tty
    if IFS= builtin read -r -d $'\e' -t 5 payload </dev/tty &&
       builtin read -r -k 5 -t 2 trailer && [[ $trailer == '[201~' ]]; then
      builtin printf -v payload '%b' "$payload"
      if _rakit_ssh_valid_input "$payload" "$size"; then
        # Preserve the user's post-edit hook and confirm that ZLE has closed the editor.
        _rakit_ssh_postedit=${POSTEDIT-}
        POSTEDIT=${POSTEDIT-}$'\e]777;rakit;RAKIT_REMOTE_TOKEN;input-done;'${request}$'\a'
        BUFFER=$payload
        CURSOR=${#BUFFER}
        builtin printf '\033]777;rakit;RAKIT_REMOTE_TOKEN;input-received;%s\007' "$request" >/dev/tty
        zle .accept-line
        return
      fi
    fi
    zle .send-break
  }
  zle -N _rakit_ssh_submit
  for _rakit_keymap in main emacs viins vicmd; do
    bindkey -M "$_rakit_keymap" '^[[777~' _rakit_ssh_submit
  done
  unset _rakit_keymap
  precmd_functions=(_rakit_ssh_prompt "${precmd_functions[@]}")
  preexec_functions+=(_rakit_ssh_busy)
else
  [[ -n ${HISTFILE+x} ]] || HISTFILE=${HOME-}/.bash_history
  shopt -s histappend
  PS0=$'\033]777;rakit;RAKIT_REMOTE_TOKEN;busy\007'${PS0-}
  if [[ $(declare -p PROMPT_COMMAND 2>/dev/null) == 'declare -a '* ]]; then
    PROMPT_COMMAND=(_rakit_ssh_prompt "${PROMPT_COMMAND[@]}")
  else
    PROMPT_COMMAND="_rakit_ssh_prompt"${PROMPT_COMMAND:+$'\n'$PROMPT_COMMAND}
  fi
fi
