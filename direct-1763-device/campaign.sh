#!/bin/bash
set -euo pipefail
umask 077
cd -- "$(dirname -- "$0")"
source ./run-common.sh
[[ $# == 1 && $1 == head-frozen-exclusive-host ]]
[[ $(cat -- "$EVIDENCE/smoke/complete") == 'seven runs verified' ]]
check_device
check_binaries
[[ $(cat -- "$EVIDENCE/cpu.txt") == "$CORE" ]]
mkdir -- "$EVIDENCE/blocks"
pin_head() {
    local ref=refs/heads/ksw/ksw-sd1/741-u1-account-scan
    git ls-remote --exit-code https://github.com/ahrav/kestrike.git "$ref"
}
pin_head > "$EVIDENCE/head-before.txt"
[[ $(cut -f1 "$EVIDENCE/head-before.txt") == a07ba799a8f085ce6c058aabf34011be665cbdad ]]
( set -o noclobber; python3 analyze.py schedule "$EVIDENCE" "$BDF" "$VOLUME" > "$EVIDENCE/schedule.tsv" )
sha256sum -- "$EVIDENCE/schedule.tsv" > "$EVIDENCE/schedule.sha256"
printf '%s\n' "$(date -u +%FT%TZ) head pin a07ba799a8f085ce6c058aabf34011be665cbdad frozen until last block; exclusive host" > "$EVIDENCE/start.txt"
while IFS=$'\t' read -r block phase index arm seed order; do
    printf 'block=%s phase=%s index=%s arm=%s order_seed=%s\n' "$block" "$phase" "$index" "$arm" "$seed"
    if ! bash ./run-block.sh "$block" "$arm" "$order"; then
        printf '%s\n' "invalid: stopped on block $block" > "$EVIDENCE/end.txt"
        exit 1
    fi
done < "$EVIDENCE/schedule.tsv"
check_device
check_binaries
sha256sum --strict -c "$EVIDENCE/schedule.sha256"
pin_head > "$EVIDENCE/head-after.txt"
cmp -- "$EVIDENCE/head-before.txt" "$EVIDENCE/head-after.txt"
printf 'complete %s\n' "$(date -u +%FT%TZ)" > "$EVIDENCE/end.txt"
