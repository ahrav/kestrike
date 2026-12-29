#!/usr/bin/env bash
# Usage: bash scripts/tool.sh <tool> [argument ...]
#        bash scripts/tool.sh --fresh-build <directory> <tool> [argument ...]

# The `--build` branch sets `POSIXLY_CORRECT`, so the special builtins `unset` and `exec` take precedence over
# functions of the same name, and removing same-named functions gives the build's steps the regular builtins
# `mapfile`, `printf` and `read`. The caller's shell passes `-` after `--build` when descriptor 2 of its command
# substitution is absent or is an end of that substitution's pipe. Otherwise it passes a descriptor numbered 10
# or higher, which `saved` holds and `2>&"$saved"` restores as the caller's standard error for build
# diagnostics. If `$2` names a closed descriptor, the `{ :; }` redirection fails and `saved` stays empty; in
# posix mode the same failure of `exec` ends the shell.
if [[ ${1-} == --build ]]; then
  POSIXLY_CORRECT=1
  \unset -f mapfile printf read
  saved=
  [[ ${2-} != [123456789][0123456789]* || ${2-} == *[!0123456789]* ]] ||
    { { :; } 2>&"$2" && saved=$2 && \exec 2>&"$saved"; }
fi

# Bash parses each compound command before executing it. Keeping the release test in a separate command lets
# bash 3.2 report the refusal and exit before parsing `[[ -R ]]`, which requires bash 4.3.
if ((BASH_VERSINFO[0] < 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] < 4))); then
  ! (POSIXLY_CORRECT=1) 2>/dev/null || POSIXLY_CORRECT=1
  [[ :$SHELLOPTS: != *:posix:* ]] || { \unset -f printf; } 2>/dev/null || :
  printf 'tool.sh: no build outside a clean shell: %s\n' 'bash is older than bash 4.4' >&2 || :
  [[ ${1-} != --build ]] || printf no-clean-shell || :
  \exit 126
fi

# A caller's readonly function named `refuse` blocks this definition, so the `||` branch reports that readonly
# function and exits with status 126. Even with `errexit` set, bash runs the `||` branch when the definition
# fails. Unless `POSIXLY_CORRECT` is a name reference, the branch attempts to enable posix mode by assigning
# `POSIXLY_CORRECT=1`. In posix mode, bash resolves `unset` and `exit` as special builtins before it looks up a
# function.
function refuse {
  [[ -R POSIXLY_CORRECT ]] || ! (POSIXLY_CORRECT=1) 2>/dev/null || POSIXLY_CORRECT=1
  [[ :$SHELLOPTS: != *:posix:* ]] || { \unset -f printf; } 2>/dev/null || :
  printf 'tool.sh: no build outside a clean shell: %s\n' "$1" >&2 || :
  [[ ${2-} != --build ]] || printf no-clean-shell || :
  \exit 126
} || {
  [[ -R POSIXLY_CORRECT ]] || ! (POSIXLY_CORRECT=1) 2>/dev/null || POSIXLY_CORRECT=1
  [[ :$SHELLOPTS: != *:posix:* ]] || { \unset -f printf; } 2>/dev/null || :
  \printf 'tool.sh: no build outside a clean shell: %s\n' "the caller's shell holds a readonly function named refuse" \
    >&2 || :
  [[ ${1-} != --build ]] || \printf no-clean-shell || :
  \exit 126
}

[[ -f /usr/bin/env && -x /usr/bin/env ]] || \refuse '/usr/bin/env is no executable file' "${1-}"
[[ -f /bin/bash && -x /bin/bash ]] || \refuse '/bin/bash is no executable file' "${1-}"
[[ -r /proc/self/cmdline ]] || \refuse '/proc/self/cmdline is not readable' "${1-}"
[[ -r /proc/self/environ ]] || \refuse '/proc/self/environ is not readable' "${1-}"

function launch {
  if [[ :$SHELLOPTS: != *:posix:* && ! -R POSIXLY_CORRECT && -z ${POSIXLY_CORRECT+x} ]] &&
    (POSIXLY_CORRECT=1) 2>/dev/null; then
    POSIXLY_CORRECT=1
    \export -n POSIXLY_CORRECT
  fi
  [[ $1 != no-clean-shell ]] || \exit 126
  [[ $1 != failed ]] || \exit 127
  if [[ $1 == /*/target/tools/*/debug/kestrike-tools && $1 != *$'\n'* && :$SHELLOPTS: == *:posix:* ]]; then
    # Bash exports a function defined over an exported one, and each function defined under `allexport`.
    # Removing `refuse` and `launch` keeps both out of the binary's environment.
    \unset -f refuse launch
    if [[ ${2-} == --fresh-build ]]; then
      \exec "$3/${1##*/target/tools/}" "${1%/target/tools/*/debug/kestrike-tools}" "${@:4}"
    else
      \exec "$1" "${1%/target/tools/*/debug/kestrike-tools}" "${@:2}"
    fi
    \exit
  fi
  \refuse "the build's shell gave no proof of its start"
} || \refuse "the caller's shell holds a readonly function named launch"

