operation=$1
cd -- "$2" || exit 1
export LC_ALL=C GIT_OPTIONAL_LOCKS=0

git() {
  command git --no-pager --literal-pathspecs -c core.fsmonitor=false "$@"
}

inside() {
  case $1 in "$root"|"${root%/}/"*) return 0;; *) return 1;; esac
}

case $operation in
  ssh-config)
    [ -f "$HOME/.ssh/config" ] && [ -r "$HOME/.ssh/config" ] || exit 0
    head -c 131072 -- "$HOME/.ssh/config"
    ;;
  list|names)
    root=$(pwd -P) || exit 1
    [ "$operation" = names ] || [ ! -L "$3" ] || exit 1
    cd -- "$3" || exit 1
    [ "$operation" = names ] || inside "$(pwd -P)" || exit 1
    count=0
    for entry in ./* ./.[!.]* ./..?*; do
      if [ "$operation" = names ] && [ -d "$entry" ]; then kind=d
      elif [ -L "$entry" ]; then kind=l
      elif [ -d "$entry" ]; then kind=d
      elif [ -f "$entry" ]; then kind=f
      else continue
      fi
      if [ "$count" -ge 500 ]; then printf '!\000'; break; fi
      printf '%s%s\000' "$kind" "${entry#./}"
      count=$((count + 1))
    done
    ;;
  preview)
    root=$(pwd -P) || exit 1
    parent=$(cd -- "${3%/*}/" && pwd -P) || exit 1
    inside "$parent" || exit 1
    path="${parent%/}/${3##*/}"
    [ ! -L "$path" ] && [ -f "$path" ] || exit 1
    head -c 65537 -- "$path"
    ;;
  history)
    [ -f "$3" ] && [ -r "$3" ] && [ -O "$3" ] || exit 0
    tail -c 200000 -- "$3"
    ;;
  image)
    root=$(pwd -P) || exit 1
    parent=$(cd -- "${3%/*}/" && pwd -P) || exit 1
    inside "$parent" || exit 1
    path="${parent%/}/${3##*/}"
    [ ! -L "$path" ] && [ -f "$path" ] || exit 1
    head -c 8388609 -- "$path"
    ;;
  makefile)
    root=$(pwd -P) || exit 1
    shift 2
    for path; do
      case $path in */*) parent=${path%/*};; *) parent=.;; esac
      parent=$(cd -- "./$parent" 2>/dev/null && pwd -P) || continue
      inside "$parent" || continue
      path="${parent%/}/${path##*/}"
      [ ! -L "$path" ] && [ -f "$path" ] || continue
      head -c 65537 -- "$path"
      break
    done
    ;;
  aliases)
    # Exits 1 when there are none.
    git config --null --get-regexp '^alias\.' || true
    ;;
  branch)
    git symbolic-ref --quiet --short HEAD || git rev-parse --short HEAD
    ;;
  changes)
    git status --porcelain=v1 -z --untracked-files=all --ignore-submodules=all
    ;;
  summary)
    git status --porcelain=v1 -b -z --untracked-files=all --ignore-submodules=all
    ;;
  refs)
    if [ "$3" = all ]; then set -- refs/heads/ refs/remotes/ refs/tags/
    else set -- refs/heads/; fi
    git for-each-ref --count=3000 --format='%(refname)' "$@"
    ;;
  git-file)
    root=$(git rev-parse --show-toplevel) && cd -P -- "$root" || exit 1
    root=$(pwd -P) || exit 1
    case $3 in
      staged) git show --no-ext-diff --no-textconv --no-color ":$4";;
      untracked)
        path=$4
        case $path in
          */*) cd -P -- "${path%/*}" && [ "$(pwd -P)" = "${root%/}/${path%/*}" ] || exit 1
               path=${path##*/};;
        esac
        [ ! -L "./$path" ] && [ -f "./$path" ] || exit 1
        head -c 262145 -- "./$path";;
      *) exit 1;;
    esac
    ;;
  diff)
    root=$(git rev-parse --show-toplevel) && cd -- "$root" || exit 1
    case $3 in
      staged)
        set -- --cached -- "$4" "${5:-$4}"
        ;;
      modified) set -- -- "$4";;
      *) exit 1;;
    esac
    git diff --no-ext-diff --no-textconv --no-color --unified=3 --src-prefix=a/ --dst-prefix=b/ --ignore-submodules=all "$@"
    ;;
  *) exit 1;;
esac
