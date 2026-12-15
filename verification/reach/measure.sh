#!/usr/bin/env bash
# Usage: verification/reach/measure.sh FAMILY STATE SCRATCH
#
# docs/agents/simulation.md, "Measure the typed-outcome register", states
# where to run it and what STATE and SCRATCH hold. Each batch of five roots
# has a BATCH_SECONDS time limit (default: 3600 seconds).
# `lane-supervise` applies TOOL_SECONDS to each inner launcher invocation of
# `reach-measure` (default: 1800 seconds). The TOOL_SECONDS timer starts after
# the outer launcher builds the tools; that build runs under no bound.
set -euo pipefail
# Bash exports `SHELLOPTS` and `BASHOPTS` to each child when its own
# environment holds them, and a child Bash then starts with those options:
# with `monitor` among them, each batch's shell puts its worker in a
# process group apart from the pool's. The script keeps both variables to
# its own shell. Group-directed signals reach every `lane-supervise`
# process in the script's process group.
export -n SHELLOPTS BASHOPTS
set +m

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
printf -v long_set '%s,' "${long[@]}"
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
# The `exec` in each start's background group keeps `$!` at the PID of
# `lane-supervise` and starts `lane-supervise` with the disposition of
# `INT` that the script inherited. The group's `trap "" QUIT` keeps `QUIT`
# ignored in `lane-supervise` and its command. A trapped `HUP`,
# `INT` or `TERM` interrupts `wait`, and Bash then runs the trap, where
# `$?` holds the status of `wait`: the exit status of `lane-supervise`, or
# 128 plus the signal's number for an interrupted `wait`. Each trap over a
# start ignores the three signals ahead of its `exit`, because Bash runs
# the trap of a second signal between two commands of a running trap.
messages=$(cargo build --locked --release -p campaign-supervisor --message-format=json-render-diagnostics)
answer=
# The `EXIT` trap sends SIGTERM only when `/proc/$!/stat` names `$$` as
# the parent of `$!`, which holds while `lane-supervise` is an unreaped
# child of this shell. The `kill` names the job whose command text holds
# `lane-supervise`. For a job started with job control off, Bash 5.2
# signals the job's process only while its job table holds that process
# as running, and it records there each child that its `SIGCHLD` handler
# reaps. If Bash reaps the child after the parent check, its job-table
# state makes `kill` skip that PID. The parent check covers the job
# table's stale state: a trapped signal can end `wait` after the kernel
# released the PID and before Bash recorded the exit. The trap then waits for `$!` while
# ignoring `HUP`, `INT`
# and `TERM`, which prevents those signals from interrupting that `wait`,
# and a 125 from that `wait` becomes the script's exit status.
# `lane-supervise` is the shell's only child during either start, so a
# `wait` for an ID that Bash has reaped returns at once. The trap then
# uses `:` for `HUP`, `INT` and `TERM` to preserve the script's exit
# status during cleanup. `rm` starts with the three signals at their
# default action unless the script inherited them as ignored. A failed
# removal preserves the script's exit status.
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'trap "" HUP INT TERM
record=
[[ -z ${!-} ]] || builtin read -r -d "" record 2> /dev/null < "/proc/$!/stat" || :
[[ ${record##*) } != ?" $$ "* ]] || kill -TERM "%?lane-supervise" 2> /dev/null || :
stopped=0
[[ -z ${!-} ]] || wait "$!" 2> /dev/null || stopped=$?
trap : HUP INT TERM
[[ -z "$answer" ]] || rm -rf -- "$answer" || :
[[ $stopped != 125 ]] || exit 125' EXIT
answer=$(mktemp -d --tmpdir measure.XXXXXXXXXX)
trap 'code=$?; trap "" HUP INT TERM; exit $((code == 125 ? 125 : 129))' HUP
trap 'code=$?; trap "" HUP INT TERM; exit $((code == 125 ? 125 : 130))' INT
trap 'code=$?; trap "" HUP INT TERM; exit $((code == 125 ? 125 : 143))' TERM
{
  trap "" QUIT
  exec "$bash" "$checkout/scripts/tool.sh" lane-supervise --drain "$tool_seconds" \
    "$bash" "$checkout/scripts/tool.sh" reach-measure campaign-executable
} <<< "$messages" > "$answer/campaign" &
wait "$!"
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
if ! mapfile -t lines < "$answer/campaign" || ((${#lines[@]} != 1)) || [[ -z "${lines[0]}" ]]; then
  echo "measure.sh: the answer file of campaign-executable cannot be read or is empty" >&2
  exit 125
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

# Under `set -m` the pool leads its own process group, and
# `timeout --foreground` leaves each worker in that group, so one signal to
# the group reaches every batch. A worker that outlasts SIGTERM gets SIGKILL
# from its `timeout` 60 seconds later.
# `reap` uses `:` for `HUP`, `INT` and `TERM` to preserve the script's exit
# status during cleanup.
pool=
reap() {
  trap : HUP INT TERM
  if [[ -n "$pool" ]]; then kill -TERM -- "-$pool" 2> /dev/null || true; fi
}
trap reap EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
set -m
xargs -a "$scratch/batches.list" -P "$workers" -n 2 sh -c 'seq "$2" $(($2 + width - 1)) |
  LD_LIBRARY_PATH="$archive/lib" LLVM_PROFILE_FILE="$scratch/prof/$1-$2-%p.profraw" \
  timeout --foreground --kill-after=60 "$batch_seconds" \
  "$archive/worker" --sweep "$scratch/manifests/$1.manifest" > "$scratch/out/$1-$2.out" ||
  { echo "measure.sh: the batch $1 $2 exited $?" >&2; exit 255; }' sh < /dev/null &
pool=$!
set +m
status=0
wait "$pool" || status=$?
if ((status != 0)); then exit "$status"; fi
pool=

# This `EXIT` trap stops `lane-supervise` as the trap over the first start
# does. Until `lane-supervise` starts, `$!` holds the PID of the pool,
# which Bash has reaped, so the trap's parent check fails for that PID.
trap 'trap "" HUP INT TERM
record=
[[ -z ${!-} ]] || builtin read -r -d "" record 2> /dev/null < "/proc/$!/stat" || :
[[ ${record##*) } != ?" $$ "* ]] || kill -TERM "%?lane-supervise" 2> /dev/null || :
stopped=0
[[ -z ${!-} ]] || wait "$!" 2> /dev/null || stopped=$?
trap : HUP INT TERM
[[ $stopped != 125 ]] || exit 125' EXIT
trap 'code=$?; trap "" HUP INT TERM; exit $((code == 125 ? 125 : 129))' HUP
trap 'code=$?; trap "" HUP INT TERM; exit $((code == 125 ? 125 : 130))' INT
trap 'code=$?; trap "" HUP INT TERM; exit $((code == 125 ? 125 : 143))' TERM
{
  trap "" QUIT
  exec "$bash" "$checkout/scripts/tool.sh" lane-supervise --drain "$tool_seconds" \
    "$bash" "$checkout/scripts/tool.sh" reach-measure batches \
    "$scratch" "$profiles" "$recovery" "$restarts" \
    "$long_set" "$commit" "$flags" "$last" "$width" "$archive/build"
} &
wait "$!"
trap - EXIT HUP INT TERM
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
