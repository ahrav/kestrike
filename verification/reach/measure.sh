#!/usr/bin/env bash
# Usage: verification/reach/measure.sh FAMILY STATE SCRATCH
#
# docs/agents/simulation.md, "Measure the typed-outcome register", states
# where to run it and what STATE and SCRATCH hold. Each batch of five roots
# runs under a bound of BATCH_SECONDS (3600 by default). Each start of
# `reach-measure campaign-executable` and `reach-measure batches`, the
# launcher's build of the tools included, runs under a bound of
# TOOL_SECONDS (1800 by default). `reach-measure hold` and its launcher's
# build run under no bound.
# `lane-supervise` applies TOOL_SECONDS to each inner launcher invocation of
# `reach-measure` (default: 1800 seconds). The TOOL_SECONDS timer starts after
# the outer launcher builds the tools; that build runs under no bound.
# In POSIX mode, a trapped signal interrupts Bash's `read` builtin.
builtin set +o posix
if shopt -qo posix; then
  echo "measure.sh: POSIX mode stays on behind \`set +o posix\`" >&2
  exit 2
fi
builtin set -euo pipefail
# Bash exports `SHELLOPTS` and `BASHOPTS` to each child when its own
# environment holds them, and a child Bash then starts with those options:
# with `monitor` among them, each batch's shell puts its worker in a
# process group apart from the pool's. The script keeps both variables to
# its own shell. Group-directed signals reach every `lane-supervise`
# process in the script's process group.
export -n SHELLOPTS BASHOPTS
builtin set +m
# The script's descriptor moves and closes need the `exec` builtin itself.
builtin unset -f exec
# Clearing `TMOUT` lets `read` wait past an inherited timeout.
TMOUT=
# The status reads and the stop traps compare `status` and `line` as strings:
# empty for a missing answer, `0` for success. A startup file's integer
# attribute turns an empty value into `0`.
# The stop traps read an empty `stop` or `report` as an absent descriptor, and
# the exit trap reads an empty `answer` as an absent directory. With `0` in
# place of the empty value, a trap would write to or read descriptor 0, or
# remove the path `0`.
# Bash assigns `holder_PID` at each `coproc holder` and reads `TMOUT` at each
# `read`. Through a name reference, the coprocess's ID goes into another
# variable, and another variable's value bounds each `read`.
if [[ -R TMOUT || -R answer || -R archive || -R bash || -R batch_seconds || -R campaign ||
  -R checkout || -R commit || -R extent || -R family || -R first || -R firsts || -R flags ||
  -R here || -R holder || -R holder_PID || -R host || -R last || -R line || -R lines || -R long ||
  -R long_set || -R messages || -R name || -R out || -R processors || -R profile ||
  -R profiles || -R reach || -R recovery || -R report || -R restarted || -R restarts || -R root ||
  -R scratch || -R sites || -R state || -R status || -R stop || -R tool_seconds || -R tools ||
  -R width || -R workers || -R xargs ]] ||
  ! builtin unset -v answer archive bash batch_seconds campaign checkout commit extent family \
    first firsts flags here holder holder_PID host last line lines long long_set messages name \
    out processors profile profiles reach recovery report restarted restarts root scratch sites \
    state status stop tool_seconds tools width workers xargs 2> /dev/null; then
  trap "" PIPE XFSZ
  builtin printf '%s\n' "measure.sh: a name that the script assigns is a name reference or a read-only variable" >&2 2> /dev/null || :
  exit 2
fi

family=$1
state=$2
scratch=$3
batch_seconds=${BATCH_SECONDS:-3600}
if [[ ! "$batch_seconds" =~ ^[1-9][0-9]*$ ]]; then
  echo "measure.sh: BATCH_SECONDS must be a positive integer" >&2
  exit 2
fi
tool_seconds=${TOOL_SECONDS:-1800}
if [[ ! "$tool_seconds" =~ ^[1-9][0-9]*$ ]]; then
  echo "measure.sh: TOOL_SECONDS must be a positive integer" >&2
  exit 2
fi
workers=${BATCH_WORKERS:-28}
if [[ ! "$workers" =~ ^[1-9][0-9]*$ ]]; then
  echo "measure.sh: BATCH_WORKERS must be a positive integer" >&2
  exit 2