# The assignment to `POSIXLY_CORRECT` turns on posix mode, where the special builtins `exec` and `unset` run
# ahead of a caller's function of the same name, and the backslash keeps each word out of alias expansion.
# `unset -n` clears a caller's name reference itself before `unset -v` clears a variable with its attributes.
# When the caller's shell has descriptor 2 closed, bash can leave an end of the command substitution's pipe on
# descriptor 2 of the subshell. `-ef` is true for two paths to one file, and both ends of a pipe are one file,
# so the test distinguishes the caller's standard error from either pipe end. `{saved}>&2` saves the caller's
# standard error on the lowest free descriptor numbered 10 or higher before the subshell redirects standard
# error to `/dev/null`.
# Its standard input is /dev/null, so the caller's input stays whole for the binary.
# `exec -c` gives `/usr/bin/env` and its loader an empty environment, and `env -i` gives the build's shell the
# listed names alone.
# `[[ -R $entry ]]` identifies a name reference before indirect expansion can read its target. Bash 5.2 under
# nounset reports `${name@a}` of an unset name as an error, so the test reads the attributes of a set name.
if [[ ${1-} != --build ]]; then
  \launch "$(
    [[ :$SHELLOPTS: == *:posix:* || -R POSIXLY_CORRECT || -n ${POSIXLY_CORRECT+x} ]] ||
      { POSIXLY_CORRECT=1; } 2>/dev/null
    if [[ :$SHELLOPTS: == *:posix:* ]]; then
      { \unset -n entry fields saved; \unset -v entry fields saved; } 2>/dev/null
      if [[ -e /proc/self/fd/2 && ! /proc/self/fd/2 -ef /proc/self/fd/1 ]]; then
        \exec {saved}>&2 2>/dev/null
      else
        saved=-
        \exec 2>/dev/null
      fi
      fields=()
      for entry in PATH HOME CARGO_HOME RUSTUP_HOME CARGO_BUILD_JOBS TMPDIR LANG LC_ALL LC_COLLATE LC_CTYPE \
        LC_MESSAGES LC_MONETARY LC_NUMERIC LC_TIME TERM; do
        [[ -R $entry || -z ${!entry+x} || ${!entry@a} != *x* || ${!entry@a} == *[aA]* ]] ||
          fields+=("$entry=${!entry}")
      done
      if [[ ${1-} == --fresh-build ]]; then
        \exec -c /usr/bin/env -i "${fields[@]}" /bin/bash --noprofile --norc -- "${BASH_SOURCE[0]}" --build \
          "$saved" "${2-}" </dev/null
      else
        \exec -c /usr/bin/env -i "${fields[@]}" /bin/bash --noprofile --norc -- "${BASH_SOURCE[0]}" --build \
          "$saved" </dev/null
      fi
    fi
  )" "$@"
  \exit 126
fi

function allowed {
  fields=()
  for entry in PATH HOME CARGO_HOME RUSTUP_HOME CARGO_BUILD_JOBS TMPDIR LANG LC_ALL LC_COLLATE LC_CTYPE \
    LC_MESSAGES LC_MONETARY LC_NUMERIC LC_TIME TERM; do
    [[ -R $entry || -z ${!entry+x} || ${!entry@a} != *x* || ${!entry@a} == *[aA]* ]] ||
      fields+=("$entry=${!entry}")
  done
}

fail() {
  printf 'tool.sh: %s\n' "$1" >&2 || true
  printf failed || true
  exit 127
}

