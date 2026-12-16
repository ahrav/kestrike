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
# prefix is rewritten as well. An install at a prefix that leads such a path
# therefore digests otherwise than a record taken at another prefix, and an
# install that holds such a path under its own prefix, where a record holds
# it under the record's, digests as that record. Without the option, and
# with two equal prefixes, the raw bytes are hashed. regenerate.sh takes a
# record's digest without the option, so a record holds the raw digest of
# the install it was taken from.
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
# cc writes its listing as a Make rule: names between spaces, a backslash at the end of each line but the last,
# a backslash ahead of a space, a tab or a `#` that a name holds, and two dollar signs for one. Split at its
# spaces, a name with such a backslash, or with a backslash of its own, falls into parts, and a name with a dollar
# sign reads as another name; a file that stands at a part's name or at the doubled name would be hashed in the
# header's place. So a line that holds a dollar sign, or a backslash anywhere but at its end, is refused by the
# name that holds it. The listing's last line ends in no backslash of cc's, so one that does ends in a name's own
# and is refused by that name. Of every other line, the install's headers are the names that open with the
# include root and a slash. awk compares the two as strings of bytes, in the C locale this script sets, so no
# byte of the root is read as syntax: a `.` or a `[` in the root stands for itself. A listing with no such file
# fails.
list=$(cc "$@" -I. -M -MT x bindings.h | ROOT="$includedir/" awk -F'[ ]' '
  function refuse(name) {
    print "header-digest.sh: cc lists a file whose name holds a space, a tab, a number sign, a backslash or a dollar sign, which the digest does not read: " \
      name >"/dev/stderr"
    refused = 1
    exit 1
  }
  match($0, /([^ \\]|\\.)*(\\.|[$])([^ \\]|\\.)*/) { refuse(substr($0, RSTART, RLENGTH)) }
  { last = $0; sub(/\\$/, ""); for (i = 1; i <= NF; i++) if (index($i, ENVIRON["ROOT"]) == 1) print $i }
  END { if (!refused && last ~ /\\$/) { sub(/^.* /, "", last); refuse(last) } }' | sort -u)
[ -n "$list" ] || { echo "header-digest.sh: cc lists no header under $includedir" >&2; exit 1; }
mapfile -t headers <<<"$list"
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
