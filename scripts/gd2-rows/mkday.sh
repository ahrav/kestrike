#!/usr/bin/env bash
# Usage: TREE=CHECKOUT mkday.sh DAY
# Creates the directory DAY with the files of one GD-2 day on the stand-in: `operator.json`, `package.json`,
# `snapshot/`, `evidence/package.json`, `bin/aws` and `plane/`. The package is TREE's held fixture with its
# baseline window ending four seconds before W and its run window ending RUNLEN seconds after W. The operator
# file is TREE's fixture with the approval of that package's digest.
#   W        the second the run is planned to start (default: two seconds after the call)
#   RUNLEN   seconds from W to the run window's end (default 296)
#   OBS, EFFECT, DEADLINE, MAXAGE   the operator file's four bounds in seconds (defaults 5, 20, 60, 60)
#   REVISION the package's `revision`, where the row needs one
set -eu
day=$1
tree=${TREE:?}
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
W=${W:-$(($(date +%s) + 2))}
RUNLEN=${RUNLEN:-296}
OBS=${OBS:-5} EFFECT=${EFFECT:-20} DEADLINE=${DEADLINE:-60} MAXAGE=${MAXAGE:-60}
mkdir "$day"
mkdir "$day/bin" "$day/plane" "$day/snapshot" "$day/evidence"
cp "$here/aws" "$day/bin/aws"
chmod 755 "$day/bin/aws"
printf '%s\n' "$W" >"$day/W"
jq --argjson w "$W" --argjson runlen "$RUNLEN" --arg rev "${REVISION-}" '
  .baseline = {start: ($w - 104), end: ($w - 4)}
  | .run = {start: ($w - 4), end: ($w + $runlen)}
  | .clock = "POSIX seconds on the wall clock of the host that runs the stand-in"
  | .note = "a day on the stand-in: no run of a fleet made these files"
  | (if $rev != "" then .revision = $rev else . end)' "$tree/scripts/gameday-fixtures/held/package.json" >"$day/package.json"
cp "$day/package.json" "$day/evidence/package.json"
digest=$(sha256sum "$day/package.json" | cut -d' ' -f1)
jq --arg digest "$digest" --arg lapse "$(date -u -d "@$((W + 3600))" '+%Y-%m-%dT%H:%M:%SZ')" \
  --argjson obs "$OBS" --argjson effect "$EFFECT" --argjson deadline "$DEADLINE" --argjson maxage "$MAXAGE" '
  .approval.approver = "a stand-in row: no owner approved a run"
  | .approval.package_sha256 = $digest
  | .approval.not_after = $lapse
  | .snapshot_max_age_seconds = $maxage
  | .effect_timeout_seconds = $effect | .observe_seconds = $obs | .deadline_seconds = $deadline' \
  "$tree/scripts/host-stop-fixtures/operator.json" >"$day/operator.json"
jq -j .identity "$day/operator.json" >"$day/plane/identity"
jq -j .target.instance "$day/package.json" >"$day/plane/target"
: >"$day/plane/calls"
"$here/snap.sh" "$day" "$tree"
