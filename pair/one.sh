#!/bin/bash
set -u
ulimit -c 0
out=${PAIR_OUT:-}
exe=${1:-}; n=${2:-}; cpu=${3:-}; tag=${4:-}
[ -n "$out" ] && [ -n "$exe" ] && [ -n "$n" ] && [ -n "$cpu" ] && [ -n "$tag" ] || { echo "usage: PAIR_OUT=<directory> one.sh EXE GETS CPU TAG [VAR=VALUE ...]"; exit 2; }
shift 4
[ -f "$out/bin/$exe" ] || exit 3
mkdir -p "$out/runs"
date -u +%H:%M:%S > "$out/runs/$tag.at"
env PAIRPROF_WORKLOAD=1 PAIRPROF_REQUESTS="$n" PAIRPROF_PASSES=2 PAIRPROF_RATE=1000000 PAIRPROF_DOSE=0:0:0 \
  PAIRPROF_ORACLE29= PAIRPROF_WORDS=0 PAIRPROF_KTIME=0 PAIRPROF_AHEAD27=0:0 PAIRPROF_FORMS29=0 \
  PAIRPROF_ARMS="tree:0:0" PAIRPROF_ORDER=0 PAIRPROF_FLIGHTS=1 PAIRPROF_BARE26=1 PAIRPROF_JITTER=0:0:0:0 \
  PAIRPROF_EXTRA=3 PAIRPROF_WARM=0 NOLOG48=1 CLOCK46=0 SHADOW34=0 SHADOW34_CPU="$cpu" SHADOW34_BUS=$((0x40 + cpu)) SHADOW35=0 \
  SHADOW35_CPU="$cpu" CTRL_CPU=$((cpu + 1)) BUS="$cpu" "$@" \
  setarch "$(uname -m)" -R taskset -c "$cpu" "$out/bin/$exe" > "$out/runs/$tag.full" 2>&1
echo "status $?" >> "$out/runs/$tag.full"
grep -E "PAIRPROF|COUNT72|LOAD72|REPLACE72|panicked|assert|status" "$out/runs/$tag.full" | sed 's/^.*PAIRPROF13 /PAIRPROF13 /' > "$out/runs/$tag.log"
