#!/usr/bin/env bash
# Usage: GD2_TREE=CHECKOUT GD2_WORK=DIR [GD2_READINESS=1] rows.sh >lines.txt
# Runs the GD-2 rows on the stand-in and prints one line a step: the row, the step, the command's exit and
# what it printed, with paths, digests and times replaced by DAY, SHA256 and TIME. README.md states each row
# and what GD2_TREE has to hold. The six whole days run side by side and take one run window of 300 s.
set -u
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
say() { printf '%s %s: %s\n' "$1" "$2" "$3"; }
after() { say "$1" "$2" "$(said "$1")"; }
state() { say "$1" "marks" "$(marks "$1"); target $(target "$1")"; }

# day NAME MODE runs one whole day. MODE is restored (the target started behind the run window's end, then
# restore and seal), early (started 15 s behind the run's end, restore, seal), unrestored (started the same
# way, seal with no restore, then restore) or stopped (never started, seal).
day() {
  local name=$1 mode=$2 end
  newday "$name" ${REVISION:+REVISION=$REVISION}
  ctl "$name" run
  after "$name" run
  end=$(($(cat "$work/days/$name/W") + 296))
  "$here/collect.sh" "$work/days/$name" "$tree"
  case $mode in
  restored)
    until_second $((end + 12))
    start "$name"
    ctl "$name" restore
    after "$name" restore
    ;;
  early)
    sleep 15
    start "$name"
    ctl "$name" restore
    after "$name" restore
    ;;
  unrestored)
    sleep 15
    start "$name"
    ;;
  esac
  until_second $((end + 1))
  ctl "$name" seal
  after "$name" seal
  say "$name" judge "$(judge "$name" 1)"
  if [ "$mode" = unrestored ] && [ -z "${GD2_READINESS-}" ]; then
    ctl "$name" restore
    after "$name" "restore behind the seal"
    say "$name" "judge behind that restore" "$(judge "$name" 2)"
    ctl "$name" seal
    after "$name" "seal once more"
  fi
  state "$name"
  [ -z "${GD2_READINESS-}" ] || "$here/receipt.sh" "$name"
}

if [ -n "${GD2_READINESS-}" ]; then
  REVISION=$(git -C "$tree" rev-parse HEAD)
  for pair in "g1 restored" "g2 early" "g4 unrestored"; do
    set -- $pair
    day "$1" "$2" >"$work/$1.lines" &
  done
  wait
  cat "$work/g1.lines" "$work/g2.lines" "$work/g4.lines"
  exit 0
fi

for pair in "d1 restored" "d2 early" "d4 unrestored" "e4 unrestored" "d7 stopped" "e7 stopped"; do
  set -- $pair
  day "$1" "$2" >"$work/$1.lines" &
done

# One approval, a second run in a new evidence directory under the same operator file.
again() {
  local day=$work/days/$1
  mv "$day/evidence" "$day/evidence-first"
  mkdir "$day/evidence"
  cp "$day/package.json" "$day/evidence/package.json"
  rm -f "$day/plane/alarm" "$day/plane/alarm-at" "$day/plane/launched" "$day/plane/count-describe-alarms"
  "$here/snap.sh" "$day" "$tree"
  ctl "$1" run
  after "$1" "run in a new evidence directory"
  state "$1"
}
quick="OBS=1 EFFECT=5 DEADLINE=20"
newday r07 OBS=2 EFFECT=5 DEADLINE=20
echo "4 gd2-guardrail-6" >"$work/days/r07/plane/alarm-at"
ctl r07 run; after r07 run; state r07; start r07; again r07
newday r08 $quick
ctl r08 run; start r08; ctl r08 restore; after r08 restore; again r08
newday r09 $quick
ctl r09 run; again r09

# An abort ahead of the stop request: an alarm at the first read, and an unhealthy standby.
newday s03 $quick
echo gd2-guardrail-3 >"$work/days/s03/plane/alarm"
ctl s03 run; after s03 run; state s03
ctl s03 restore; after s03 restore
ctl s03 run; after s03 "run again"
newday r02 $quick
sed -i '2s/"healthy":true/"healthy":false/' "$work/days/r02/snapshot/hosts.jsonl"
ctl r02 run; after r02 run; state r02
"$here/snap.sh" "$work/days/r02" "$tree"
ctl r02 run; after r02 "run again"
again r02

# A run killed in the first alarm read, in the second, inside the stop request and in the observation.
killed() {
  local name=$1
  newday "$name" $quick
  shift
  "$@"
  say "$name" kill "$(hit "$name" KILL)"
  after "$name" run
  state "$name"
  ctl "$name" restore; after "$name" restore
}
slow() { echo "$2" >"$work/days/$1/plane/knob-slow"; }
killed s07 slow s07 "describe-alarms 1 8"
"$here/snap.sh" "$work/days/s07" "$tree"
ctl s07 run; after s07 "run again"
killed s08 slow s08 "describe-alarms 2 8"
hang() { echo 8 >"$work/days/s09/plane/knob-stop-hang"; slow s09 "stop-instances 1 0"; }
killed s09 hang
start s09; ctl s09 restore; after s09 "restore behind the start"
killed s10 slow s10 "describe-alarms 4 8"

wait
cat "$work/d1.lines" "$work/d2.lines" "$work/d4.lines" "$work/e4.lines" "$work/d7.lines" "$work/e7.lines"
