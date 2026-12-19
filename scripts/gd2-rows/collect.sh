#!/usr/bin/env bash
# Usage: collect.sh DAY TREE
# Writes TREE's held fixture collections and `coverage.json` into DAY/evidence with each time moved by W - 104,
# so that the fixture's second 104 is the second the day's run was planned to start.
set -eu
day=$1 tree=$2
held=$tree/scripts/gameday-fixtures/held
off=$(($(cat "$day/W") - 104))
moved='walk(if type == "object" then with_entries(if (.key == "time" or .key == "from" or .key == "to") and (.value | type) == "number" then .value += $off else . end) else . end)'
mkdir -p "$day/evidence/records"
for f in records/receipts.jsonl records/s1.jsonl records/s2.jsonl records/s3.jsonl records/s4.jsonl records/s5.jsonl \
  activations.jsonl witness.jsonl origin.jsonl provider.jsonl blockers.jsonl; do
  jq -c --argjson off "$off" "$moved" "$held/$f" >"$day/evidence/$f"
done
jq --argjson off "$off" "$moved" "$held/coverage.json" >"$day/evidence/coverage.json"
