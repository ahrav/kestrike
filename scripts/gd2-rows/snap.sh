#!/usr/bin/env bash
# Usage: snap.sh DAY TREE [CUT]
# Writes DAY/snapshot from TREE's fixture snapshot with each shard's `time` and each host's `report.time` set to
# CUT, a POSIX second that defaults to one second before the call.
set -eu
day=$1 tree=$2
cut=${3:-$(($(date +%s) - 1))}
jq -c --argjson cut "$cut" '.time = $cut' "$tree/scripts/host-stop-fixtures/snapshot/shards.jsonl" >"$day/snapshot/shards.jsonl"
jq -c --argjson cut "$cut" '.report.time = $cut' "$tree/scripts/host-stop-fixtures/snapshot/hosts.jsonl" >"$day/snapshot/hosts.jsonl"
