#!/bin/bash
set -euo pipefail
umask 077
cd -- "$(dirname -- "$0")"
source ./run-common.sh
[[ $# == 3 && $1 =~ ^(0[1-9]|1[0-4])$ && $2 =~ ^(unlogged|log-open)$ ]]
block=$1 arm=$2 order=$3
read -r -a labels <<< "$order"
[[ ${#labels[@]} == 24 ]]
for label in "${labels[@]}"; do [[ $label == A || $label == B1 || $label == B2 ]]; done
python3 analyze.py block "$EVIDENCE" "$BDF" "$VOLUME" "$block" "$arm" "$order"
check_device
check_binaries
for attempt in 1 2; do
    dir=$EVIDENCE/blocks/$block-$arm-$attempt
    mkdir -- "$dir"
    printf 'block=%s arm=%s order=%s\n' "$block" "$arm" "$order" > "$dir/block.log"
    ready=0
    for ((seconds=0; seconds<=900; seconds+=5)); do
        read -r load _ < /proc/loadavg
        if awk -v l="$load" 'BEGIN { exit !(l ~ /^[0-9]+\.[0-9]+$/ && l <= 1.00) }'; then
            ready=1
            break
        fi
        if ((seconds < 900)); then sleep 5; fi
    done
    if ((ready == 0)); then
        printf 'load stayed above 1.00 for 900 s: %s\n' "$load" >> "$dir/block.log"
    else
        printf 'start=%s load1=%s waited_s=%s\n' "$(date -u +%FT%TZ)" "$load" "$seconds" >> "$dir/block.log"
        pos=0 status=0
        for label in "${labels[@]}"; do
            pos=$((pos+1))
            printf -v slot '%02d' "$pos"
            printf 'slot=%s label=%s start=%s\n' "$slot" "$label" "$(date -u +%FT%TZ)" >> "$dir/block.log"
            if one_run "$label" "$arm" 1200 "$dir/$slot-$label" >> "$dir/block.log" 2>&1; then
                printf 'slot=%s end=%s\n' "$slot" "$(date -u +%FT%TZ)" >> "$dir/block.log"
            else
                status=$?
                printf 'slot=%s status=%s end=%s\n' "$slot" "$status" "$(date -u +%FT%TZ)" >> "$dir/block.log"
            fi
        done
        if ((status == 0)) && check_device && check_binaries; then
            printf '%s\n' success > "$dir/status"
            exit 0
        fi
    fi
    printf '%s\n' failed > "$dir/status"
done
echo "block $block $arm failed twice" >&2
exit 1
