# Powerlevel10k fixes its dump path at load time and includes TERM_PROGRAM in its cache key.
_rakit_rc_file=${_rakit_user_dotdir:-$HOME}/.zshrc
_rakit_cache_root=${XDG_CACHE_HOME:-$HOME/.cache}
function _rakit_mentions_p10k() {
  emulate -L zsh
  # Avoid a grep process for ordinary startup files. Keep large files streaming.
  local -a files=("$1"(N-.L-262145))
  if [[ ! -o xtrace && ! -o allexport && -n $files[1] ]]; then
    local text=$(<"$1")
    [[ ${(L)text} == *(powerlevel10k|.p10k.zsh|p10k-instant-prompt)* ]]
  else
    /usr/bin/grep -Eiq 'powerlevel10k|[.]p10k[.]zsh|p10k-instant-prompt' "$1"
  fi
}
if [[ $_rakit_cache_root == /* && -f $_rakit_rc_file && -r $_rakit_rc_file &&
      ${parameters[XDG_CACHE_HOME]-} != *readonly* ]] &&
   _rakit_mentions_p10k "$_rakit_rc_file"; then
  _rakit_old_cache=${XDG_CACHE_HOME-}
  _rakit_had_cache=${+XDG_CACHE_HOME}
  XDG_CACHE_HOME=$_rakit_cache_root/rakit/p10k
  # Cached theme code can reset GITSTATUS_CACHE_DIR before starting its helper.
  if [[ -z ${GITSTATUS_CACHE_DIR-} && -d $_rakit_cache_root/gitstatus &&
        ! -e $XDG_CACHE_HOME/gitstatus && ! -L $XDG_CACHE_HOME/gitstatus ]]; then
    /bin/mkdir -p "$XDG_CACHE_HOME" && /bin/ln -s "$_rakit_cache_root/gitstatus" "$XDG_CACHE_HOME/gitstatus" 2>/dev/null || :
  fi
fi
unfunction _rakit_mentions_p10k
{
# RAKIT_LOCAL_RC
} always {
  if (( ${+_rakit_had_cache} )); then
    if [[ ${XDG_CACHE_HOME-} == "$_rakit_cache_root/rakit/p10k" ]]; then
      if (( _rakit_had_cache )); then XDG_CACHE_HOME=$_rakit_old_cache; else unset XDG_CACHE_HOME; fi
    fi
    unset _rakit_old_cache _rakit_had_cache
  fi
  unset _rakit_rc_file _rakit_cache_root
}
