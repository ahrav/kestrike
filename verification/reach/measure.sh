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
# In POSIX mode, a trapped signal interrupts Bash's `read` builtin.
set +o posix
if shopt -qo posix; then
  echo "measure.sh: POSIX mode stays on behind \`set +o posix\`" >&2
  exit 2
fi
set -euo pipefail
# Bash exports `SHELLOPTS` and `BASHOPTS` to each child when its own
# environment holds them, and a child Bash then starts with those options:
# with `monitor` among them, each batch's shell puts its worker in a
# process group apart from the pool's. The script keeps both variables to
# its own shell. Group-directed signals reach every `lane-supervise`
# process in the script's process group.
export -n SHELLOPTS BASHOPTS
set +m
# The script's descriptor moves and closes need the `exec` builtin itself.
unset -f exec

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
# `class=recovery`, run with `restarts` and `cluster-long` with `long`.
last=50
width=5
restarts=restarts=20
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
# file holds. The archive records the lockfile it used. The `TOOL_SECONDS`
# bound of `campaign-executable` starts after the `campaign-supervisor`
# build finishes. `mktemp` creates the output directory with mode 0700.
messages=$(cargo build --locked --release -p campaign-supervisor --message-format=json-render-diagnostics)

# The held command inherits `held`'s standard input and output. The
# coprocess gives `reach-measure hold` its stop end on descriptor 3 and its
# status end on descriptor 4. While `running` is set, `signalled` saves the
# first trapped signal's exit status in `caught` and closes the stop end if
# `stop` is set. If the signal arrives before `held` assigns `stop`, `held`
# closes the stop end after assignment. `held` uses status-line reads of at
# most 0.1 seconds, so Bash runs a trap that it queued before a read's
# `read(2)` when that read ends. `leave` ignores HUP, INT and TERM before its
# `exit`, so the exit trap runs whole.
answer=
kept=
running=
caught=
stop=
leave() {
  trap "" HUP INT TERM
  exit "${kept:-${caught:-$1}}"
}
release() {
  local end=$stop
  stop=
  if [[ -n $end ]]; then exec {end}>&-; fi
}
# `grant` writes one byte from a subshell, so the subshell receives SIGPIPE
# if the holder exits and closes the pipe's last read end before the write.
# `reach-measure hold` reads that byte before starting the command.
grant() {
  local end=$stop
  if [[ -n $end ]]; then (builtin printf g >&"$end") 2> /dev/null || :; fi
}
signalled() {
  if [[ -z $running ]]; then leave "$1"; fi
  caught=${caught:-$1}
  release
}
held() {
  local group=() ends=() in out line= part= got=0
  if [[ $1 == --group ]]; then
    group=(--group)
    shift
  fi
  exec {in}<&0 {out}>&1
  running=1
  coproc holder {
    trap "" QUIT
    exec "$bash" "$checkout/scripts/tool.sh" reach-measure hold "${group[@]}" 3 4 "$@" \
      3<&0 4>&1 0<&"$in" 1>&"$out" {in}<&- {out}>&-
  }
  # Bash unsets `holder` and closes both of its descriptors when it reaps a
  # holder that has ended. `ends` preserves the descriptor numbers if Bash
  # reaps the holder between the assignment and the move. After a failed
  # move, the missing status line ends the script with 125.
  ends=("${holder[@]-}")
  if [[ ${#ends[@]} == 2 ]] &&
    { exec {stop}>&"${ends[1]}"- {report}<&"${ends[0]}"-; } 2> /dev/null; then
    if [[ -n $caught ]]; then release; else grant; fi
    while :; do
      got=0
      IFS= builtin read -r -t 0.1 -u "$report" part || got=$?
      line+=$part
      ((got > 128)) || break
    done
    if ((got != 0)); then line=; fi
    exec {report}<&-
  fi
  exec {in}<&- {out}>&-
  release
  if [[ ! $line =~ ^(0|[1-9][0-9]{0,2})$ ]] || ((line > 255)); then
    echo "measure.sh: reach-measure hold gave no status" >&2
    line=125
  fi
  if ((line == 125)); then kept=125; fi
  running=
  if [[ -n $caught ]]; then leave "$caught"; fi
  if ((line != 0)); then leave "$line"; fi
}
trap 'caught=${caught:-129}; signalled 129' HUP
trap 'caught=${caught:-130}; signalled 130' INT
trap 'caught=${caught:-143}; signalled 143' TERM
trap 'trap : HUP INT TERM
[[ -z "$answer" ]] || rm -rf -- "$answer" || :' EXIT
# `mktemp` runs with HUP, INT and TERM ignored, so a signal to the script's
# group leaves it to print the name of the directory it made.
answer=$(trap "" HUP INT TERM; mktemp -d --tmpdir measure.XXXXXXXXXX)
held "$bash" "$checkout/scripts/tool.sh" lane-supervise --drain "$tool_seconds" \
  "$bash" "$checkout/scripts/tool.sh" reach-measure campaign-executable \
  <<< "$messages" > "$answer/campaign"
if ! mapfile -t lines < "$answer/campaign" || ((${#lines[@]} != 1)) || [[ -z "${lines[0]}" ]]; then
  echo "measure.sh: the answer file of campaign-executable cannot be read or is empty" >&2
  leave 125
fi
campaign=${lines[0]}
rm -rf -- "$answer"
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
  case $name in LD_* | GLIBC_TUNABLES) unset "$name" ;; esac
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
for profile in $profiles; do
  root=default
  for restarted in $recovery; do
    if [[ $profile == "$restarted" ]]; then root=restarts; fi
  done
  if [[ $profile == cluster-long ]]; then root=long; fi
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
trap 'caught=${caught:-129}; signalled 129' HUP
trap 'caught=${caught:-130}; signalled 130' INT
trap 'caught=${caught:-143}; signalled 143' TERM
held --group "$xargs" -a "$scratch/batches.list" -P "$workers" -n 2 sh -c 'seq "$2" $(($2 + width - 1)) |
  LD_LIBRARY_PATH="$archive/lib" LLVM_PROFILE_FILE="$scratch/prof/$1-$2-%p.profraw" \
  timeout --foreground --kill-after=60 "$batch_seconds" \
  "$archive/worker" --sweep "$scratch/manifests/$1.manifest" > "$scratch/out/$1-$2.out" ||
  { echo "measure.sh: the batch $1 $2 exited $?" >&2; exit 255; }' sh < /dev/null
held "$bash" "$checkout/scripts/tool.sh" lane-supervise --drain "$tool_seconds" \
  "$bash" "$checkout/scripts/tool.sh" reach-measure batches \
  "$scratch" "$profiles" "$recovery" "$restarts" \
  "$long_set" "$commit" "$flags" "$last" "$width" "$archive/build" < /dev/null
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
