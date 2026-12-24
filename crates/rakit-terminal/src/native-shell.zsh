function _rakit_native_prompt() {
  local command_status=$?
  local LC_ALL=C
  local directory=$PWD home_dir=$HOME
  local cd_path=${CDPATH-}
  [[ $directory != *[[:cntrl:]]* && ${#directory} -le 4096 ]] || directory=''
  [[ $home_dir != *[[:cntrl:]]* && ${#home_dir} -le 4096 ]] || home_dir=''
  [[ $cd_path != *[[:cntrl:]]* && ${#cd_path} -le 4096 ]] || cd_path=''
  builtin printf '\033]777;rakit;RAKIT_NATIVE_TOKEN;ready;%s\036%s\036%s\036%d\007' "$directory" "$home_dir" "$cd_path" "$command_status"
}

function _rakit_native_command() {
  builtin printf '\033]777;rakit;RAKIT_NATIVE_TOKEN;busy\007'
}

precmd_functions+=(_rakit_native_prompt)
preexec_functions+=(_rakit_native_command)
unset HISTFILE
SAVEHIST=0
