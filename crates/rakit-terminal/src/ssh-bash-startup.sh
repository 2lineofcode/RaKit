# Match Bash login startup while retaining the private rcfile entry point.
# shortcut: startup sees a non-login Bash, install an opt-in login hook if that distinction is needed.
if [[ -r /etc/profile ]]; then
  builtin source /etc/profile
elif [[ -r /etc/bash.bashrc ]]; then
  builtin source /etc/bash.bashrc
fi
# Keep configurations that only have a .bashrc working.
for _rakit_profile in ~/.bash_profile ~/.bash_login ~/.profile ~/.bashrc; do
  if [[ -r $_rakit_profile ]]; then
    builtin source "$_rakit_profile"
    break
  fi
done
unset _rakit_profile
# Multiline drafts need bracketed paste, which Bash before 5.1 leaves off.
builtin bind 'set enable-bracketed-paste on' 2>/dev/null
