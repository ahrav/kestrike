#!/usr/bin/env bash
# Prints the SHA-256 digest of every install header native/bindings.h
# includes, in byte-sorted path order, each as "<path relative to includedir>\0<bytes>".
# Usage: header-digest.sh <includedir> <cflags...>
#
# Each header's name record is a file in a scratch directory, so one cat
# process streams every record and its header in order.
set -euo pipefail
export LC_ALL=C
# For a relative `cd` operand whose first component is neither `.` nor `..`, CDPATH can direct Bash to another
# directory, and Bash prints that path before the digest.
unset CDPATH
# A relative TMPDIR resolves against the caller's working directory.
[[ ${TMPDIR:-/} == /* ]] || export TMPDIR=$PWD/$TMPDIR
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
names=$(mktemp -d)
trap 'rm -rf "$names"' EXIT
files=()
for i in "${!headers[@]}"; do
  printf '%s\0' "${headers[i]}" >"$names/$i"
  files+=("$names/$i" "$includedir/${headers[i]}")
done
sum=$(cat "${files[@]}" | sha256sum)
echo "${sum%% *}"
