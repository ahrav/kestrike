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
# The script starts its compiler in the crate's directory, with `-Inative` ahead of the install's flags and
# the source as `native/bindings.h`, under PATH, HOME and TMPDIR alone. That compile shares three things
# with the build script's compile of the shim: the directory, `-Inative` ahead of the flags, and the flags.
# The two so look a name up in one order of directories, a forced include that GCC looks up in its working
# directory among them. The shim's compile has further words, `-O2`, the directory of its generated
# sources and a sanitizer's, under which a conditional include can read another file than this compile
# reads. regenerate.sh hands the compiler that makes the bindings `-Inative` behind the install's flags;
# row C4 refuses the install for which that order reads another file.
#
# Of what the script reads and does not write, three take a form it must hold them to: its caller's words,
# what its compiler says of itself, and the dependency listing the compiler prints. This table states the
# one form of each that the script reads. It refuses every other form ahead of any read of a header, by a
# line that names the word, the driver or the listing and the row.
#
# Of its caller's words:
#
#   C1  The include root opens with `/`. The compiler reads a relative root from its working directory,
#       and the script names each header by the root's path.
#   C2  Behind the include root the script takes a word in one of three forms, the forms of a pinned
#       install's flags:
#         `-I` and a path that opens with `/`, in one word;
#         the word `-include` and the word behind it, the forced file, which is not empty, does
#         not open with `-` or with `@`, since GCC reads a word that opens with `@` as a response
#         file wherever it stands, and holds no component `.` or `..`: GCC lists a file that it
#         finds in its working directory without a leading `./`, so row C3, which compares by the
#         word as spelled, would pass such a file over, and it lists one that it finds in a
#         search directory under the spelling, a second name for one header;
#         a word that opens with `-m` and goes on, as `-mcpu=neoverse-v2`, `-march=native` and `-mrtm`.
#       Every other word is refused by the word, ahead of the first start of the compiler. Such a
#       word can name a target of the listing (`-MT`, `-MQ`), send the listing to a file (`-MF`,
#       `-MD`), name a second source, or force a file past row C3, as `-Wp,`, `-Xpreprocessor`, a
#       response file and `-imacros` do, and a list of the spellings to refuse misses the next one.
#       An install whose metadata prints another word, a `-D` among them, is refused by that word.
#   C3  GCC looks a forced file up in its working directory ahead of its search directories. Each name
#       of the listing that is a forced file, or ends in a slash and a forced file, opens with the
#       include root, as spelled or as resolved, and a slash. Another such name is a file that the
#       compiler read in the install's place and the digest does not cover, and is refused by the
#       flag's file and the name.
#   C4  No file of `native/` that the listing names stands under the same name below the include
#       root or below a directory that an `-I` of the caller's words names. This compile and the
#       shim's look a name up in `native/` ahead of those directories, and the compile of
#       regenerate.sh in each of them first: for such a name the two orders read two files, and
#       the digest would leave the other file out. The install is refused by the file of
#       `native/` and the directory that holds the other, so the order of the directories decides
#       nothing.
#
# Of the driver:
#
#   D1  `cc -v` exits 0 and writes on standard error a line that opens with `gcc version `, which GCC's
#       driver writes of itself. The rows L1 to L5 are GCC's form of a listing. Another driver is
#       refused by the first line it wrote there: Clang writes a slash in the place of a name's
#       backslash, which row L5 cannot see.
#
# Of the listing, which `cc -M -MT x` prints as one Make rule:
#
#   L1  It holds at most LISTING_BYTES_MAX bytes, a working value: the listing of a pinned install
#       holds about 14,000. The read ends one byte past the bound.
#   L2  It opens with the rule's one target, its colon and a space, `x: `, and no word behind that
#       target ends in a colon. The script names its target behind its caller's words, and GCC writes
#       every target ahead of the rule's colon: a further target stands ahead of the script's, or,
#       where the first is spelled `x:`, leaves the script's own as the word `x:` behind it. Row C2
#       takes no word that names a target, and this row holds the listing itself to the one.
#   L3  Each line but the last ends in a space and a backslash, GCC's continuation, and each line behind
#       the first opens with a space. GCC writes a line feed that a name holds as it stands, so such a
#       name falls on two lines and is refused here.
#   L4  The first line that ends in no backslash is the rule's last, and the listing ends with it: a blank
#       line, a second rule and the phony targets of `-MP` are lines behind the rule's end.
#   L5  No line holds a dollar sign, or a backslash anywhere but at its end. GCC writes a backslash
#       ahead of a space, a tab or a `#` that a name holds, and two dollar signs for one; split at its
#       spaces, such a name falls into parts or reads as another name, and a file that stands at a
#       part's name or at the doubled name would be hashed in the header's place. The line is refused
#       by the name that holds the byte. A last line that ends in a backslash ends in a name's own.
#   L6  The names are the words behind the target, parted by spaces. The install's headers are the
#       names that open with the include root as spelled, or with its physical path, and a slash: cc
#       names a header under the path it opened, and GCC shortens a system header's path to its
#       physical one. Each is kept by its path below the root. awk compares a name with either root as
#       strings of bytes, in the C locale this script sets, so no byte of a root is read as syntax. A
#       listing with no such name fails.
#
# One pipe carries each header's name record and then the header's bytes to
# sha256sum, so the script keeps no file between its compiler and its digest.
set -euo pipefail
export LC_ALL=C
# A shell that inherits BASHOPTS can start with `nocasematch` on, and each match below would then be blind to
# case: row D1 would take another driver's banner for GCC's and row C2 the word `-MT` for one that opens
# with `-m`. With the option off, every match of this script reads the bytes it names.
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
# Row L1.
LISTING_BYTES_MAX=1048576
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
# Row C2. The forced files, each behind a line feed, and the directories of row C4: the include root and behind
# it the directory of each `-I`.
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
      [[ /${words[word]}/ != */./* && /${words[word]}/ != */../* ]] || {
        echo "header-digest.sh: the forced file ${words[word]} of the word -include holds a component \`.\` or \`..\` (row C2): GCC lists such a file under another name than the word spells, or one header under a second name" >&2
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
# Rows C3 and L1 to L6. The one awk program holds the whole listing to the rows, keeps the first line it refuses
# and reads no further; it prints a name only at its end, where it refused nothing: a header of the install by
# its path below the root, and a file of native/ by that path behind the word `native` and a space, which no
# name holds.
listed=$(env -i "${kept[@]}" cc -Inative "$@" -M -MT x native/bindings.h | head -c "$((LISTING_BYTES_MAX + 1))" \
  | ROOT="$includedir/" PHYSICAL="$physical/" FORCED="$forced" MAX="$LISTING_BYTES_MAX" awk -F'[ ]' '
  {
    bytes += length($0) + 1
    if (bytes > ENVIRON["MAX"] + 0) { refusal = "holds more than " ENVIRON["MAX"] " bytes (row L1)"; exit }
    if (ended) { refusal = "holds a line behind the one that ends its rule in no continuation (rows L3 and L4): " $0; exit }
    if (NR == 1 && $0 !~ /^x: /) { refusal = "does not open with its one target `x: ` (row L2): " $0; exit }
    if (NR > 1 && $0 !~ /^ /) { refusal = "holds a line that opens with no space (row L3): " $0; exit }
    if (match($0, /([^ \\]|\\.)*(\\.|[$])([^ \\]|\\.)*/)) { unread = substr($0, RSTART, RLENGTH); exit }
    if ($0 ~ / \\$/) sub(/ \\$/, "")
    else if ($0 ~ /\\$/) { unread = $0; sub(/^.* /, "", unread); exit }
    else ended = 1
    for (i = (NR == 1 ? 2 : 1); i <= NF; i++) {
      if ($i ~ /:$/) { refusal = "holds a word that ends in a colon behind its one target, as a second list of targets ends (row L2): " $i; exit }
      if ($i != "") names[++count] = $i
    }
  }
  END {
    if (unread != "") {
      print "header-digest.sh: cc lists a file whose name holds a space, a tab, a number sign, a backslash or a dollar sign, which the digest does not read: " \
        unread >"/dev/stderr"
      exit 1
    }
    if (refusal == "" && NR == 0) refusal = "is empty (row L2)"
    if (refusal == "" && !ended) refusal = "ends in a continuation, so its one rule has no end (row L4)"
    if (refusal != "") { print "header-digest.sh: the dependency listing of cc " refusal >"/dev/stderr"; exit 1 }
    files = split(ENVIRON["FORCED"], file, "\n")
    for (i = 1; i <= count; i++) {
      if (index(names[i], ENVIRON["ROOT"]) == 1) below[i] = substr(names[i], length(ENVIRON["ROOT"]) + 1)
      else if (index(names[i], ENVIRON["PHYSICAL"]) == 1) below[i] = substr(names[i], length(ENVIRON["PHYSICAL"]) + 1)
      else {
        for (j = 1; j <= files; j++)
          if (file[j] != "" && (names[i] == file[j] || substr(names[i], length(names[i]) - length(file[j])) == "/" file[j])) {
            print "header-digest.sh: the compiler reads the forced file " file[j] " at " names[i] ", outside the include root " \
              substr(ENVIRON["ROOT"], 1, length(ENVIRON["ROOT"]) - 1) " (row C3)" >"/dev/stderr"
            exit 1
          }
        if (index(names[i], "native/") == 1) own[i] = substr(names[i], 8)
      }
    }
    for (i = 1; i <= count; i++) {
      if (below[i] != "") print below[i]
      else if (own[i] != "") print "native " own[i]
    }
  }')
# Row C4.
relative=
while IFS= read -r name; do
  if [[ $name != 'native '* ]]; then
    relative+=${relative:+$'\n'}$name
    continue
  fi
  for ((directory = 0; directory < ${#searched[@]}; directory++)); do
    [ -e "${searched[directory]}/${name#native }" ] || continue
    holder='the search directory'
    ((directory)) || holder='the include root'
    echo "header-digest.sh: the compiler reads native/${name#native }, and $holder ${searched[directory]} holds ${name#native } as well (row C4)" >&2
    exit 1
  done
done <<<"$listed"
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
