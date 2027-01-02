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
# The script reads three things that it does not write: its caller's words behind the include root, what `cc` says
# of itself and the listing `cc` writes. This table states the closed form of each, and the script refuses every
# listing outside it by the row it does not meet, ahead of any read of a header, as it refuses a word and a driver
# outside it:
#
# | Row | The closed form of the caller's words, of the driver's answers and of the listing |
# | --- | --- |
# | C2 | Behind the include root the script takes a word in one of three forms, the forms of a pinned install's flags: `-I` and a path that opens with `/`, in one word; the word `-include` and the word behind it, the forced file; and a word that opens with `-m` and goes on, as `-mcpu=neoverse-v2`, `-march=native` and `-mrtm`. The forced file is not empty, does not open with `-` or with `@`, since GCC reads a word that opens with `@` as a response file wherever it stands, and holds no component `.` or `..` and no empty component, the one behind a last slash among them; the one slash that opens an absolute name parts no component: GCC lists a file that it finds in a search directory under the word's spelling, a second name for one header. Every other word is refused by the word, ahead of the first start of the compiler. Such a word can name a target of the listing (`-MT`, `-MQ`), send the listing to a file (`-MF`, `-MD`), name a second source, name a search directory that row L7 does not look in, as `-isystem`, a relative path and `-I` apart from its path do, or force a file in by a spelling that row L6 does not read, as `-Wp,`, `-Xpreprocessor`, a response file and `-imacros` do, and a list of the spellings to refuse misses the next one. An install whose metadata prints another word, a `-D` among them, is refused by that word. |
# | D1 | `cc -v` exits 0 and writes on standard error at most BANNER_BYTES_MAX bytes, a working value, with a line among them that opens with `gcc version `, which GCC's driver writes of itself. The read ends one byte past the bound, so the script keeps no more of what a driver writes and prints no more of it in a refusal, and a driver that wrote more is refused by the bound, ahead of its status. Another driver is refused by the first line it wrote there. A NUL byte of what the driver wrote is read as a dollar sign (row L5), so a line whose opening words hold one does not open as GCC's. Row L1 asks the same driver by what it preprocesses: each of the two rows refuses a driver that the other takes, and neither proves who made the driver. |
# | L1 | The listing has GCC's form, which the rows below state. The script asks the driver `cc` to preprocess three names and reads a listing only where the answer is GCC's: a number for `__GNUC__`, and `__clang__` and `__clang_version__` as they stand. The answer refuses Clang, which writes a slash where a name holds a backslash, so that no row below would see such a name, and every driver that answers otherwise. Neither this row nor row D1 proves who made the driver: one that answers both as GCC does and lists in another form is read as GCC. |
# | L2 | The listing holds at most LISTING_BYTES_MAX bytes, a working value: the listing of a pinned install holds 13,686. Each line counts with its line feed, and a last line that ends in none counts as with one, so a listing of the bound's bytes that ends in no line feed is one above the bound. The read ends one byte past the bound. |
# | L3 | The listing is one Make rule, and its first line opens with the rule's one target and a colon, `x:`. A listing of no line holds no rule. No word behind the target ends in a colon: GCC writes every target ahead of the rule's colon, so such a word ends a second list of targets, and a header whose own name ends in a colon is refused with it. A colon inside a name is not judged: an install under a prefix that holds one, and a system header under such a path, are listed so, and the headers of an install that moved there have the digest they had. |
# | L4 | Each line of the rule but its last ends in a space and a backslash, the continuation as GCC writes it, each line behind the first opens with a space, and the rule's last line is the listing's last. A line behind the rule's end is refused: a phony target of `-MP`, a second rule, a blank line, and the rest of a name that holds a line feed. |
# | L5 | Ahead of its continuation a line holds names parted by spaces, and no backslash and no dollar sign: GCC writes a backslash ahead of a space, a tab or a `#` that a name holds, and two dollar signs for one. A name with such a byte, or with a backslash of its own, is refused by the name: split at spaces, a name with a space falls into parts, and a name with another of these bytes is listed under another spelling than the file's, so a file at a part's name or at the listed spelling would be hashed in the header's place. A backslash that ends a line with no space ahead of it is the last byte of such a name and no continuation. A tab or a number sign that stands raw inside an absolute name, where GCC writes a backslash ahead of it, is refused by the name as well: Make ends a name at a tab and opens a comment at a number sign, so such a listing names other files to Make than to a reader that parts it at spaces. A NUL byte, which the shell would drop from a text it keeps, is read as a dollar sign in the listing and in the driver's answers of rows L1 and D1, so a name that holds one is refused by this row with a dollar sign in the byte's place. |
# | L6 | Each file the words force in, the word behind `-include` (row C2), is listed under the include root, as spelled or by its physical path. A forced include that the compiler found in the crate directory or under another search directory is compiled against and stands outside the digest, so it is refused. The listing does not say which of its names a word forced in, so the row judges every listed name that is a forced word or ends in a slash and one, a header that another header includes under that name among them. Such a name outside the include root is refused as that include. So is one that opens with the include root and goes on through a component `..`, whether the path leaves the root, as the compiler names a file of a search directory `<root>/../vendor`, or stays inside it, as `<root>/spdk/../config.h` does. At least one such name stands under the root through no `..`. A listed name that matches no forced word is not judged for a `..` and is hashed at the path the listing gives. Row C2 takes no other word that forces a file in. |
# | L7 | A listed name that is no absolute path is one of the crate's own two headers, `native/bindings.h` and `native/shim.h`. Any other is a file that the compiler found from the crate directory, under `native/`, in the crate directory itself or through a relative search directory, where an install header is read: this listing and the shim's compile search `native/` ahead of the install's flags and `regenerate.sh` searches it behind them, so a header of one name in both places would be one file to the digest and another to the bindings. The two names the row passes are held apart from the install ahead of the compiler: the script refuses an include root, and a directory that an `-I` of the words names, that holds a `bindings.h` or a `shim.h`, since an install header that includes that name is the crate's file to this listing and that directory's to the regeneration. With the row and that refusal no name of a listing that gives a digest stands both under `native/` and in a directory the words name, and both orders name one file for it. The refusal reads the directory and not the listing, so it also ends an install none of whose headers includes the name. A name that a tab or a number sign leads, which GCC writes behind a backslash, is no absolute path either. |
#
# One pipe carries each header's name record and then the header's bytes to
# sha256sum, so the script keeps no file between its compiler and its digest.
set -euo pipefail
# A shell that inherits BASHOPTS can start with `nocasematch` on, and each match below would then be blind to
# case: row C2 would take the word `-MT` for one that opens with `-m`, and row D1 another driver's banner for
# GCC's. With the option off, every match of this script reads the bytes it names.
shopt -u nocasematch
export LC_ALL=C
# For a relative `cd` operand whose first component is neither `.` nor `..`, CDPATH can direct Bash to another
# directory, and Bash prints that path before the digest.
unset CDPATH
# The most bytes of a listing (row L2), 1 MiB, and of what `cc -v` writes of the driver (row D1), 64 KiB.
LISTING_BYTES_MAX=1048576
BANNER_BYTES_MAX=65536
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
# Row C2. The forced files, each behind a line feed, and the directories that row L7 looks in: the include root
# and behind it the directory of each `-I`.
words=("$@") forced='' searched=("$includedir")
for ((word = 0; word < ${#words[@]}; word++)); do
  case ${words[word]} in
    -m?*) ;;
    -I/*) searched+=("${words[word]#-I}") ;;
    -include)
      word=$((word + 1))
      behind='no word'
      ((word == ${#words[@]})) || behind="the word \`${words[word]}\`"
      [[ ${words[word]-} == [!@-]* ]] || {
        echo "header-digest.sh: the word -include takes its file from the word behind it, which is not empty and opens with neither \`-\` nor \`@\`, and stands ahead of $behind (row C2)" >&2
        exit 1
      }
      [[ /${words[word]}/ != */./* && /${words[word]}/ != */../* && ${words[word]}/ != *//* ]] || {
        echo "header-digest.sh: the forced file ${words[word]} of the word -include holds an empty component or a component \`.\` or \`..\` (row C2): GCC lists such a file under another name than the word spells, or one header under a second name" >&2
        exit 1
      }
      forced+=${words[word]}$'\n'
      ;;
    *)
      echo "header-digest.sh: the word ${words[word]} is in none of the three forms the digest takes of its caller's words (row C2): \`-I\` and a path that opens with \`/\`, \`-include\` and its file, \`-m\` and more" >&2
      exit 1
      ;;
  esac
done
# Row L7 passes the crate's own two headers by their names under `native/`. An install header that includes one
# of those names is listed as the crate's file here, where `native/` is searched ahead of the install's flags,
# and is the file of that name in a directory of the words to the passes of regenerate.sh, which search `native/`
# behind them. A directory of the words that holds an entry of either name is refused ahead of the compiler.
for directory in "${searched[@]}"; do
  holder='the search directory' elsewhere='that directory'
  [ "$directory" != "$includedir" ] || holder='the include root' elsewhere='the include root'
  for own in bindings.h shim.h; do
    [ ! -e "$directory/$own" ] && [ ! -L "$directory/$own" ] || {
      echo "header-digest.sh: $holder $directory holds $own, the name of a header of the crate, which an install header would read from native/ in this listing and from $elsewhere in the regeneration (row L7 $TABLE" >&2
      exit 1
    }
  done
done
kept=("PATH=${PATH-}")
[ -z "${HOME+set}" ] || kept+=("HOME=$HOME")
[ -z "${TMPDIR+set}" ] || kept+=("TMPDIR=$TMPDIR")
# Row L1. The driver preprocesses three names, and what it makes of them names it in the refusal: Clang gives
# its version for the third. A NUL byte of the answer becomes a dollar sign, which the pattern does not admit.
driver=$(env -i "${kept[@]}" cc -E -P -x c - <<<'__GNUC__ __clang__ __clang_version__' | tr '\0' '$') || driver=
[[ $driver =~ ^[0123456789]+\ __clang__\ __clang_version__$ ]] \
  || { echo "header-digest.sh: cc is not GCC, whose listing alone the digest reads: it preprocesses \`__GNUC__ __clang__ __clang_version__\` to \`$driver\` (row L1 $TABLE" >&2; exit 1; }
# Row D1. GCC writes what it says of itself on standard error. The read ends one byte past the bound, and a
# NUL byte becomes a dollar sign ahead of the capture, as in row L1: the shell would drop the byte, and the words
# on its two sides would read as one. The final `.` keeps the last line feeds, so the count is the driver's
# own, and the subshell ends with the pipe's status, the driver's where both readers ended at 0. A driver that
# wrote past the bound can end by the closed pipe, so the bound is judged ahead of that status.
failed=0
banner=$(env -i "${kept[@]}" cc -v 2>&1 > /dev/null | head -c "$((BANNER_BYTES_MAX + 1))" | tr '\0' '$'
  failed=$?
  echo .
  exit "$failed") || failed=$?
banner=${banner%.}
[ "${#banner}" -le "$BANNER_BYTES_MAX" ] \
  || { echo "header-digest.sh: \`cc -v\` wrote more than $BANNER_BYTES_MAX bytes, and the script reads no more of its driver (row D1)" >&2; exit 1; }
[ "$failed" -eq 0 ] \
  || { echo "header-digest.sh: \`cc -v\` failed, so the script cannot tell its driver (row D1)" >&2; exit 1; }
[[ $'\n'$banner == *$'\n''gcc version '* ]] || {
  echo "header-digest.sh: cc is not GCC, whose dependency listing alone the digest reads (row D1); \`cc -v\` wrote: ${banner%%$'\n'*}" >&2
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
# GCC ends each line it writes in a line feed. A last line that ends in none counts as with one.
bytes=${#listing}
[[ -z $listing || $listing == *$'\n' ]] || bytes=$((bytes + 1))
[ "$bytes" -le "$LISTING_BYTES_MAX" ] \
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
  NR > 1 && $0 !~ /^ / { row = "L4"; what = "cc lists a line behind the first that opens with no space: " $0; exit }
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
      if (names[i] ~ /:$/) {
        row = "L3"
        what = "cc lists a name that ends in a colon behind its one target, as a second list of targets ends: " names[i]
        exit
      }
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
        # Row L6. The name stands under the include root where it opens with the root and the path below it
        # holds no component `..`.
        inside = 1
        if (index(name, ENVIRON["ROOT"]) == 1) below = substr(name, length(ENVIRON["ROOT"]) + 1)
        else if (index(name, ENVIRON["PHYSICAL"]) == 1) below = substr(name, length(ENVIRON["PHYSICAL"]) + 1)
        else inside = 0
        if (inside && !index("/" below "/", "/../")) found = 1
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