fi
processors=$(nproc)
if ((workers > processors)); then workers=$processors; fi
flags="-C instrument-coverage -C target-feature=+lse"
# The named run is roots 1 to `last` of each profile, in batches of
# `width` roots. The recovery profiles, which the worker's listing marks
# `class=recovery`, run with `restarts`, `cluster-long` with `long` and
# `cluster-extent` with `extent`, the `same_time` limit under which its
# roots end with a verdict.
last=50
width=5
restarts=restarts=20
extent=same_time=800
long=(turns=100000000 records=10000000 bytes=480000000)
builtin printf -v long_set '%s,' "${long[@]}"
long_set=${long_set%,}
if ((last % width != 0)); then
  echo "measure.sh: the last root $last is no multiple of the batch width $width" >&2
  exit 2
fi

checkout=$(git rev-parse --show-toplevel)
host=$(rustc -vV | sed -n 's/^host: //p')
if [[ $host != aarch64-* ]]; then
  echo "measure.sh: the named run is measured on an aarch64 host; this host is ${host:-unknown}" >&2
  exit 2
fi
tools="$(rustc --print sysroot)/lib/rustlib/$host/bin"
if [[ ! -x "$tools/llvm-profdata" ]]; then
  echo "measure.sh: run \`rustup component add llvm-tools\` first" >&2
  exit 2
fi
# The `PATH` lookup makes launcher interpreter selection independent of
# this shell's `argv[0]`.
if ! bash=$(builtin set +h; builtin type -P bash) || [[ ! -f "$bash" || ! -x "$bash" ]]; then
  echo "measure.sh: the search path holds no bash" >&2
  exit 2
fi
if ! here=$(pwd -P && echo .); then
  echo "measure.sh: the working directory cannot be read" >&2
  exit 2
