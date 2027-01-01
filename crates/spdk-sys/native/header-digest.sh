#!/usr/bin/env bash
# Prints the header digest of an install: the SHA-256 of one stream that holds, for every install header
# native/bindings.h includes, in the byte order of the headers' paths below the include root, that path, a
# NUL byte and the header's bytes. The stream frames each name by its NUL byte and no header by a length,
# so the digest states that stream and no more: two header sets of one stream have one digest.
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
# The script starts its compiler as the build script starts the shim's: in the crate's directory, with
# `-Inative` ahead of the install's flags and the source as `native/bindings.h`, under PATH, HOME and TMPDIR
# alone. The two then resolve a name to one file, a forced include that GCC looks up in its working
# directory among them.
#
# Of what the script reads and does not write, two take a form it must hold them to: its caller's words and
# what its compiler says of itself. This table states the one form of each that the script reads. It refuses
# every other form by a line that names the word or the driver and the row.
#
# Of its caller's words:
#
#   C1  The include root opens with `/`. The compiler reads a relative root from its working directory,
#       and the script names each header by the root's path.
#   C2  A forced file is the word behind a word `-include`. A word that opens with `-include`,
#       `--include`, `-imacros` or `--imacros` and is not the word `-include` spells a forced file in
#       a form the script does not read, and is refused by the word.
#   C3  GCC looks a forced file up in its working directory ahead of its search directories. Each name
#       of the listing that is a forced file, or ends in a slash and a forced file, opens with the
#       include root, as spelled or as resolved, and a slash. Another such name is a file that the
#       compiler read in the install's place and the digest does not cover, and is refused by the
#       flag's file and the name.
#
# Of the driver:
#
#   D1  `cc -v` exits 0 and writes on standard error a line that opens with `gcc version `, which GCC's
#       driver writes of itself. The script reads a dependency listing as GCC writes one. Another driver
#       is refused by the first line it wrote there: Clang writes a slash in the place of a name's
#       backslash, which the refusal of an escaped name cannot see.
#
# One pipe carries each header's name record and then the header's bytes to
# sha256sum, so the script keeps no file between its compiler and its digest.
set -euo pipefail
export LC_ALL=C
# A shell that inherits BASHOPTS can start with `nocasematch` on, and each match below would then be blind to
# case: row D1 would take another driver's banner for GCC's and row C2 another word for `-include`. With the
# option off, every match of this script reads the bytes it names.
shopt -u nocasematch
# For a relative `cd` operand whose first component is neither `.` nor `..`, CDPATH can direct Bash to another
# directory, and Bash prints that path before the digest.
unset CDPATH
# A relative TMPDIR resolves against the caller's working directory. Bash keeps the path of that directory as it
# read it at its start, the text PWD shows, and that path names another directory once the caller's was renamed:
# the program `pwd` reads the directory the process stands in. A plain assignment ends the script where `pwd`
# fails, which an `export` of the same words passes over.
[[ ${TMPDIR:-/} == /* ]] || { TMPDIR=$(env pwd -P)/$TMPDIR; export TMPDIR; }
# A relative entry of PATH, the empty one included, names a directory under the caller's working directory,
# where the caller's own `cc` starts are looked up.
if [ -n "${PATH+set}" ]; then
  rest=$PATH: path=
  while [ -n "$rest" ]; do
    entry=${rest%%:*} rest=${rest#*:}
    [[ $entry == /* ]] || entry=$(env pwd -P)${entry:+/$entry}
    path+=${path:+:}$entry
  done
  export PATH=$path
fi
# Bash forms a logical `cd` from that kept path as well. A physical `cd` hands the relative operand to the kernel,
# which resolves it from the directory the process stands in, so a script started by a relative path reads the
# bindings of the checkout it was started in. The directory is the crate's, where the build script compiles the
# shim.
cd -P -- "$(dirname -- "$0")/.."
from='' to=''
if [ "${1:-}" = --prefixes ]; then
  [ $# -ge 4 ] && [[ $2$3 != *$'\n'* ]] \
    || { echo "header-digest.sh: --prefixes takes an install prefix and a record prefix without a line feed, ahead of <includedir>" >&2; exit 2; }
  from="\"$2/" to="\"$3/"
  shift 3
fi
includedir=$1
shift
[[ $includedir == /* ]] || {
  echo "header-digest.sh: the include root $includedir does not open with \`/\`, and the compiler reads a relative root from its working directory (row C1)" >&2
  exit 1
}
physical=$(cd -P -- "$includedir" && pwd) \
  || { echo "header-digest.sh: $includedir is no directory this user can enter" >&2; exit 1; }
# Row C2. The forced files, each behind a line feed.
words=("$@") forced=
for ((word = 0; word < ${#words[@]}; word++)); do
  case ${words[word]} in
    -include)
      word=$((word + 1))
      forced+=${words[word]-}$'\n'
      ;;
    -include* | --include* | -imacros* | --imacros*)
      echo "header-digest.sh: the flag ${words[word]} spells a forced file in a form the digest does not read; it reads the file behind the word \`-include\` alone (row C2)" >&2
      exit 1
      ;;
  esac
done
kept=("PATH=${PATH-}")
[ -z "${HOME+set}" ] || kept+=("HOME=$HOME")
[ -z "${TMPDIR+set}" ] || kept+=("TMPDIR=$TMPDIR")
# Row D1. GCC writes what it says of itself on standard error.
banner=$(env -i "${kept[@]}" cc -v 2>&1 > /dev/null) \
  || { echo "header-digest.sh: \`cc -v\` failed, so the script cannot tell its driver (row D1)" >&2; exit 1; }
[[ $'\n'$banner == *$'\n''gcc version '* ]] || {
  echo "header-digest.sh: cc is not GCC, whose dependency listing alone the digest reads (row D1); \`cc -v\` wrote: ${banner%%$'\n'*}" >&2
  exit 1
}
# cc writes its listing as a Make rule: names between spaces, a backslash at the end of each line but the last,
# a backslash ahead of a space, a tab or a `#` that a name holds, and two dollar signs for one. Split at its
# spaces, a name with such a backslash, or with a backslash of its own, falls into parts, and a name with a dollar
# sign reads as another name; a file that stands at a part's name or at the doubled name would be hashed in the
# header's place. So a line that holds a dollar sign, or a backslash anywhere but at its end, is refused by the
# name that holds it. The listing's last line ends in no backslash of cc's, so one that does ends in a name's own
# and is refused by that name. The program keeps the first name it refuses and prints the one refusal at its
# end. Of every other line, the install's headers are the names that open with the include root as spelled, or
# with its physical path, and a slash: cc names a header under the path it opened, and GCC shortens a system
# header's path to its physical one. Each is kept by its path below the root. awk compares a name with either
# root as strings of bytes, in the C locale this script sets, so no byte of a root is read as syntax: a `.` or a
# `[` in the root stands for itself. A name outside both roots that is a forced file, or ends in a slash and a
# forced file, is refused by row C3. A listing with no file under a root fails.
relative=$(env -i "${kept[@]}" cc -Inative "$@" -M -MT x native/bindings.h \
  | ROOT="$includedir/" PHYSICAL="$physical/" FORCED="$forced" awk -F'[ ]' '
  BEGIN { files = split(ENVIRON["FORCED"], file, "\n") }
  match($0, /([^ \\]|\\.)*(\\.|[$])([^ \\]|\\.)*/) { unread = substr($0, RSTART, RLENGTH); exit }
  {
    last = $0
    sub(/\\$/, "")
    for (i = 1; i <= NF; i++)
      if (index($i, ENVIRON["ROOT"]) == 1) print substr($i, length(ENVIRON["ROOT"]) + 1)
      else if (index($i, ENVIRON["PHYSICAL"]) == 1) print substr($i, length(ENVIRON["PHYSICAL"]) + 1)
      else for (j = 1; j <= files; j++)
        if (file[j] != "" && ($i == file[j] || substr($i, length($i) - length(file[j])) == "/" file[j])) {
          outside = file[j] " at " $i
          exit
        }
  }
  END {
    if (outside != "") {
      print "header-digest.sh: the compiler reads the forced file " outside ", outside the include root " \
        substr(ENVIRON["ROOT"], 1, length(ENVIRON["ROOT"]) - 1) " (row C3)" >"/dev/stderr"
      exit 1
    }
    if (unread == "" && last ~ /\\$/) { unread = last; sub(/^.* /, "", unread) }
    if (unread != "") {
      print "header-digest.sh: cc lists a file whose name holds a space, a tab, a number sign, a backslash or a dollar sign, which the digest does not read: " \
        unread >"/dev/stderr"
      exit 1
    }
  }')
[ -n "$relative" ] || {
  echo "header-digest.sh: the compiler names no header of native/bindings.h under $includedir or $physical" >&2
  exit 1
}
sorted=$(printf '%s\n' "$relative" | sort -u) && [ -n "$sorted" ] \
  || { echo "header-digest.sh: sorting the header names failed" >&2; exit 1; }
mapfile -t headers <<<"$sorted"
# The paths of the headers that hold the install's lead, each between two line feeds. One grep finds them, so
# the filter below starts for those headers alone; grep -F reads the lead as fixed bytes and exits 1 where no
# header holds it.
holders=$'\n'
if [ "$from" != "$to" ]; then
  paths=()
  for header in "${headers[@]}"; do paths+=("$includedir/$header"); done
  holders+=$(grep -lF -e "$from" -- "${paths[@]}")$'\n' || [ $? -eq 1 ]
  # sed reads a pattern and a replacement, so each byte it reads as syntax in either is escaped and both stand
  # for their own bytes.
  pattern=$(printf '%s' "$from" | sed 's|[[\\.*^$/]|\\&|g')
  replacement=$(printf '%s' "$to" | sed 's|[\\&/]|\\&|g')
fi
sum=$(for header in "${headers[@]}"; do
  printf '%s\0' "$header" || exit 1
  if [[ $holders == *$'\n'"$includedir/$header"$'\n'* ]]; then
    sed "s/$pattern/$replacement/g" -- "$includedir/$header" || exit 1
  else
    cat -- "$includedir/$header" || exit 1
  fi
done | sha256sum)
echo "${sum%% *}"
