#!/usr/bin/env bash
# Prints the SHA-256 digest of every install header native/bindings.h
# includes, in byte-sorted path order, each as "<path relative to includedir>\0<bytes>".
# Usage: header-digest.sh <includedir> <cflags...>
#
# One pipe carries each header's name record and then the header's bytes to
# sha256sum, so the script keeps no file between its compiler and its digest.
set -euo pipefail
export LC_ALL=C
# For a relative `cd` operand whose first component is neither `.` nor `..`, CDPATH can direct Bash to another
# directory, and Bash prints that path before the digest.
unset CDPATH
# A relative TMPDIR resolves against the caller's working directory.
[[ ${TMPDIR:-/} == /* ]] || export TMPDIR=$PWD/$TMPDIR
# A relative entry of PATH, the empty one included, names a directory under the caller's working directory,
# where the caller's own `cc` starts are looked up.
if [ -n "${PATH+set}" ]; then
  rest=$PATH: path=
  while [ -n "$rest" ]; do
    entry=${rest%%:*} rest=${rest#*:}
    [[ $entry == /* ]] || entry=$PWD${entry:+/$entry}
    path+=${path:+:}$entry
  done
  export PATH=$path
fi
cd "$(dirname "$0")"
includedir=$1
shift
physical=$(cd -P -- "$includedir" && pwd) \
  || { echo "header-digest.sh: $includedir is no directory this user can enter" >&2; exit 1; }
kept=("PATH=${PATH-}")
[ -z "${HOME+set}" ] || kept+=("HOME=$HOME")
[ -z "${TMPDIR+set}" ] || kept+=("TMPDIR=$TMPDIR")
list=$(env -i "${kept[@]}" cc "$@" -I. -M -MT x bindings.h | tr ' \\' '\n\n')
relative=()
while IFS= read -r name; do
  case $name in
    "$includedir"/*) relative+=("${name#"$includedir"/}") ;;
    "$physical"/*) relative+=("${name#"$physical"/}") ;;
  esac
done <<<"$list"
[ "${#relative[@]}" -gt 0 ] || {
  echo "header-digest.sh: the compiler names no header of native/bindings.h under $includedir or $physical" >&2
  exit 1
}
sorted=$(printf '%s\n' "${relative[@]}" | sort -u) && [ -n "$sorted" ] \
  || { echo "header-digest.sh: sorting the header names failed" >&2; exit 1; }
mapfile -t headers <<<"$sorted"
sum=$(for header in "${headers[@]}"; do
  printf '%s\0' "$header" && cat -- "$includedir/$header" || exit 1
done | sha256sum)
echo "${sum%% *}"
