#!/usr/bin/env bash
# Usage: bash scripts/tool.sh <tool> [argument ...]
#        bash scripts/tool.sh --fresh-build <directory> <tool> [argument ...]

# The build's shell takes its standard error back from descriptor 9, where the launcher's start of it
# keeps the caller's standard error while the start itself writes to /dev/null.
if [[ ${1-} == --build && -e /proc/self/fd/9 ]]; then
  exec 2>&9 9>&-
fi

# Host detection comes first and reads no variable the caller can set: the shell's own version, the two
# programs that start the build's shell and the two records that prove its start. Each refusal is one
# fixed line and status 126, and the build's shell adds `no-clean-shell` on its standard output.
if ((BASH_VERSINFO[0] < 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] < 4))); then
  printf '%s\n' 'tool.sh: no build outside a clean shell: bash is older than bash 4.4' >&2
  [[ ${1-} != --build ]] || printf no-clean-shell
  exit 126
fi
if [[ ! -f /usr/bin/env || ! -x /usr/bin/env ]]; then
  printf '%s\n' 'tool.sh: no build outside a clean shell: /usr/bin/env is no executable file' >&2
  [[ ${1-} != --build ]] || printf no-clean-shell
  exit 126
fi
if [[ ! -f /bin/bash || ! -x /bin/bash ]]; then
  printf '%s\n' 'tool.sh: no build outside a clean shell: /bin/bash is no executable file' >&2
  [[ ${1-} != --build ]] || printf no-clean-shell
  exit 126
fi
if [[ ! -r /proc/self/cmdline ]]; then
  printf '%s\n' 'tool.sh: no build outside a clean shell: /proc/self/cmdline is not readable' >&2
  [[ ${1-} != --build ]] || printf no-clean-shell
  exit 126
fi
if [[ ! -r /proc/self/environ ]]; then
  printf '%s\n' 'tool.sh: no build outside a clean shell: /proc/self/environ is not readable' >&2
  [[ ${1-} != --build ]] || printf no-clean-shell
  exit 126
fi

# A caller's CHLD trap runs in the launcher's shell at the end of each child, and its EXIT trap runs at
# each refusal and can change the status. The launcher clears both, and refuses a shell that has the
# `trap`, `set` or `local` builtin disabled.
declares() { local; }
if ! trap - CHLD EXIT 2>/dev/null || ! set -- "$@" 2>/dev/null || ! declares >/dev/null 2>&1; then
  printf '%s\n' 'tool.sh: no build outside a clean shell: the trap, set or local builtin is disabled' >&2
  [[ ${1-} != --build ]] || printf no-clean-shell
  # An EXIT trap that stays set runs at `exit`, so the shell ends as a clean one that exits 126.
  builtin exec /usr/bin/env -i /bin/bash --noprofile --norc -c 'exit 126'
  exit 126
fi
set -euo pipefail

# The preparation runs in a command substitution: its variables, its working directory and the environment
# it gives rustup and Cargo stay in that subshell, and the shell that execs the binary keeps the caller's.
# `prepare` prints the shared binary's path under `$top/target/tools`.
# The preparation reads its standard input from /dev/null, so rustup, rustc and Cargo read no byte the
# caller wrote for the binary, such as Git's ref lines on the pre-push hook's standard input.

# `fail` ends a call for a cause other than the build's shell: one line, `failed` in the binary path's
# place and status 127.
fail() {
  printf 'tool.sh: %s\n' "$1" >&2 || true
  printf failed || true
  exit 127
}

# The launcher runs rustc and Cargo in the build's shell: a `/bin/bash` process that `/usr/bin/env -i`
# starts and that checks its start against `/proc/self/cmdline` and `/proc/self/environ`.
# A failed build-shell check routes the call to `refuse` before rustc, Cargo or a binary starts.
# A failed build-shell check also prevents a previously built binary from starting.
# `refuse` writes `no-clean-shell` in the binary path's place so `prepare`'s caller can exit with status 126.
refuse() {
  unset log rest line entry found lines 2>/dev/null || true
  printf 'tool.sh: no build outside a clean shell: %s\n' "$1" >&2 || true
  printf no-clean-shell || true
  exit 126
}

