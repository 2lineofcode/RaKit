# Resolve only installed versions. Leave project selection and unknown aliases to NVM.
function _rakit_try_nvm() {
  emulate -L zsh
  local MATCH MBEGIN MEND match mbegin mend
  local root=${NVM_DIR%/} current version alias_file bin
  [[ $root == /* && -f $root/nvm.sh && -s $root/nvm.sh && -r $root/nvm.sh ]] || return 1
  (( ! $+functions[nvm] )) || return 1
  current=$(whence -p node)
  if [[ $1 == auto && $current == "$root"/versions/node/v<->.<->.<->/bin/node ]]; then
    bin=${current:h}
  else
    [[ $1 != auto || $current != "$root"/* ]] || return 1
    alias_file=$root/alias/default
    # default -> lts/* -> lts/<codename> -> version
    local -a files
    repeat 3; do
      files=("$alias_file"(N-.L-129))
      [[ -n $files[1] && -r $alias_file ]] || return 1
      version=$(<"$alias_file")
      [[ $version == lts/\* || $version =~ '^lts/[a-zA-Z0-9_-]+$' ]] || break
      alias_file=$root/alias/$version
    done
    if [[ $version == node ]]; then
      version=v
    elif [[ $version =~ '^v?[0-9]+([.][0-9]+){0,2}$' ]]; then
      version=v${version#v}.
    else
      return 1
    fi
    for current in "$root"/versions/node/v<->.<->.<->/bin/node(N-*nOn); do
      [[ ${current:h:h:t}. == "$version"* ]] || continue
      bin=${current:h}
      break
    done
    [[ -n $bin ]] || return 1
    path=("$bin" "${(@)path:#$root/versions/node/*/bin}")
  fi
  export NVM_BIN=$bin NVM_INC=${bin:h}/include/node
  typeset -g _rakit_lazy_node=$bin/node
  nvm() {
    unset _rakit_lazy_node
    unfunction nvm
    builtin source "$NVM_DIR/nvm.sh" --no-use || return
    nvm "$@"
  }
}

# Match complete loader lines only. The shell itself evaluates NVM_DIR at the original call site.
function _rakit_prepare_nvm() {
  emulate -L zsh
  local -a files=("$1"(N-.L-262145))
  [[ -n $files[1] && -r $1 ]] || return 1
  local text=$'\n'$(<"$1")$'\n'
  [[ $text == *nvm.sh* && $text != *'<<'* && $text != *'$0'* && $text != *'%N'* && $text != *'%x'* ]] || return 1
  local nl=$'\n' ws='[[:blank:]]*' gap='[[:blank:]]+'
  local file='"[$](NVM_DIR|[{]NVM_DIR[}])/nvm[.]sh"'
  local test="${gap}-s${gap}${file}${gap}"
  local guard="((\\[${test}\\]|\\[\\[${test}\\]\\])${ws}&&${ws})?"
  local loader='(source|\\?[.])'
  local comment="(${gap}# [Tt]his loads nvm)?"
  local use="${ws}nvm${gap}use${gap}--silent${gap}default${ws}"
  local pattern="${nl}${ws}${guard}${loader}${gap}${file}${comment}${ws}${nl}(${use}${nl})?"
  local MATCH MBEGIN MEND match mbegin mend mode=auto
  [[ $text =~ $pattern ]] || return 1
  [[ -n $match[-1] ]] && mode=default
  local replacement="${nl}if ! _rakit_try_nvm $mode; then${MATCH}fi${nl}"
  typeset -g _rakit_text="${text[1,MBEGIN-1]}$replacement${text[MEND+1,-1]}"
}

_rakit_rc=${ZDOTDIR-$HOME}/.zshrc
if [[ ! -o xtrace && ! -o allexport ]] && _rakit_prepare_nvm "$_rakit_rc"; then
  # Use a pipe so the edited startup file never touches disk.
  builtin source <(builtin print -r -- "unset _rakit_text${_rakit_text}")
elif [[ -r $_rakit_rc ]]; then
  builtin source "$_rakit_rc"
fi
unset _rakit_rc _rakit_text
unfunction _rakit_prepare_nvm _rakit_try_nvm

# Powerlevel10k hashes the entire Node executable on a cold cache. Reuse only our own selection.
if [[ -n ${_rakit_lazy_node-} && ${functions[_p9k_nvm_ls_current]-} == *_p9k_cached_cmd*node*--version* ]] &&
   functions -c _p9k_nvm_ls_current _rakit_p10k_current; then
  _p9k_nvm_ls_current() {
    if [[ -n ${_rakit_lazy_node-} && ${commands[node]-} == "$_rakit_lazy_node" ]]; then
      _p9k__ret=${_rakit_lazy_node:h:h:t}
    else
      _rakit_p10k_current
    fi
  }
fi
