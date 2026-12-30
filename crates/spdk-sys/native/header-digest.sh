#!/usr/bin/env bash
# Prints the SHA-256 digest of every install header native/bindings.h
# includes, in byte-sorted path order, each as "<path relative to includedir>\0<bytes>".
# Usage: header-digest.sh [--prefixes <install prefix> <record prefix>] <includedir> <cflags...>
#
# The digest is the SHA-256 of the stream of each header's name, a NUL byte and the header's bytes, with no
# length of a header in it. It tells two installs apart by their headers' names and bytes as that stream holds
# them, and claims no more: two sets of headers whose streams are equal digest alike.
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
# The compiler that lists the headers starts as the shim's compile starts (build.rs, compile_shim): in the crate
# directory, with -Inative ahead of the install's flags and the source by its path native/bindings.h, under PATH,
# HOME and TMPDIR alone. A forced include, which a compiler looks up from its working directory first, is so the
# same file to both. The shim's compile searches the build's copy of the selected output as well, which this
# script is not given: regenerate.sh takes the digest before an output exists, and install.sh record runs
# outside a build. That copy holds bindings.rs, layout.inc and layout_table.rs alone, so a forced include of one
# of those names is the copy's file to the shim, whose compile then fails. The include root is an absolute path:
# a relative one names one directory to the compiler and another to this script's caller.
#
# Two things the digest does not cover. It covers the install headers that GCC lists for native/bindings.h under
# the install's flags; the bindings come from a Clang pass of regenerate.sh without the core flag, and no check
# compares the headers that pass opens with this listing. And it reads the text of each header: a precompiled
# file that a compiler takes in a header's place (NAME.gch, and NAME.pch for Clang) is not looked for.
#
# cc writes the listing, a text this script does not write. The listing's closed form is this table, and the
# script refuses every listing outside it by the row it does not meet, ahead of any read of a header:
#
# | Row | The closed form of the listing |
# | --- | --- |
# | L1 | The listing has GCC's form, which the rows below state. The script asks the driver `cc` to preprocess three names and reads a listing only where the answer is GCC's: a number for `__GNUC__`, and `__clang__` and `__clang_version__` as they stand. The answer refuses Clang, which writes a slash where a name holds a backslash, so that no row below would see such a name, and every driver that answers otherwise. It does not prove who made the driver: one that answers so and lists in another form is read as GCC. |
# | L2 | The listing holds at most LISTING_BYTES_MAX bytes, a working value: the listing of a pinned install holds 13,686. The read ends one byte past the bound. |
# | L3 | The listing is one Make rule, and its first line opens with the rule's one target and a colon, `x:`. A listing of no line holds no rule. |
# | L4 | Each line of the rule but its last ends in a space and a backslash, the continuation as GCC writes it, and the rule's last line is the listing's last. A line behind the rule's end is refused: a phony target of `-MP`, a second rule, a blank line, and the rest of a name that holds a line feed. |
# | L5 | Ahead of its continuation a line holds names parted by spaces, and no backslash and no dollar sign: GCC writes a backslash ahead of a space, a tab or a `#` that a name holds, and two dollar signs for one. A name with such a byte, or with a backslash of its own, is refused by the name: split at spaces, a name with a space falls into parts, and a name with another of these bytes is listed under another spelling than the file's, so a file at a part's name or at the listed spelling would be hashed in the header's place. A backslash that ends a line with no space ahead of it is the last byte of such a name and no continuation. A tab or a number sign that stands raw inside an absolute name, where GCC writes a backslash ahead of it, is refused by the name as well: Make ends a name at a tab and opens a comment at a number sign, so such a listing names other files to Make than to a reader that parts it at spaces. A NUL byte, which the shell would drop from a text it keeps, is read as a dollar sign in the listing and in the driver's answer of row L1, so a name that holds one is refused by this row with a dollar sign in the byte's place. |
# | L6 | Each file the flags force in with `-include`, as the word behind that flag or as the rest of a word that opens with it, is listed under the include root, as spelled or by its physical path. A forced include that the compiler found in the crate directory or under another search directory is compiled against and stands outside the digest, so it is refused. The listing does not say which of its names a flag forced in: a name outside the include root that is a forced word, or ends in a slash and one, is refused as that include. Flags that end in `-include` with no name behind it are refused ahead of the compiler, which would take the next word of its start, this script's own `-M`, as the forced file. A flag that forces a file in by another spelling is refused ahead of the compiler, since the script reads no file of it: `--include` and `--imacros`, each also with `=` and a name, `-imacros` with its name behind it or joined to it, a word that opens with `-Wp,`, the word `-Xpreprocessor`, and a response file, a word that opens with `@`, in every place among the flags, the one behind `-include` too: the compiler puts a response file's words in the word's place ahead of its reading of any flag. The row covers these spellings and no other way in which a driver takes a file. |
# | L7 | A listed name that is no absolute path is one of the crate's own two headers, `native/bindings.h` and `native/shim.h`. Any other is a file that the compiler found from the crate directory, under `native/`, in the crate directory itself or through a relative search directory, where an install header is read: this listing and the shim's compile search `native/` ahead of the install's flags and `regenerate.sh` searches it behind them, so a header of one name in both places would be one file to the digest and another to the bindings. The two names the row passes are held apart from the install ahead of the compiler: the script refuses an include root that holds a `bindings.h` or a `shim.h`, since an install header that includes that name is the crate's file to this listing and the include root's to the regeneration. With the row and that refusal no name of a listing that gives a digest stands both under `native/` and in the include root, and both orders name one file for it; a `bindings.h` or a `shim.h` in another search directory of the flags is not looked for. A name that a tab or a number sign leads, which GCC writes behind a backslash, is no absolute path either. |
#
# One pipe carries each header's name record and then the header's bytes to
# sha256sum, so the script keeps no file between its compiler and its digest.
set -euo pipefail
# A shell that inherits BASHOPTS can start with `nocasematch` on, and each `[[ ]]` match below would then be blind
# to case. With the option off, every match of this script reads the bytes it names.
shopt -u nocasematch
export LC_ALL=C
# For a relative `cd` operand whose first component is neither `.` nor `..`, CDPATH can direct Bash to another
# directory, and Bash prints that path before the digest.
unset CDPATH
# The most bytes of a listing (row L2), 1 MiB.
LISTING_BYTES_MAX=1048576
# The words behind each refusal of a listing.
TABLE="of the table of the listing in crates/spdk-sys/native/header-digest.sh)"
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
# bindings of the checkout it was started in. The directory is the crate's, where the shim's compile runs.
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
[[ $includedir == /* ]] \
  || { echo "header-digest.sh: the include root $includedir opens with no slash; the compiler would resolve it from the crate directory" >&2; exit 1; }
physical=$(cd -P -- "$includedir" && pwd) \
  || { echo "header-digest.sh: $includedir is no directory this user can enter" >&2; exit 1; }
# Row L7 passes the crate's own two headers by their names under `native/`. An install header that includes one
# of those names is listed as the crate's file here, where `native/` is searched ahead of the install's flags,
# and is the include root's file of that name to the passes of regenerate.sh, which search `native/` behind
# them. An include root that holds an entry of either name is refused ahead of the compiler.
for own in bindings.h shim.h; do
  [ ! -e "$includedir/$own" ] && [ ! -L "$includedir/$own" ] || {
    echo "header-digest.sh: the include root $includedir holds $own, the name of a header of the crate, which an install header would read from native/ in this listing and from the include root in the regeneration (row L7 $TABLE" >&2
    exit 1
  }
done
kept=("PATH=${PATH-}")
[ -z "${HOME+set}" ] || kept+=("HOME=$HOME")
[ -z "${TMPDIR+set}" ] || kept+=("TMPDIR=$TMPDIR")
# Row L1. The driver preprocesses three names, and what it makes of them names it in the refusal: Clang gives
# its version for the third. A NUL byte of the answer becomes a dollar sign, which the pattern does not admit.
driver=$(env -i "${kept[@]}" cc -E -P -x c - <<<'__GNUC__ __clang__ __clang_version__' | tr '\0' '$') || driver=
[[ $driver =~ ^[0123456789]+\ __clang__\ __clang_version__$ ]] \
  || { echo "header-digest.sh: cc is not GCC, whose listing alone the digest reads: it preprocesses \`__GNUC__ __clang__ __clang_version__\` to \`$driver\` (row L1 $TABLE" >&2; exit 1; }
# Row L6. The names the flags force in: the word behind `-include`, and the rest of a word that opens with it.
# A word that forces a file in by another spelling ends the script here: the listing would name that file as
# any other, and the row could not hold it to the include root. A word that opens with `@` is judged ahead of
# the word that `-include` waits for: the compiler puts a response file's words in that word's place, so the
# name behind `-include` would be the file's first word and each further word a flag this loop never read.
forced= named=
for flag in "$@"; do
  if [[ $flag == @* ]]; then
    echo "header-digest.sh: the flag $flag forces a file in by a spelling the digest does not read (row L6 $TABLE" >&2
    exit 1
  elif [ -n "$named" ]; then
    forced+=$flag$'\n' named=
  elif [ "$flag" = -include ]; then
    named=1
  elif [[ $flag == -include?* ]]; then
    forced+=${flag#-include}$'\n'
  elif [[ $flag == --include || $flag == --include=* || $flag == -imacros* || $flag == --imacros \
    || $flag == --imacros=* || $flag == -Wp,* || $flag == -Xpreprocessor ]]; then
    echo "header-digest.sh: the flag $flag forces a file in by a spelling the digest does not read (row L6 $TABLE" >&2
    exit 1
  fi
done
# An `-include` that is the flags' last word still waits for its name here. The compiler's start below puts this
# script's own `-M` behind the flags, and the compiler would take that word as the forced file, a file `-M` of
# any directory it searches, while `forced` holds no name to hold it to the include root by.
[ -z "$named" ] || {
  echo "header-digest.sh: the flags end in -include with no name behind it, and the compiler would take this script's -M as the forced file (row L6 $TABLE" >&2
  exit 1
}
# Row L2. The listing is read to one byte past the bound, and the read's end closes the pipe. Each NUL byte
# becomes a dollar sign ahead of the capture (row L5), one byte for one, and the final `.` keeps the listing's
# last line feeds, which a command substitution drops, so the count is the listing's own. The subshell keeps
# the status of the compiler and of both readers: a reader that failed handed on a part of the listing, which
# can read as a whole rule.
failed=0
listing=$(set +o pipefail
  env -i "${kept[@]}" cc -Inative "$@" -M -MT x native/bindings.h | head -c "$((LISTING_BYTES_MAX + 1))" | tr '\0' '$'
  statuses=("${PIPESTATUS[@]}")
  echo .
  [ "${statuses[1]}" -eq 0 ] && [ "${statuses[2]}" -eq 0 ] || {
    echo "header-digest.sh: the readers of cc's listing, head and tr, ended with status ${statuses[1]} and ${statuses[2]}" >&2
    exit 1
  }
  exit "${statuses[0]}") || failed=$?
listing=${listing%.}
[ "${#listing}" -le "$LISTING_BYTES_MAX" ] \
  || { echo "header-digest.sh: cc lists more than $LISTING_BYTES_MAX bytes (row L2 $TABLE" >&2; exit 1; }
# A compiler that failed said why on standard error, the subshell said it of a reader that failed, and the
# listing of either is no rule to read.
[ "$failed" -eq 0 ] || exit "$failed"
# Rows L3 to L7. The program keeps the first refusal and prints it at its end, in the place of every name. Of a
# listing inside the form, the install's headers are the names that open with the include root as spelled, or
# with its physical path, and a slash: cc names a header under the path it opened, and GCC shortens a system
# header's path to its physical one. Each is kept by its path below the root. awk compares a name with either
# root as strings of bytes, in the C locale this script sets, so no byte of a root is read as syntax: a `.` or a
# `[` in the root stands for itself. A listing with no such file fails.
relative=$(printf '%s' "$listing" | ROOT="$includedir/" PHYSICAL="$physical/" FORCED="$forced" TABLE="$TABLE" awk '
  ended { row = "L4"; what = "cc lists a line behind the end of its one rule: " $0; exit }
  NR == 1 {
    if ($0 !~ /^x:( |$)/) { row = "L3"; what = "cc lists no rule of the one target x on its first line: " $0; exit }
    $0 = substr($0, 3)
  }
  {
    if ($0 ~ / \\$/) $0 = substr($0, 1, length($0) - 2)
    else ended = 1
    if (index($0, "\\") || index($0, "$")) {
      unread = $0
      if (match($0, /([^ \\]|\\.)*(\\.|\\$|[$])([^ \\]|\\.)*/)) unread = substr($0, RSTART, RLENGTH)
      row = "L5"
      what = "cc lists a file whose name holds a space, a tab, a number sign, a backslash or a dollar sign, which the digest does not read: " unread
      exit
    }
    count = split($0, names, /[ ]/)
    for (i = 1; i <= count; i++) {
      listed[names[i]] = 1
      if (substr(names[i], 1, 1) == "/" && (index(names[i], "\t") || index(names[i], "#"))) {
        row = "L5"
        what = "cc lists a file whose name holds a space, a tab, a number sign, a backslash or a dollar sign, which the digest does not read: " names[i]
        exit
      }
      if (crate == "" && names[i] != "" && substr(names[i], 1, 1) != "/" && names[i] != "native/bindings.h" && names[i] != "native/shim.h") crate = names[i]
      if (index(names[i], ENVIRON["ROOT"]) == 1) print substr(names[i], length(ENVIRON["ROOT"]) + 1)
      else if (index(names[i], ENVIRON["PHYSICAL"]) == 1) print substr(names[i], length(ENVIRON["PHYSICAL"]) + 1)
    }
  }
  END {
    if (NR == 0) { row = "L3"; what = "cc lists no rule of the one target x on its first line: " }
    if (row == "" && NR > 0 && !ended) { row = "L4"; what = "cc lists a rule whose last line ends in a continuation" }
    count = split(ENVIRON["FORCED"], forced, "\n")
    for (i = 1; i < count && row == ""; i++) {
      found = 0
      for (name in listed) {
        if (name != forced[i] && substr(name, length(name) - length(forced[i])) != ("/" forced[i])) continue
        if (index(name, ENVIRON["ROOT"]) == 1 || index(name, ENVIRON["PHYSICAL"]) == 1) found = 1
        else {
          row = "L6"
          what = "cc lists the forced include " forced[i] " as " name ", outside the include root"
        }
      }
      if (row == "" && !found) {
        row = "L6"
        what = "cc lists the forced include " forced[i] " under neither " ENVIRON["ROOT"] " nor " ENVIRON["PHYSICAL"]
      }
    }
    if (row == "" && crate != "") {
      row = "L7"
      what = "cc lists " crate ", which is no absolute path and neither native/bindings.h nor native/shim.h"
    }
    if (row != "") {
      print "header-digest.sh: " what " (row " row " " ENVIRON["TABLE"] >"/dev/stderr"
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
