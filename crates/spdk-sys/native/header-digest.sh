#!/usr/bin/env bash
# Prints the SHA-256 digest of every install header native/bindings.h
# includes, in byte-sorted path order, each as "<path relative to includedir>\0<bytes>".
# Usage: header-digest.sh [--prefixes <install prefix> <record prefix>] <includedir> <cflags...>
#
# With --prefixes, a header's bytes are hashed with every occurrence of the
# quoted lead of a path at the install's prefix, `"<install prefix>/`,
# replaced by the same lead at the record's prefix, `"<record prefix>/`. An
# install whose headers differ from a record's in their prefix alone then has
# the record's digest. The two prefixes are literal bytes and hold no line
# feed. A path that a header holds as a fixed literal under the install's
# prefix is rewritten as well, so an install at such a prefix digests
# otherwise than a record taken at another. Without the option, and with two
# equal prefixes, the raw bytes are hashed. regenerate.sh takes a record's
# digest without the option, so a record holds the raw digest of the install
# it was taken from.
#
# Each header's name record is a file in a scratch directory, so one cat
# process streams every record and its header in order.
set -euo pipefail
export LC_ALL=C
cd "$(dirname "$0")"
from='' to=''
if [ "${1:-}" = --prefixes ]; then
  [ $# -ge 4 ] && [[ $2$3 != *$'\n'* ]] \
    || { echo "header-digest.sh: --prefixes takes an install prefix and a record prefix without a line feed, ahead of <includedir>" >&2; exit 2; }
  from="\"$2/" to="\"$3/"
  shift 3
fi
includedir=$1
shift
# The install's headers are the files cc lists whose path opens with the include root and a slash. The two are
# compared as strings of bytes, which no shell option and no byte of the root changes: a `.` or a `[` in the root
# stands for itself. A listing with no such file fails.
root=$includedir/
listed=$(cc "$@" -I. -M -MT x bindings.h | tr ' \\' '\n\n' | sort -u)
headers=()
while IFS= read -r path; do
  if [ "${path:0:${#root}}" = "$root" ]; then headers+=("$path"); fi
done <<<"$listed"
[ ${#headers[@]} -gt 0 ] || { echo "header-digest.sh: cc lists no header under $includedir" >&2; exit 1; }
names=$(mktemp -d)
trap 'rm -rf "$names"' EXIT
# The paths of the headers that hold the install's lead, each between two line feeds. One grep finds them, so
# the filter below starts for those headers alone; grep -F reads the lead as fixed bytes and exits 1 where no
# header holds it.
holders=$'\n'
if [ "$from" != "$to" ]; then
  holders+=$(grep -lF -e "$from" -- "${headers[@]}")$'\n' || [ $? -eq 1 ]
  # sed reads a pattern and a replacement, so each byte it reads as syntax in either is escaped and both stand
  # for their own bytes.
  pattern=$(printf '%s' "$from" | sed 's|[[\\.*^$/]|\\&|g')
  replacement=$(printf '%s' "$to" | sed 's|[\\&/]|\\&|g')
fi
files=()
for i in "${!headers[@]}"; do
  printf '%s\0' "${headers[i]#"$includedir"/}" >"$names/$i"
  if [[ $holders == *$'\n'"${headers[i]}"$'\n'* ]]; then
    sed "s/$pattern/$replacement/g" "${headers[i]}" >"$names/$i.h"
    files+=("$names/$i" "$names/$i.h")
  else
    files+=("$names/$i" "${headers[i]}")
  fi
done
sum=$(cat "${files[@]}" | sha256sum)
echo "${sum%% *}"
