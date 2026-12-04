#!/usr/bin/env bash
# Runs one case of the sim-host `host` test target alone, several times,
# with or without CPU load from busy-loop shells, and keeps each run's
# output.
#
# usage: sim-host-restart-lock-repro.sh TEST_BINARY OUT_DIR RUNS [LOAD] [SETTLE]
#
#   TEST_BINARY  the built `host` test executable, as
#                `cargo test -p sim-host --test host --no-run` prints it
#   OUT_DIR      a new or empty directory for the runs' output
#   RUNS         how many times the case runs, one run at a time
#   LOAD         how many `sh -c 'while :; do :; done'` processes run
#                beside the case (default 0)
#   SETTLE       delay in seconds between the load's start and the first
#                run (default 180 with a load, 0 without)
#
# Each run is `TEST_BINARY --exact CASE` from the crate's directory, which
# is what `cargo test -p sim-host --test host -- --exact CASE` starts.
# OUT_DIR/summary.tsv holds one line a run: its number, its exit status,
# its wall seconds and the 1-minute load average before and after it.
# OUT_DIR/batch.txt holds the processor count, the load averages at the
# start and the end of the batch, the numbers of load processes requested,
# started and left after the stop, and the numbers of runs, passes and
# failures.
set -u

CASE=${CASE:-a_restart_keeps_the_wait_after_a_failed_sweep}
binary=$1
out=$2
runs=$3
load=${4:-0}
settle=${5:-}
if [ -z "$settle" ]; then
  if [ "$load" -gt 0 ]; then settle=180; else settle=0; fi
fi

crate=$(cd "$(dirname "$0")/../crates/sim-host" && pwd)
mkdir -p "$out"
if [ -n "$(ls -A "$out")" ]; then
  echo "$out is not empty" >&2
  exit 2
fi

load1() { cut -d' ' -f1 /proc/loadavg; }

pids=()
stop_load() {
  local pid left=0
  for pid in "${pids[@]}"; do kill -KILL "$pid" 2>/dev/null; done
  for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null; done
  for pid in "${pids[@]}"; do
    if kill -0 "$pid" 2>/dev/null; then left=$((left + 1)); fi
  done
  echo "load processes started: ${#pids[@]}, left after the stop: $left" >>"$out/batch.txt"
  pids=()
}
trap stop_load EXIT

{
  echo "case: $CASE"
  echo "processors: $(nproc)"
  echo "load processes requested: $load, settle seconds: $settle"
  echo "loadavg before the load: $(cat /proc/loadavg)"
} >"$out/batch.txt"

i=0
while [ "$i" -lt "$load" ]; do
  sh -c 'while :; do :; done' &
  pids+=("$!")
  i=$((i + 1))
done
sleep "$settle"

echo "loadavg at the start of the batch: $(cat /proc/loadavg)" >>"$out/batch.txt"
printf 'run\tstatus\tseconds\tload1_before\tload1_after\n' >"$out/summary.tsv"
passed=0
failed=0
run=1
while [ "$run" -le "$runs" ]; do
  before=$(load1)
  started=$(date +%s.%N)
  (cd "$crate" && "$binary" --exact "$CASE") >"$out/run-$run.out" 2>"$out/run-$run.err"
  status=$?
  ended=$(date +%s.%N)
  after=$(load1)
  seconds=$(awk -v a="$started" -v b="$ended" 'BEGIN { printf "%.2f", b - a }')
  printf '%s\t%s\t%s\t%s\t%s\n' "$run" "$status" "$seconds" "$before" "$after" >>"$out/summary.tsv"
  if [ "$status" -eq 0 ]; then passed=$((passed + 1)); else failed=$((failed + 1)); fi
  run=$((run + 1))
done
echo "loadavg at the end of the batch: $(cat /proc/loadavg)" >>"$out/batch.txt"
trap - EXIT
stop_load
echo "runs: $runs, passed: $passed, failed: $failed" >>"$out/batch.txt"
cat "$out/batch.txt"
