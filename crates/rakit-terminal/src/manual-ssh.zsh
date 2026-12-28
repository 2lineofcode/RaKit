# Keep existing SSH functions and explicit command/bypass invocations under user control.
if (( ! ${+functions[ssh]} )); then
  typeset -gi _rakit_ssh_generation=0
  function ssh() {
    local -a original=("$@")
    local destination='' config line remotecommand=none sessiontype=default requesttty=auto stdinnull=no forkafter=no result
    local controlmaster=false controlpath=none controlpersist=no custom_mux=no
    # For the offer to save the host: only options a saved host can reproduce.
    local login='' port='' savable=yes
    if [[ ! -t 0 || ! -t 1 ]]; then command ssh "$@"; return $?; fi
    while (( $# )); do
      case $1 in
        -o)
          if (( $# < 2 )); then command ssh "${original[@]}"; return $?; fi
          case ${${(L)2}%%[=[:space:]]*} in
            controlmaster|controlpath|controlpersist) custom_mux=yes;;
          esac
          savable=no
          shift 2;;
        -p|-l|-i|-F|-J|-b|-c|-m|-e)
          if (( $# < 2 )); then command ssh "${original[@]}"; return $?; fi
          case $1 in
            -p) [[ -n $port ]] || port=$2;;
            -l) [[ -n $login ]] || login=$2;;
            -e) ;;
            *) savable=no;;
          esac
          shift 2;;
        -4|-6|-A|-a|-C|-K|-k|-v|-vv|-vvv|-q|-X|-x|-Y|-y|-t|-tt) shift;;
        --) shift; if (( $# )); then destination=$1; shift; fi; break;;
        # shortcut: attached/combined options stay raw, extend with verified option fixtures when needed.
        -*) command ssh "${original[@]}"; return $?;;
        *) destination=$1; shift; break;;
      esac
    done
    if [[ -z $destination ]] || (( $# )); then command ssh "${original[@]}"; return $?; fi
    builtin printf '\033]777;rakit;RAKIT_CONTROL;ssh-check\007'
    # Resolve configured RemoteCommand/SessionType without overriding them for an interactive bootstrap.
    # Isolate the preflight and its Match exec children so timeout or Ctrl+C can reap it.
    if config=$(/usr/bin/perl -MPOSIX=setpgid -e '
      my $pid = fork();
      exit 125 unless defined $pid;
      if (!$pid) {
        setpgid(0, 0) == 0 or exit 125;
        exec { "ssh" } "ssh", "-G", @ARGV;
        exit 125;
      }
      setpgid($pid, $pid);
      my $cancel = sub {
        my ($code) = @_;
        kill "KILL", -$pid;
        waitpid($pid, 0);
        exit $code;
      };
      $SIG{ALRM} = sub { $cancel->(124) };
      $SIG{INT} = sub { $cancel->(130) };
      $SIG{TERM} = sub { $cancel->(143) };
      $SIG{HUP} = sub { $cancel->(129) };
      alarm 5;
      waitpid($pid, 0) == $pid or exit 125;
      exit ($? & 127 ? 125 : $? >> 8);
    ' -- "${original[@]}" </dev/null 2>/dev/null)
    then result=0; else result=$?; fi
    case $result in
      124) builtin print -u2 -- 'SSH configuration check timed out. Check your OpenSSH configuration.'; return 124;;
      125) builtin print -u2 -- 'Unable to check SSH configuration.'; return 125;;
      129|130|143) return $result;;
      0) ;;
      *) builtin printf '\033]777;rakit;RAKIT_CONTROL;ssh-opening\007'
         command ssh "${original[@]}"; return $?;;
    esac
    for line in ${(f)config}; do
      case $line in
        'remotecommand '*) remotecommand=${line#remotecommand };;
        'sessiontype '*) sessiontype=${line#sessiontype };;
        'requesttty '*) requesttty=${line#requesttty };;
        'stdinnull '*) stdinnull=${line#stdinnull };;
        'forkafterauthentication '*) forkafter=${line#forkafterauthentication };;
        'controlmaster '*) controlmaster=${line#controlmaster };;
        'controlpath '*) controlpath=${line#controlpath };;
        'controlpersist '*) controlpersist=${line#controlpersist };;
      esac
    done
    if [[ $remotecommand != none || $sessiontype == none || $sessiontype == subsystem || $requesttty == no || $stdinnull == yes || $forkafter == yes ]]; then
      builtin printf '\033]777;rakit;RAKIT_CONTROL;ssh-opening\007'
      command ssh "${original[@]}"; return $?
    fi
    # shortcut: custom multiplexing stays raw until remote tools own a control socket.
    if [[ $custom_mux == yes || $controlmaster != (false|no) || $controlpath != none || $controlpersist != no ]]; then
      builtin printf '\033]777;rakit;RAKIT_CONTROL;ssh-opening\007'
      command ssh "${original[@]}"; return $?
    fi
    local dir=RAKIT_SOCKET_DIR socket=''
    local -a mux=()
    (( _rakit_ssh_generation += 1 ))
    if [[ -n $dir ]]; then
      socket="$dir/m-$_rakit_ssh_generation"
      mux=(-oControlMaster=yes -oControlPersist=no -S "$socket")
    fi
    builtin printf '\033]777;rakit;RAKIT_CONTROL;ssh-enter\007'
    if [[ $savable == yes && $destination$login$port != *[^A-Za-z0-9._@-]* ]]; then
      builtin printf '\033]777;rakit;RAKIT_CONTROL;ssh-target;%s\036%s\036%s\007' "$destination" "$login" "$port"
    fi
    local resolved=''
    for line in ${(f)config}; do
      [[ $line == 'port '* ]] && resolved=${line#port }
    done
    result=130
    {
      # A subshell, so the askpass settings reach this ssh and nothing else.
      (
        setopt localoptions noksharrays
        local -a strict=() reply=()
        local answer="$dir/a-$_rakit_ssh_generation"
        integer tries=0
        if [[ -n $socket && $resolved == <-> ]] && zmodload zsh/system zsh/zselect 2>/dev/null; then
          builtin printf '\033]777;rakit;RAKIT_CONTROL;ssh-auth;%s\036%s\036%s\007' "$sysparams[pid]" "$resolved" "$_rakit_ssh_generation"
          while [[ ! -e $answer ]] && (( tries++ < 200 )); do zselect -t 1; done
          [[ -r $answer ]] && reply=(${(f)"$(<$answer)"})
          /bin/rm -f -- "$answer"
          if (( $#reply >= 2 )); then
            export SSH_ASKPASS=$reply[1] SSH_ASKPASS_REQUIRE=force RAKIT_NATIVE_SSH_ASKPASS_SOCKET=$reply[2]
            # Set with a saved password: confirm an unknown key, as for a saved host.
            [[ ${reply[3]-} == strict ]] && strict=(-oStrictHostKeyChecking=ask)
          fi
        fi
        # `=ssh` is the program itself, keeping the PID reported above.
        exec =ssh -tt "${strict[@]}" "${mux[@]}" "${original[@]}" RAKIT_BOOTSTRAP
      )
      result=$?
    } always {
      if [[ -n $socket ]]; then /bin/rm -f -- "$socket"; fi
      builtin printf '\033]777;rakit;RAKIT_CONTROL;ssh-leave\007'
    }
    return "$result"
  }
fi