prepare() {
  local +x source directory top workflow line value at pin='' pins=0 rustup entry rest shown host='' hosts=0
  local +x installed toolchain found cargo rustc wrapper log extra cache built
  local +x chunks=() fields=() lines=()
  local +x output=${1-}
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

  # `--fresh-build` requires an empty directory, so Cargo starts with a clean build state. The launcher
  # rejects the directory if the subshell cannot verify that it is empty: a directory without read
  # permission and a glob setting the subshell cannot make can each hide an entry.
  # Cargo expands `{...}` in `CARGO_BUILD_BUILD_DIR` as a path template, so the launcher rejects a
  # directory whose path holds a brace.
  if [[ -n $output ]]; then
    # A trailing slash forces path resolution to follow the final symlink.
    [[ -d $output && ! -L ${output%"${output##*[!/]}"} ]] || fail "$output is not a directory"
    [[ ${output%"${output##*[!/]}"} != */. ]] || fail "$output ends in a dot component"
    [[ $output != *[{}]* ]] || fail "$output holds a brace, which Cargo reads as a template"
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
  [[ $top != *$'\n'* ]] || fail "the top level's path holds a line feed"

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
  ((pins == 1)) && { printf '%s' "$pin" | /usr/bin/env -i LC_ALL=C /usr/bin/grep -qv '[^!-~]'; } 2>/dev/null ||
    fail "$workflow pins no single STABLE toolchain"

  # The launcher validates the workflow pin before reporting a missing `rustup`.
  [[ -n $rustup ]] || fail "no rustup on PATH"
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

  # Cargo can reuse cached `rustc -vV` output for an unchanged rustc executable. The preparation starts
  # the pinned rustc itself, in the build's environment, so a rustc that cannot start fails the call.
  cache=$output/.rustc_info.json
  built=
  if log=$("$rustc" -vV 2>&1); then
    [[ ! -L $cache && (-f $cache || ! -e $cache) ]] || fail "$cache is not a regular file"
    if log=$("$cargo" build --locked --quiet --package kestrike-tools --bin kestrike-tools --target "$host" \
      --target-dir "$output" 2>&1 && printf '\n%s' 'tool.sh: built'); then
      [[ $log != *$'\n''tool.sh: built' ]] || built=yes
    fi
  fi
  if [[ -z $built ]]; then
    printf '%s\n' "$log" >&2 || true
    # Removing the cache file makes the next call's Cargo run its rustc probes again.
    if [[ -f $cache && ! -L $cache ]]; then
      command rm -f -- "$cache" || true
    fi
    fail "the build of kestrike-tools failed"
  fi
  printf '%s' "$top/target/tools/$host/debug/kestrike-tools"
}

# `/proc/self/cmdline` and `/proc/self/environ` hold this process's start arguments and environment entries as
# NUL-terminated fields. `read -d ''` returns 0 when it consumes a NUL and nonzero at EOF or at a read error, and
# it leaves any unterminated final field in `field`. Under a UTF-8 locale, bash 5.2 can consume a NUL after a
# UTF-8 lead byte as part of the same character. The shell sets `LC_ALL=C` so `read` recognizes NUL delimiters
# bytewise. The `read -N 1` probe clears `extra` at EOF. A read error or failed open leaves the `x` sentinel
# intact.
if [[ ${1-} == --build ]]; then
  [[ -z $saved ]] || \exec {saved}>&-
  set -uo pipefail
  argv=() field='' extra=x locale=${LC_ALL-} locale_set=${LC_ALL+x}
  LC_ALL=C
  { while IFS= read -r -d '' field; do argv+=("$field"); done
    read -r -N 1 extra || :; } 2>/dev/null </proc/self/cmdline || :
  [[ -z $extra ]] || \refuse '/proc/self/cmdline is not readable' --build
  [[ -z $field ]] || \refuse "/proc/self/cmdline is not the launcher's start of the build's shell" --build
  envp=() extra=x
  { while IFS= read -r -d '' field; do envp+=("$field"); done
    read -r -N 1 extra || :; } 2>/dev/null </proc/self/environ || :
  [[ -z $extra ]] || \refuse '/proc/self/environ is not readable' --build
  [[ -z $field ]] || \refuse "/proc/self/environ is not the launcher's list of names" --build
  if [[ -n $locale_set ]]; then LC_ALL=$locale; else \unset -v LC_ALL; fi
  set -- /bin/bash --noprofile --norc -- "${BASH_SOURCE[0]}" "$@"
  ((${#argv[@]} == $#)) || \refuse "/proc/self/cmdline is not the launcher's start of the build's shell" --build
  for ((at = 0; at < $#; at++)); do
    [[ ${argv[at]} == "${@:at+1:1}" ]] ||
      \refuse "/proc/self/cmdline is not the launcher's start of the build's shell" --build
  done
  \allowed
  ((${#envp[@]} == ${#fields[@]})) || \refuse "/proc/self/environ is not the launcher's list of names" --build
  for ((at = 0; at < ${#fields[@]}; at++)); do
    [[ ${envp[at]} == "${fields[at]}" ]] ||
      \refuse "/proc/self/environ is not the launcher's list of names" --build
  done
  shift 5
  \unset -v POSIXLY_CORRECT
  (($# == 2 || $# == 3)) && [[ $2 == - || -n $saved ]] || fail "--build is the launcher's own word"
  (($# == 2)) || [[ $3 == /* ]] || fail "--fresh-build names no absolute path"
  prepare "${3-}"
fi