fi
here=${here%.}
here=${here%$'\n'}
case $bash in /*) ;; *) bash="$here/$bash" ;; esac
if ! xargs=$(builtin set +h; builtin type -P xargs) || [[ ! -f "$xargs" || ! -x "$xargs" ]]; then
  echo "measure.sh: the search path holds no xargs" >&2
  exit 2
fi
case $xargs in /*) ;; *) xargs="$here/$xargs" ;; esac
clean() {
  local status
  status=$(git -C "$checkout" status --porcelain --untracked-files=all)
  if [[ -n "$status" ]]; then
    echo "measure.sh: the checkout has uncommitted changes or untracked files" >&2
    exit 2
  fi
}
clean
case $state in /*) ;; *) state="$here/$state" ;; esac
case $scratch in /*) ;; *) scratch="$here/$scratch" ;; esac
if [[ -e "$scratch" || -L "$scratch" || -e "$state" || -L "$state" ]]; then
  echo "measure.sh: STATE and SCRATCH must be new directories" >&2
  exit 2
fi
# The supervisor's build below makes `target/reach-measure` of the checkout,
# so an operand that names that directory, or one below it, is new here and
# stands where the build writes. The comparison takes the operand as it is
# spelled: a name that reaches the directory through a link, a `.` or a
# `..` is not seen.
for name in "$state" "$scratch"; do
  case $name/ in
  "$checkout/target/reach-measure/"*)
    echo "measure.sh: STATE and SCRATCH must stand outside target/reach-measure of the checkout, where the script builds the supervisor" >&2
    exit 2
    ;;
  esac
done
commit=$(git -C "$checkout" rev-parse HEAD)

reach=(cargo run --locked --release --manifest-path "$checkout/verification/reach/tool/Cargo.toml" --)
sites=$("${reach[@]}" sites "$family")
if grep -q '^ambiguous ' <<< "$sites"; then
  grep '^ambiguous ' <<< "$sites" >&2
  echo "measure.sh: qualify these paths before measuring" >&2
  exit 2
fi

# The build uses the workspace lockfile the commit tracks and, under
# `--locked`, ends with an error where the manifests ask for more than that
# file holds. The archive records the lockfile it used. The supervisor that
# the script starts, for the archive and for each freeze, is the program
# that stands behind this build in `target/reach-measure` of the checkout,
# the build's target directory and its build directory. A target directory
# that the environment names can be another checkout's as well, whose
# build would replace the program between this build and a later start.
# Cargo gets the directory as a name below its working directory, the
# checkout, so no part of the checkout's path is read as a template of the
# build directory. Two other builds can still write to that directory. Two
# measurements of one checkout at one time build into it, and the later
# build replaces the program of the earlier: the same sources, since a
# measured checkout is clean at one commit, built under that run's
# environment. And the build of another checkout writes to it where both
# reach one `target` through a link. The `TOOL_SECONDS`
# bound of `campaign-executable` starts after the `campaign-supervisor`
# build finishes. `mktemp` creates the output directory with mode 0700.
messages=$(cd "$checkout" && CARGO_TARGET_DIR=target/reach-measure \
  CARGO_BUILD_BUILD_DIR=target/reach-measure \
  cargo build --locked --release -p campaign-supervisor --message-format=json-render-diagnostics)

answer=
stop=
report=
status=
line=
# A stop trap exits with the last nonempty line that the script or the trap
# read from the status end. Where that line is `0` or the status end gave
# none, the trap exits with its signal's code.
trap 'trap "" HUP INT TERM
(builtin printf H >&"$stop") 2> /dev/null || :
[[ $status != 0 ]] || status=
while IFS= builtin read -r -u "$report" line 2> /dev/null; do status=${line:-$status}; done
[[ $status != 0 ]] || status=
exit "${status:-129}"' HUP
trap 'trap "" HUP INT TERM
(builtin printf I >&"$stop") 2> /dev/null || :
[[ $status != 0 ]] || status=
while IFS= builtin read -r -u "$report" line 2> /dev/null; do status=${line:-$status}; done
[[ $status != 0 ]] || status=
exit "${status:-130}"' INT
trap 'trap "" HUP INT TERM
(builtin printf T >&"$stop") 2> /dev/null || :
[[ $status != 0 ]] || status=
while IFS= builtin read -r -u "$report" line 2> /dev/null; do status=${line:-$status}; done
[[ $status != 0 ]] || status=
exit "${status:-143}"' TERM
trap 'trap : HUP INT TERM
[[ -z "$answer" ]] || command rm -rf -- "$answer" || :' EXIT
# `mktemp` runs with HUP, INT and TERM ignored, so a signal to the script's
# group leaves it to print the name of the directory it made.
answer=$(trap "" HUP INT TERM; mktemp -d --tmpdir measure.XXXXXXXXXX)
# The launcher's descriptors 3 and 4 are the stop end and the status end.
# Inherited jobserver flags can identify those same descriptors as jobserver
# endpoints.
coproc holder {
  trap "" QUIT
  builtin unset MAKEFLAGS MFLAGS CARGO_MAKEFLAGS
  exec "$bash" "$checkout/scripts/tool.sh" reach-measure hold 3 4 \
    "$bash" "$checkout/scripts/tool.sh" lane-supervise --drain "$tool_seconds" \
    "$bash" "$checkout/scripts/tool.sh" reach-measure campaign-executable \
    3<&0 4>&1 <<< "$messages" > "$answer/campaign"
}
# Bash unsets `holder` and closes its descriptors when it reaps the
# coprocess, so the descriptor move can fail. After a failed move, `stop` and
# `report` name the null device, and the missing status line ends the script
# with 125.
{ exec {stop}>&"${holder[1]-}"- {report}<&"${holder[0]-}"-; } 2> /dev/null ||
  exec {stop}> /dev/null {report}< /dev/null
status=
line=
# PIPE and XFSZ keep their inherited actions until a status read has ended,
# so `2> /dev/null` sends Bash's own error line of a failed read to the null
# device.
while IFS= builtin read -r -u "$report" status 2> /dev/null && [[ -z $status ]]; do :; done
# With PIPE and XFSZ ignored, a write of the missing-status line to a pipe
# whose read ends are closed, or to a file at its size limit, returns an
# error; `|| :` lets the script continue.
# `2> /dev/null` behind `>&2` sends Bash's own write-error message to the
# null device, so when a stop signal interrupts a blocked write of the
# missing-status message, the stop trap runs.
[[ -n $status ]] || trap "" PIPE XFSZ
[[ -n $status ]] || builtin printf '%s\n' "measure.sh: reach-measure hold gave no status" >&2 2> /dev/null || :
# When `status` differs from 0, the script sets HUP, INT and TERM to ignored
# before descriptor cleanup, preserving `${status:-125}` as the exit status.
[[ $status == 0 ]] || trap "" HUP INT TERM
exec {stop}>&- {report}<&-
stop=
report=
[[ $status == 0 ]] || exit "${status:-125}"
if ! builtin mapfile -t lines 2> /dev/null < "$answer/campaign" || ((${#lines[@]} != 1)) || [[ -z "${lines[0]}" ]]; then
  trap "" PIPE XFSZ
  builtin printf '%s\n' "measure.sh: the answer file of campaign-executable cannot be read or is empty" >&2 2> /dev/null || :
  trap "" HUP INT TERM
  exit 125
fi
campaign=${lines[0]}
command rm -rf -- "$answer"
answer=
trap - EXIT HUP INT TERM

mkdir -p "$(dirname "$state")" "$(dirname "$scratch")"
mkdir -m 0700 "$state"
mkdir -m 0700 "$scratch"
mkdir "$scratch/build" "$scratch/probe" "$scratch/prof" "$scratch/out" "$scratch/manifests"
archive="$state/archive"
env -u CARGO_ENCODED_RUSTFLAGS RUSTFLAGS="$flags" \
  CARGO_TARGET_DIR="$scratch/target" \
  LLVM_PROFILE_FILE="$scratch/build/%p.profraw" \
  "$campaign" sim archive --output "$archive"

# The workers run with the loader environment the supervisor gives an
# archived worker: no inherited LD_* variable or GLIBC_TUNABLES.
for name in $(compgen -e); do
  case $name in LD_* | GLIBC_TUNABLES) builtin unset "$name" ;; esac
done
export archive scratch batch_seconds width
LD_LIBRARY_PATH="$archive/lib" LLVM_PROFILE_FILE="$scratch/probe/%p.profraw" \
  "$archive/worker" --capabilities > "$scratch/capabilities.txt"
if ! find "$scratch/probe" -name '*.profraw' -size +0 | grep -q .; then
  echo "measure.sh: the archived worker wrote no coverage profile" >&2
  exit 2
fi
profiles=$(awk '$1 == "profile:" && ($3 == "class=live" || $3 == "class=recovery") { print $2 }' \
  "$scratch/capabilities.txt")
if [[ -z "$profiles" ]] || grep -vqE '^[a-z0-9][a-z0-9-]*$' <<< "$profiles" ||
  [[ -n "$(sort <<< "$profiles" | uniq -d)" ]]; then
  echo "measure.sh: the worker's profile listing is empty, malformed or repeated" >&2
  exit 2
fi
recovery=$(awk '$1 == "profile:" && $3 == "class=recovery" { print $2 }' "$scratch/capabilities.txt")

# A sweep root takes one set of counts, and the sweep freezes one manifest
# for each profile under it. A completed freeze exits 0, or 1 for a verdict
# of its one-second sweep; any other status stops the script.
freeze() {
  local root=$1 status=0
  shift
  (cd "$scratch/build" && "$campaign" sweep --root "$state/$root" --archive "$archive" \
    --campaign reach --workers 1 --for 1 "$@" > /dev/null) || status=$?
  if ((status > 1)); then
    echo "measure.sh: the $root freeze exited $status" >&2
    exit 2
  fi
}
freeze default --profiles "$(paste -sd, <<< "$profiles")"
if [[ -n "$recovery" ]]; then
  freeze restarts --profiles "$(paste -sd, <<< "$recovery")" --set "$restarts"
fi
freeze long --profiles cluster-long --set "${long[0]}" --set "${long[1]}" --set "${long[2]}"
freeze extent --profiles cluster-extent --set "$extent"
for profile in $profiles; do
  root=default
  for restarted in $recovery; do
    if [[ $profile == "$restarted" ]]; then root=restarts; fi
  done
  if [[ $profile == cluster-long ]]; then root=long; fi
  if [[ $profile == cluster-extent ]]; then root=extent; fi
  cp "$state/$root/manifests/$profile.manifest" "$scratch/manifests/"
done

firsts=$(seq 1 "$width" "$last")
for profile in $profiles; do
  for first in $firsts; do echo "$profile $first"; done
done > "$scratch/batches.list"

# The pool leads its own process group, and `timeout --foreground` leaves
# each worker in that group, so a signal sent to the group reaches every
# batch. A worker that outlasts SIGTERM gets SIGKILL from its `timeout` 60
# seconds later.
trap 'trap "" HUP INT TERM
(builtin printf H >&"$stop") 2> /dev/null || :
[[ $status != 0 ]] || status=
while IFS= builtin read -r -u "$report" line 2> /dev/null; do status=${line:-$status}; done
[[ $status != 0 ]] || status=
exit "${status:-129}"' HUP
trap 'trap "" HUP INT TERM
(builtin printf I >&"$stop") 2> /dev/null || :
[[ $status != 0 ]] || status=
while IFS= builtin read -r -u "$report" line 2> /dev/null; do status=${line:-$status}; done
[[ $status != 0 ]] || status=
exit "${status:-130}"' INT
trap 'trap "" HUP INT TERM
(builtin printf T >&"$stop") 2> /dev/null || :
[[ $status != 0 ]] || status=
while IFS= builtin read -r -u "$report" line 2> /dev/null; do status=${line:-$status}; done
[[ $status != 0 ]] || status=
exit "${status:-143}"' TERM
exec {out}>&1
coproc holder {
  trap "" QUIT
  builtin unset MAKEFLAGS MFLAGS CARGO_MAKEFLAGS
  exec "$bash" "$checkout/scripts/tool.sh" reach-measure hold --group 3 4 \
    "$xargs" -a "$scratch/batches.list" -P "$workers" -n 2 sh -c 'seq "$2" $(($2 + width - 1)) |
  LD_LIBRARY_PATH="$archive/lib" LLVM_PROFILE_FILE="$scratch/prof/$1-$2-%p.profraw" \
  timeout --foreground --kill-after=60 "$batch_seconds" \
  "$archive/worker" --sweep "$scratch/manifests/$1.manifest" > "$scratch/out/$1-$2.out" ||
  { echo "measure.sh: the batch $1 $2 exited $?" >&2; exit 255; }' sh \
    3<&0 4>&1 < /dev/null >&"$out" {out}>&-
}
{ exec {stop}>&"${holder[1]-}"- {report}<&"${holder[0]-}"-; } 2> /dev/null ||
  exec {stop}> /dev/null {report}< /dev/null
status=
line=
while IFS= builtin read -r -u "$report" status 2> /dev/null && [[ -z $status ]]; do :; done
[[ -n $status ]] || trap "" PIPE XFSZ
[[ -n $status ]] || builtin printf '%s\n' "measure.sh: reach-measure hold gave no status" >&2 2> /dev/null || :
[[ $status == 0 ]] || trap "" HUP INT TERM
exec {stop}>&- {report}<&-
stop=
report=
[[ $status == 0 ]] || exit "${status:-125}"
coproc holder {
  trap "" QUIT
  builtin unset MAKEFLAGS MFLAGS CARGO_MAKEFLAGS
  exec "$bash" "$checkout/scripts/tool.sh" reach-measure hold 3 4 \
    "$bash" "$checkout/scripts/tool.sh" lane-supervise --drain "$tool_seconds" \
    "$bash" "$checkout/scripts/tool.sh" reach-measure batches \
    "$scratch" "$profiles" "$recovery" "$restarts" \
    "$long_set" "$extent" "$commit" "$flags" "$last" "$width" "$archive/build" \
    3<&0 4>&1 < /dev/null >&"$out" {out}>&-
}
{ exec {stop}>&"${holder[1]-}"- {report}<&"${holder[0]-}"-; } 2> /dev/null ||
  exec {stop}> /dev/null {report}< /dev/null
status=
line=
while IFS= builtin read -r -u "$report" status 2> /dev/null && [[ -z $status ]]; do :; done
[[ -n $status ]] || trap "" PIPE XFSZ
[[ -n $status ]] || builtin printf '%s\n' "measure.sh: reach-measure hold gave no status" >&2 2> /dev/null || :
[[ $status == 0 ]] || trap "" HUP INT TERM
exec {stop}>&- {report}<&- {out}>&-
stop=
report=
[[ $status == 0 ]] || exit "${status:-125}"
trap - HUP INT TERM
cat "$scratch/violations.txt" >&2

"$tools/llvm-profdata" merge -sparse -f "$scratch/merge.list" -o "$scratch/merged.profdata"
"$tools/llvm-cov" export -format=text -instr-profile "$scratch/merged.profdata" "$archive/worker" \
  > "$scratch/export.json"

clean
if [[ "$(git -C "$checkout" rev-parse HEAD)" != "$commit" ]]; then
  echo "measure.sh: HEAD moved during the run" >&2
  exit 2
fi
if [[ -e "$checkout/verification/reach/$family.json" ]]; then
  echo "rows whose state or count the new run changes:"
  "${reach[@]}" compare "$family" --export "$scratch/export.json"
fi
"${reach[@]}" measure "$family" --export "$scratch/export.json" --run "$scratch/run.json"
cat "$scratch/violations.txt" >&2
