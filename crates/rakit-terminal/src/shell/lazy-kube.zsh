# Preserve Powerlevel10k's own rendering and config invalidation after the first matching command.
function _rakit_kube_load() {
  functions -c _rakit_kube_original prompt_kubecontext
  functions -c _rakit_kube_display _p9k_display_segment
  unfunction _rakit_kube_original _rakit_kube_display
  _p9k_set_prompt
}

# A composer draft never goes to the PTY. ZLE receives only a wakeup on the private FIFO.
function _rakit_kube_request() {
  emulate -L zsh -o extended_glob
  local byte label
  sysread -i "$1" -s 1 byte || return
  if (( $+functions[_rakit_kube_original] )); then
    _rakit_kube_load
  else
    _p9k_set_prompt
  fi
  label=${P9K_KUBECONTEXT_NAME-}
  if [[ -n $label && -n ${P9K_KUBECONTEXT_NAMESPACE-} ]]; then
    label+="/$P9K_KUBECONTEXT_NAMESPACE"
  fi
  local LC_ALL=C
  [[ $label != *[[:cntrl:]]* && ${#label} -le 512 ]] || label=''
  builtin printf '\033]777;rakit;RAKIT_NATIVE_TOKEN;kube;%s\007' "$label"
}

() {
  emulate -L zsh
  local names=$POWERLEVEL9K_KUBECONTEXT_SHOW_ON_COMMAND
  local -a segments=($POWERLEVEL9K_LEFT_PROMPT_ELEMENTS $POWERLEVEL9K_RIGHT_PROMPT_ELEMENTS)
  [[ -n ${segments[(r)kubecontext]} && -n $commands[kubectl] && $names =~ '^[a-zA-Z0-9_.-]+([|][a-zA-Z0-9_.-]+)*$' &&
     ${#names} -le 1024 && $functions[prompt_kubecontext] == *'kubectl config view'* &&
     $functions[_p9k_widget_hook] == *'_p9k_display_segment'* && -n $functions[_p9k_set_prompt] ]] || return 0
  local fifo=$_rakit_integration_dir/kube
  zmodload zsh/system && /usr/bin/mkfifo -m 600 "$fifo" &&
    sysopen -rw -o cloexec -u _rakit_kube_fd "$fifo" &&
    zle -F $_rakit_kube_fd _rakit_kube_request || return 0
  functions -c prompt_kubecontext _rakit_kube_original || return 0
  functions -c _p9k_display_segment _rakit_kube_display || return 0
  prompt_kubecontext() { :; }
  _p9k_display_segment() {
    _rakit_kube_display "$@"
    if [[ $2 == *[lr]kubecontext && $3 == show ]]; then
      _rakit_kube_load
    fi
  }
  builtin printf '\033]777;rakit;RAKIT_NATIVE_TOKEN;kube-commands;%s\007' "$names"
}
