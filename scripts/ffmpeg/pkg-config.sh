#!/bin/bash
# The little of pkg-config that ffmpeg's configure asks for. It knows only the .pc files build.sh writes into
# OVS_PC_DIR, so nothing else that happens to be on the machine can get into the build.
want=() mode= quiet=1
err() { [ -n "$quiet" ] || echo "$*" >&2; }
for a in "$@"; do
  case $a in
    --version) echo 0.29.2; exit 0 ;;
    --exists) mode=exists ;;
    --print-errors) quiet= ;;
    --cflags) mode=Cflags ;;
    --cflags-only-I) mode=I ;;
    --libs) mode=Libs ;;
    --modversion) mode=Version ;;
    --variable=*) mode=var:${a#*=} ;;
    --static) ;;
    -*) echo "pkg-config.sh: unknown option $a" >&2; exit 2 ;;
    *) read -ra w <<<"$a"; want+=("${w[@]}") ;;
  esac
done
prefix=$OVS_PC_PREFIX
field() { sed -n "s/^$2: *//p" "$1" | sed "s|\${prefix}|$prefix|g"; }
newer() { [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | head -1)" = "$2" ]; } # $1 >= $2
out= i=0
while [ $i -lt ${#want[@]} ]; do
  name=${want[$i]} op=${want[$((i + 1))]:-}
  f="$OVS_PC_DIR/$name.pc"
  [ -f "$f" ] || { err "pkg-config.sh: no $name here"; exit 1; }
  have=$(field "$f" Version)
  case $op in
    '>='|'<'|'='|'>'|'<=')
      v=${want[$((i + 2))]} i=$((i + 3)) ok=
      case $op in
        '>=') newer "$have" "$v" && ok=1 ;;
        '<=') newer "$v" "$have" && ok=1 ;;
        '=') [ "$have" = "$v" ] && ok=1 ;;
        '<') newer "$have" "$v" || ok=1 ;;
        '>') newer "$v" "$have" || ok=1 ;;
      esac
      [ -n "$ok" ] || { err "pkg-config.sh: $name is $have, not $op $v"; exit 1; } ;;
    *) i=$((i + 1)) ;;
  esac
  case $mode in
    Cflags|I) out+="$(field "$f" Cflags) " ;;
    Libs) out+="$(field "$f" Libs) " ;;
    Version) out+="$have " ;;
    var:prefix) out+="$prefix " ;;
    var:includedir) out+="$prefix/include " ;;
  esac
done
[ -z "$out" ] || echo "${out% }"
