#!/usr/bin/env bash
# Usage: GD2_TREE=CHECKOUT GD2_WORK=DIR receipt.sh NAME
# Writes the inputs file of `readiness judge` for the day's judged record (the revision, a date and one
# `gamedays` entry of GD-2 with the record, its two digests, the seal's digest and the evidence directory),
# starts `bash scripts/tool.sh readiness judge` in GD2_TREE inside guard.sh, and prints the grade and reason of
# each item the receipt grades from GD-2's run record, with the class cell that cites it.
set -u
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
name=$1
day=$work/days/$name
jq -n --arg rev "$(git -C "$tree" rev-parse HEAD)" --arg date "$(date -u +%Y-%m-%d)" --arg rec "$day/record-1.json" \
  --arg ev "$day/evidence" --slurpfile r "$day/record-1.json" '
  {revision: $rev, date: $date, gamedays: [{id: "GD-2", package_sha256: $r[0].package_sha256,
    catalog_sha256: $r[0].catalog_sha256, record: $rec, seal_sha256: $r[0].seal.sha256, evidence: $ev}]}' \
  >"$day/readiness-inputs.json"
code=0
(cd "$tree" && "$here/guard.sh" bash scripts/tool.sh readiness judge --inputs "$day/readiness-inputs.json" \
  --output "$day/readiness-receipt.json") >"$day/out/readiness.out" 2>"$day/out/readiness.err" || code=$?
if [ -e "$day/readiness-receipt.json" ]; then
  printf '%s readiness judge: exit %s: %s; class cell %s\n' "$name" "$code" \
    "$(jq -r '[.items | to_entries[] | select(.value.source == "gameday:GD-2") | "\(.key) \(.value.grade) (\(.value.reason))"] | join("; ")' "$day/readiness-receipt.json")" \
    "$(jq -r '.classes["host-loss-multi-shard"].staging.grade' "$day/readiness-receipt.json")"
else
  printf '%s readiness judge: exit %s: %s\n' "$name" "$code" \
    "$(grep -v '^guard: network namespace' "$day/out/readiness.err" | paste -s -d' ')" | norm
fi
