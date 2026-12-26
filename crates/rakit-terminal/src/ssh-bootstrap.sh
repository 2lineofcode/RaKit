raw_shell() {
  printf '\033]777;rakit;RAKIT_REMOTE_TOKEN;ssh-raw\007'
  exec "${SHELL:-/bin/sh}" -il
}

case ${SHELL##*/} in
  bash)
    "$SHELL" -c '(( BASH_VERSINFO[0] > 4 || BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4 ))' ||
      raw_shell
    ;;
  zsh) ;;
  *) raw_shell ;;
esac
if [ -z "${LC_ALL:-}" ] && [ -z "${LC_COLLATE:-}" ]; then
  export LC_COLLATE=C
fi
printf '\033]777;rakit;RAKIT_REMOTE_TOKEN;ssh-shell\007'
saved_umask=$(umask)
umask 077
dir=$(mktemp -d "${TMPDIR:-/tmp}/rakit-ssh.XXXXXXXX") ||
  { umask "$saved_umask"; raw_shell; }
trap 'rm -rf -- "$dir"' EXIT
trap 'exit 129' HUP
trap 'exit 143' TERM