# The environment of the build's shell holds these names alone: the places rustup, Cargo, rustc and the
# linker read, the launcher's six settings for the build, `CARGO_BUILD_JOBS`, the locale names and `TERM`.
# Bash keeps the value of each listed name as literal data at startup, and it exports scalars alone.
# Under nounset, Bash 5.2 reports the attribute transformation of a name without a value as an error, so
# `allowed` tests that a name is set before it expands the name's attributes.
allowed() {
  fields=()
  for entry in PATH HOME CARGO_HOME RUSTUP_HOME RUSTUP_TOOLCHAIN RUSTUP_AUTO_INSTALL RUSTC RUSTC_WRAPPER \
    RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_BUILD_DIR CARGO_BUILD_JOBS TMPDIR LANG LC_ALL LC_COLLATE LC_CTYPE \
    LC_MESSAGES LC_MONETARY LC_NUMERIC LC_TIME TERM; do
    [[ -z ${!entry+x} || ${!entry@a} != *x* || ${!entry@a} == *[aA]* ]] || fields+=("$entry=${!entry}")
  done
}

prepare() {
  # With `localvar_inherit` a local inherits the value and attributes of a caller's variable of the same
  # name, except the name reference. An integer attribute evaluates each assigned text as arithmetic and
  # a case attribute changes its letters, so the declarations clear both before the first assignment.
  # A separate `local +c`, for the capitalizing attribute, lets the remaining declarations run when a
  # bash built without that attribute rejects `+c`. A caller's readonly variable blocks the local of its
  # name.
  local +c source directory top workflow line value at pin pins rustup entry rest shown host hosts installed \
    toolchain found cargo rustc wrapper log extra cache built chunks fields lines output 2>/dev/null || true
  local +x +i +l +u source directory top workflow line value at pin='' pins=0 rustup entry rest shown \
    host='' hosts=0
  local +x +i +l +u installed toolchain found cargo rustc wrapper log extra cache built
  local +x +i +l +u chunks=() fields=() lines=()
  local +x +i +l +u output=${1-}

  if [[ ${1-} == --build ]]; then
    [[ $# == 6 ]] || fail "--build is the launcher's own word"
    build "$@"
    return
  fi

  source=${BASH_SOURCE[0]}
  [[ $source == */* ]] || source=./$source
  while [[ -L $source ]]; do
    directory=$(CDPATH='' cd -P -- "${source%/*}" && pwd -P && printf x) || fail "cannot find the top level"
    directory=${directory%$'\nx'}
    source=$(readlink -- "$source" && printf x) || fail "cannot find the top level"
    source=${source%$'\nx'}
    [[ $source == /* ]] || source=$directory/$source
  done
  [[ $source == */* ]] || source=./$source

  # Each variable the preparation clears or sets may carry the export attribute and no other. Bash
  # preserves the caller's value when `unset`, `export` or a prefix assignment of a readonly variable
  # fails, applies each of them to the target of a name reference, exports no array, and stores an
  # assigned value changed under the integer and case attributes, so any of them changes what reaches the
  # build. `declare -p` prints a name's own attributes for a name that holds a value, a declared name that
  # holds none and a name reference alike. One subshell assigns the empty string to each name and prints
  # its record, so the record of a name the check passes is the one line `declare -- <name>=""` or
  # `declare -x <name>=""`, whatever the caller's value held, and the records stand in the order of the
  # names. The subshell turns errexit off, which it inherits in posix mode and under `inherit_errexit`
  # and which would end it at a failed assignment to a readonly variable. The check reads the first line
  # of what is left for each name in turn and stops at the first name whose attributes it refuses, so a
  # line it reads is never text of a value. A line that is no record of its name is a failed read. Both
  # loops use positional parameters to preserve each variable name's spelling. Both loops exempt only
  # `CARGO_BUILD_JOBS`, even when `nocasematch` is set: prefix removal matches case under that option.
  set -- RUSTUP_HOME CARGO_HOME RUSTUP_TOOLCHAIN RUSTUP_AUTO_INSTALL RUSTFLAGS CARGO_ENCODED_RUSTFLAGS \
    RUSTDOCFLAGS CARGO_ENCODED_RUSTDOCFLAGS RUSTDOC RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER \
    CARGO_BUILD_BUILD_DIR "${!CARGO_PROFILE_@}" "${!CARGO_BUILD_@}" "${!CARGO_TARGET_@}" ||
    fail "cannot read the attributes of the build's variables"
  value=$(
    set +e
    for ((at = 1; at <= $#; at++)); do
      if [[ -n ${!at#CARGO_BUILD_JOBS} ]]; then
        printf -v "${!at}" ''
        builtin declare -p "${!at}"
      fi
    done 2>/dev/null
  ) || true
  for ((at = 1; at <= $#; at++)); do
    if [[ -n ${!at#CARGO_BUILD_JOBS} ]]; then
      line=${value%%[=$'\n']*}
      value=${value#*$'\n'}
      [[ $line == 'declare -'+([![:space:]])" ${!at}" ]] ||
        fail "cannot read the attributes of the build's variables"
      line=${line#declare -}
      line=${line%" ${!at}"}
      case $line in
        - | x) ;;
        *n*) fail "the variable ${!at} is a name reference" ;;
        *r*) fail "the variable ${!at} is readonly" ;;
        *[aA]*) fail "the variable ${!at} is an array" ;;
        *i*) fail "the variable ${!at} is an integer" ;;
        *[lcu]*) fail "the variable ${!at} carries a case attribute" ;;
        *) fail "the variable ${!at} carries the attribute ${line//x/}" ;;
      esac
    fi
  done

  # `--fresh-build` requires an empty directory, so Cargo starts with a clean build state. The launcher
  # rejects the directory if the subshell cannot verify that it is empty: a directory without read
  # permission and a glob setting the subshell cannot make can each hide an entry.
  if [[ -n $output ]]; then
    [[ -d $output && ! -L $output ]] || fail "$output is not a directory"
    ([[ -r $output ]] && GLOBIGNORE= && set +f && shopt -u failglob && shopt -s nullglob dotglob &&
      set -- "$output"/* && (($# == 0))) 2>/dev/null || fail "$output is not an empty directory"
  fi

  # rustup and Cargo run in the top level. Before changing to it, the preparation resolves a relative
  # RUSTUP_HOME and CARGO_HOME, and finds `rustup` on PATH, in the caller's physical directory. The
  # preparation unsets an empty RUSTUP_HOME before it starts rustup or Cargo. The PATH lookup takes each
  # entry as written, reads an empty entry as the caller's directory and picks the first executable
  # regular file named `rustup`; an unexported PATH reads as `/bin:/usr/bin`.
  CDPATH='' cd -P -- . 2>/dev/null || true
  [[ -n ${RUSTUP_HOME-} ]] || unset RUSTUP_HOME
  [[ ${RUSTUP_HOME-/} == /* ]] || export RUSTUP_HOME=$PWD/$RUSTUP_HOME
  [[ -z ${CARGO_HOME-} || $CARGO_HOME == /* ]] || export CARGO_HOME=$PWD/$CARGO_HOME
  # Resolving `source` in the caller's physical directory preserves its target after the change to the top level.
  [[ $source == /* ]] || source=$PWD/$source
  rustup=
  rest=/bin:/usr/bin:
  [[ ${PATH@a} != *x* ]] || rest=$PATH:
  while [[ -n $rest && -z $rustup ]]; do
    entry=${rest%%:*}
    rest=${rest#*:}
    [[ $entry == /* ]] || entry=$PWD/$entry
    if [[ -f $entry/rustup && -x $entry/rustup ]]; then
      rustup=$entry/rustup
    fi
  done
  CDPATH='' cd -P -- "${source%/*}/.." || fail "cannot find the top level"
  top=$PWD

  # After optional leading spaces and tabs, `STABLE: "` introduces a pin: the nonempty text before the next
  # `"` on the same line. A line ends at a line feed or a carriage return. The text is split at each `"`, so
  # a pin is the field after one that ends in a line's blanks and `STABLE: `. Each NUL byte reads as the
  # byte 0x02, which a bash string can hold; the parser treats both bytes as ordinary text. The 0x02 that
  # ends the text puts a field after every quote. After `mapfile` returns, a read of one more byte leaves
  # `extra` empty at the end of the file and unchanged after a read error.
  workflow=$top/.github/workflows/agent-checks.yml
  [[ -f $workflow ]] || fail "$workflow is not a regular file"
  extra=x
  { mapfile -d '' chunks && read -r -N 1 extra || true; } 2>/dev/null <"$workflow" || fail "cannot read $workflow"
  [[ -z $extra ]] || fail "cannot read $workflow"
  printf -v value '%s\2' "${chunks[@]}"
  set -f
  IFS='"'
  fields=($value)
  for ((at = 0; at + 2 < ${#fields[@]}; at++)); do
    line=${fields[at]}
    [[ $line == *'STABLE: ' ]] || continue
    line=${line%'STABLE: '}
    if [[ $line == *[$'\n\r']* ]]; then
      IFS=$'\n\r'
      lines=($line$'\2')
      line=${lines[-1]%$'\2'}
    elif ((at > 0)); then
      continue
    fi
    value=${fields[at + 1]}
    [[ $line != *[!$' \t']* && -n $value && $value != *[$'\n\r']* ]] || continue
    pin=$value
    pins=$((pins + 1))
  done
  IFS=$' \t\n'
  set +f
  ((pins == 1)) || fail "$workflow pins no single STABLE toolchain"

  # A pin is one or more bytes in the ASCII graphic range 0x21 to 0x7E. In the C locale, bracket ranges
  # compare byte values, so the subshell's result is the same under every `LC_ALL`, `LC_CTYPE` and
  # `LANG` of the caller, and the preparation's own shell keeps the caller's locale. The local `LC_ALL`
  # shadows a caller's name reference, and its declaration clears two attributes it inherits under
  # `localvar_inherit`: the integer attribute evaluates `C` as arithmetic, and the lower case attribute
  # stores `c`. A caller's readonly `LC_ALL` blocks the local. The removal leaves the empty string where
  # the pin holds a byte outside the range. Prefix removal matches case even when `nocasematch` is set,
  # and the pattern reads the same with either `extglob` setting.
  (
    local +i +l LC_ALL=C 2>/dev/null || fail "the variable LC_ALL is readonly"
    [[ -n ${pin##*[!!-~]*} ]] || fail "$workflow pins no single STABLE toolchain"
  ) || exit 127

  # The launcher validates the workflow pin before reporting a missing `rustup`.
  [[ -n $rustup ]] || fail "no rustup on PATH"
  unset RUSTUP_TOOLCHAIN
  export RUSTUP_AUTO_INSTALL=0

  # Each answer of rustup is read line by line in the shell's memory: `rest` holds the answer and one
  # line feed, and each turn takes the text before its first line feed as a line.
  shown=$("$rustup" show 2>/dev/null) || true
  rest=$shown$'\n'
  while [[ -n $rest ]]; do
    line=${rest%%$'\n'*}
    rest=${rest#*$'\n'}
    [[ $line != 'Default host: '* ]] || { host=${line#'Default host: '} && hosts=$((hosts + 1)); }
  done
  ((hosts == 1)) && [[ $host =~ ^[^[:space:]/]+$ ]] || fail "rustup names no single host"
  installed=$("$rustup" toolchain list 2>/dev/null) || fail "rustup lists no toolchains"
  found=
  # A line's toolchain is its first field: the text after its leading spaces and tabs, up to the next
  # space or tab.
  rest=$installed$'\n'
  while [[ -n $rest ]]; do
    line=${rest%%$'\n'*}
    rest=${rest#*$'\n'}
    line=${line#"${line%%[!$' \t']*}"}
    toolchain=${line%%[$' \t']*}
    [[ $toolchain == "$pin-$host" ]] && found=yes
  done
  [[ -n $found ]] ||
    fail "the pinned toolchain $pin-$host is not installed; install it with: rustup toolchain install $pin"
  cargo=$("$rustup" which --toolchain "$pin" cargo 2>/dev/null) && [[ $cargo == /* ]] ||
    fail "the pinned toolchain $pin-$host has no cargo"
  rustc=${cargo%/*}/rustc
  [[ -x $rustc ]] || fail "the pinned toolchain $pin-$host has no rustc"

  # Cargo keeps its cache of rustc's answers in `target/tools/.rustc_info.json` only for wrappers that are
  # files it can hash, so both are `/usr/bin/env`, which starts rustc with the same arguments and
  # environment and outranks a wrapper that a Cargo configuration file names, as the empty value does.
  # The empty value stands where that file is no executable or the rustc path holds a `=`, which `env`
  # would read as an assignment.
  wrapper=
  if [[ -f /usr/bin/env && -x /usr/bin/env && $rustc != *=* ]]; then
    wrapper=/usr/bin/env
  fi

  # Direct positional lookup preserves the spelling of each name Bash listed. The loop exempts only
  # `CARGO_BUILD_JOBS`, by the attribute check's test: prefix removal matches case even with
  # `nocasematch` set, and Bash evaluates `[[` as shell syntax before function lookup.
  set -- "${!CARGO_PROFILE_@}" "${!CARGO_BUILD_@}" "${!CARGO_TARGET_@}"
  for ((at = 1; at <= $#; at++)); do
    [[ -z ${!at#CARGO_BUILD_JOBS} ]] || unset "${!at}"
  done
  unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS RUSTDOCFLAGS CARGO_ENCODED_RUSTDOCFLAGS RUSTDOC
  # The full name `<pin>-<host>`, which the list showed, names the toolchain directory that Cargo reads
  # under a set RUSTUP_HOME to fingerprint rustc for that cache.
  export RUSTUP_TOOLCHAIN=$pin-$host RUSTC=$rustc RUSTC_WRAPPER=$wrapper RUSTC_WORKSPACE_WRAPPER=$wrapper \
    CARGO_BUILD_BUILD_DIR=target/tools
  # With `--fresh-build`, Cargo uses the supplied directory for both intermediate artifacts and final
  # binaries.
  if [[ -n $output ]]; then
    export CARGO_BUILD_BUILD_DIR=$output
  else
    output=$top/target/tools
  fi

  # `/usr/bin/env -i` starts `/bin/bash` with only the environment assignments in `fields`. The `exec`
  # builtin starts `/usr/bin/env` by its absolute path, so no function, alias or PATH entry of the caller
  # names the program. The start writes its standard error to /dev/null, so a failed start of
  # `/usr/bin/env` or of `/bin/bash` prints no line of bash or of `env`, and descriptor 9 carries the
  # caller's standard error to the build's shell. Under a closed standard error the build's shell gets
  # /dev/null there and no descriptor 9.
  # A start that fails ends this subshell with no word on its standard output, which the launcher's
  # shell reads as the refusal. A start that returns is followed at once by the refusal.
  allowed
  if [[ -e /proc/self/fd/2 ]]; then
    builtin exec /usr/bin/env -i "${fields[@]}" /bin/bash --noprofile --norc -- "$source" --build "$cargo" \
      "$rustc" "$host" "$output" "$top" 9>&2 2>/dev/null
  else
    builtin exec /usr/bin/env -i "${fields[@]}" /bin/bash --noprofile --norc -- "$source" --build "$cargo" \
      "$rustc" "$host" "$output" "$top" 2>/dev/null 9>&-
  fi
  refuse "exec did not start the build's shell"
  exit 126
}

build() {
  # `/proc/self/cmdline` and `/proc/self/environ` hold the kernel's record of this process's start, each
  # field ended by a NUL byte. `mapfile -d ''` reads a record into one array element a field, so the
  # proof compares the fields one by one: the words with the launcher's start and the names with the
  # list `allowed` makes. Two records with the same bytes and other field boundaries differ.
  # `line` and `rest` stay `yes` where the count and every field agree.
  # A refusal that a trap of this shell skips is followed by an exit with status 126 and no word on
  # standard output, which the launcher's shell reads as the refusal.
  set +e
  allowed
  { mapfile -d '' lines < /proc/self/cmdline; } 2>/dev/null || refuse "/proc/self/cmdline is not readable"
  { mapfile -d '' chunks < /proc/self/environ; } 2>/dev/null || refuse "/proc/self/environ is not readable"
  set -- /bin/bash --noprofile --norc -- "${BASH_SOURCE[0]}" "$@"
  line=yes
  ((${#lines[@]} == $#)) || line=
  for ((at = 0; at < $#; at++)); do
    [[ ${lines[at]-} == "${@:at+1:1}" ]] || line=
  done
  rest=yes
  ((${#chunks[@]} == ${#fields[@]})) || rest=
  for ((at = 0; at < ${#fields[@]}; at++)); do
    [[ ${chunks[at]-} == "${fields[at]}" ]] || rest=
  done
  shift 5
  if [[ $line == yes && $rest == yes ]]; then
    cargo=$2 rustc=$3 host=$4 output=$5 top=$6
  elif [[ $rest == yes ]]; then
    refuse "/proc/self/cmdline is not the launcher's start of the build's shell"
  else
    refuse "/proc/self/environ is not the launcher's list of names"
  fi
  [[ $line == yes && $rest == yes ]] || exit 126
  IFS=$' \t\n'
  unset log rest line entry found lines
  # Cargo can reuse cached `rustc -vV` output for an unchanged rustc executable. The preparation starts
  # the pinned rustc itself, in the build's environment, so a rustc that cannot start fails the call.
  cache=$output/.rustc_info.json
  built=
  value=
  if log=$("$rustc" -vV 2>&1); then
    [[ ! -L $cache && (-f $cache || ! -e $cache) ]] || { unset log; fail "$cache is not a regular file"; }
    if log=$("$cargo" build --locked --quiet --package kestrike-tools --bin kestrike-tools --target "$host" \
      --target-dir "$output" 2>&1); then
      built=yes
    else
      # Cargo ends a failed call with its own message: the line `error: <summary>` and, for each cause, an
      # empty line, the line `Caused by:` and the cause's lines, each indented by two spaces. Where Cargo
      # cannot load a configuration file, the summary is `could not load Cargo configuration` and a cause
      # can quote a line of the file, such as a token. A log that ends in Cargo's configuration-error
      # shape is withheld where Cargo confirms that its configuration does not load, or where the
      # launcher cannot confirm the origin. Every other log prints whole. The `rustc -vV` output prints
      # whole.
      # Splitting at line feeds with pathname expansion off gives a text's nonempty lines. A caller's
      # readonly variable blocks a local of the same name, so the loop reuses the working variables and
      # inlines the headers. `value` ends as `cause` when those lines end with the header and then one or
      # more causes, each a `Caused by:` line with one or more lines indented by two spaces under it. The
      # value is `header` after the header, `marker` after a `Caused by:` line that follows the header
      # or an indented line of a cause, and `cause` after an indented line that follows a `Caused by:`
      # line or another indented line of a cause. The second header comparison matches Cargo's colored
      # header under `CLICOLOR_FORCE`. Each pattern comparison limits the prefix removal after it to a
      # line of the pattern's length, and the removal matches case even when `nocasematch` is set.
      # A text ends outside the shape where any of these follows its last header: an unindented line
      # other than `Caused by:`, a `Caused by:` line directly under another, or an indented line
      # directly under the header. A text whose last nonempty line is `Caused by:` ends outside it too.
      # The loop recognizes a header only when the entire line equals the plain or colored header.
      # `entry` holds the first cause line: the first indented line after the text's last header, where
      # Cargo names the configuration file.
      # The lines have the same shape whichever program wrote them, so for a log that ends in the
      # shape the launcher asks Cargo whether its configuration loads. `cargo metadata --no-deps` loads
      # the configuration in the build's directory and environment and reads the workspace's manifests.
      # The launcher keeps the command's standard error in memory, sends its standard output to
      # /dev/null and prints neither, since the command can quote the same line of a configuration
      # file. The first pass of the loop scans the build's log and the second the command's standard
      # error, and `value` ends as one of three:
      # - empty, where the log ends outside the shape or the command exits 0. The log prints whole. A
      #   configuration file edited between the build's end and the command's start can load for the
      #   command after it failed the build, and that build's log then prints whole.
      # - `confirmed`, where the command exits nonzero and its standard error ends in the shape with
      #   the first cause line of the build's log, which `found` holds. Cargo's configuration does not
      #   load, and the first fixed line stands in the log's place.
      # - `unconfirmed` after every other end of the command, one that cannot start included. The
      #   second fixed line stands in the log's place.
      rest=$log
      for at in 1 2; do
        set -f
        IFS=$'\n'
        lines=($rest)
        IFS=$' \t\n'
        set +f
        value=
        for line in "${lines[@]}"; do
          if [[ ($line == 'error: could not load Cargo configuration' &&
            -z ${line#'error: could not load Cargo configuration'}) ||
            ($line == $'\e[1m\e[91merror\e[0m: could not load Cargo configuration' &&
            -z ${line#$'\e[1m\e[91merror\e[0m: could not load Cargo configuration'}) ]]; then
            value=header
            entry=
          elif [[ ($value == header || $value == cause) &&
            $line == 'Caused by:' && -z ${line#'Caused by:'} ]]; then
            value=marker
          elif [[ ($value == marker || $value == cause) && $line == '  '* ]]; then
            value=cause
            [[ -n $entry ]] || entry=$line
          else
            value=
          fi
        done
        if [[ $at == 2 ]]; then
          [[ $value == cause && -z ${entry#"$found"} ]] && value=confirmed || value=unconfirmed
        elif [[ $value != cause ]]; then
          value=
          break
        elif rest=$("$cargo" metadata --no-deps --format-version 1 --locked --quiet 2>&1 >/dev/null); then
          value=
          break
        else
          found=$entry
        fi
      done
      [[ -n $value ]] || printf '%s\n' "$log" >&2 || true
    fi
  else
    printf '%s\n' "$log" >&2 || true
  fi
  unset log rest line entry found lines
  if [[ -z $built ]]; then
    if [[ $value == confirmed ]]; then
      printf '%s\n' "tool.sh: Cargo could not load its configuration, and its output is withheld because it \
can quote a line of a configuration file; check .cargo/config.toml and .cargo/config in the top level and \
in each directory above it, and config.toml and config in the Cargo home" >&2 || true
    elif [[ $value == unconfirmed ]]; then
      printf '%s\n' "tool.sh: the build's output ends in the lines of Cargo's message for a configuration it \
could not load, and the launcher could not confirm their origin, so the output is withheld because it \
can quote a line of a configuration file; to read what Cargo reports, run the pinned toolchain's cargo \
metadata --no-deps --format-version 1 --locked --quiet in the top level" >&2 || true
    fi
    # Removing the cache file makes the next call's Cargo run its rustc probes again.
    if [[ -f $cache && ! -L $cache ]]; then
      command rm -f -- "$cache" || true
    fi
    fail "the build of kestrike-tools failed"
  fi
  printf '%s' "$top/target/tools/$host/debug/kestrike-tools"
}

# Bash ignores `errexit` inside `prepare` when the call is the left operand of `||`.
if [[ ${1-} == --build ]]; then
  prepare "$@" < /dev/null || exit
  exit
fi
# The preparation's standard output is the binary's path after a build, `failed` after a call that `fail`
# ended and `no-clean-shell` after a refusal that printed its line. Every other text, the empty one of a
# build's shell that did not start among them, is a build's shell without a proof: the launcher prints
# the refusal's line and exits with status 126.
# The binary's start stands outside the clean shell on purpose: the binary is the caller's command and
# the tools read the environment, the working directory and the standard input the caller gives them, so
# the launcher's own shell starts it by the absolute path that the build's shell printed, and the
# binary's status is the call's.
# `--fresh-build` isolates Cargo's intermediate artifacts and final binaries in the supplied directory.
if [[ ${1-} == --fresh-build ]]; then
  [[ ${2-} == /* ]] || { printf '%s\n' 'tool.sh: --fresh-build names no absolute path' >&2 || true; exit 127; }
  set -- "$(prepare "$2" < /dev/null)" "${@:2}"
  [[ $1 != no-clean-shell ]] || exit 126
  [[ $1 != *failed ]] || exit 127
  if [[ $1 != /*/target/tools/*/debug/kestrike-tools ]]; then
    printf '%s\n' "tool.sh: no build outside a clean shell: the build's shell gave no proof of its start" >&2 || true
    exit 126
  fi
  exec "$2/${1##*/target/tools/}" "${1%/target/tools/*/debug/kestrike-tools}" "${@:3}"
fi
set -- "$(prepare < /dev/null)" "$@"
[[ $1 != no-clean-shell ]] || exit 126
[[ $1 != *failed ]] || exit 127
if [[ $1 != /*/target/tools/*/debug/kestrike-tools ]]; then
  printf '%s\n' "tool.sh: no build outside a clean shell: the build's shell gave no proof of its start" >&2 || true
  exit 126
fi
exec "$1" "${1%/target/tools/*/debug/kestrike-tools}" "${@:2}"
