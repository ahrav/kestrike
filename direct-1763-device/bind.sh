#!/bin/bash
set -euo pipefail
umask 077
cd -- "$(dirname -- "$0")"
: "${BDF:?}" "${VOLUME:?}" "${CONTROLLER:?}" "${STATE:?}" "${EVIDENCE:?}" "${BIN_DIR:?}" "${B_CHECKOUT:?}" "${WC_MANIFEST:?}" "${EBS_TYPE:?}"
[[ $EBS_TYPE == io2 ]]
[[ ${1:-} == dedicated-disposable-ebs && $EUID == 0 ]]
shift
[[ $STATE == /* && $EVIDENCE == /* && $BIN_DIR == /* && $B_CHECKOUT == /* && $WC_MANIFEST == /* ]]
[[ $(realpath -e -- "$STATE") == "$STATE" && $(stat -c '%u:%a' -- "$STATE") == 0:700 ]]
[[ ! -e $STATE/mappings && ! -L $STATE/mappings ]]
[[ $(git -C "$B_CHECKOUT" rev-parse HEAD) == 97c8191ea06bc71013813b380ebfa419a8cddcd9 ]]
[[ -z $(git -C "$B_CHECKOUT" status --porcelain) ]]
mkdir -- "$EVIDENCE"
python3 -B guard.py before "$BDF" "$VOLUME" "$STATE" "$EVIDENCE" "$CONTROLLER" > "$EVIDENCE/before.json"
sha256sum -- "$WC_MANIFEST" "$BIN_DIR/kestrike-bind" > "$EVIDENCE/bind-inputs.sha256"
(date -u +%FT%TZ; hostname; uname -a; lscpu; grep -E '^Huge' /proc/meminfo; ulimit -l) > "$EVIDENCE/host.txt"
printf '%s\n' 'Operator confirmed exclusive administration and a dedicated disposable volume.' >> "$EVIDENCE/host.txt"
printf '%s\n' "$EBS_TYPE" > "$EVIDENCE/volume-type.txt"
options=()
for state_dir in "$@"; do
    [[ $state_dir == /* ]]
    options+=(--other-state-dir "$state_dir")
done
case ${NO_IOMMU:-0} in
    0) ;;
    1) options+=(--allow-no-iommu) ;;
    *) exit 2 ;;
esac
printf '%s\n' "${NO_IOMMU:-0}" > "$EVIDENCE/no-iommu.txt"
date -u +%FT%T.%NZ > "$EVIDENCE/holders-time.txt"
holders=0
sh "$B_CHECKOUT/scripts/bind-holders.sh" "$CONTROLLER" > "$EVIDENCE/holders.log" 2>&1 || holders=$?
printf '%s\n' "$holders" > "$EVIDENCE/holders-exit.txt"
[[ $holders == 0 && $(wc -l < "$EVIDENCE/holders.log") -eq 2 ]]
bound=0
"$BIN_DIR/kestrike-bind" --wc-manifest "$WC_MANIFEST" --volume "$VOLUME" --kind ebs --state-dir "$STATE" "${options[@]}" > "$EVIDENCE/bind.log" 2>&1 || bound=$?
printf '%s\n' "$bound" > "$EVIDENCE/bind-exit.txt"
[[ $bound == 0 ]]
grep -q "^bound " "$EVIDENCE/bind.log"
cp -- "$STATE/mappings" "$EVIDENCE/mappings"
python3 -B guard.py bound "$BDF" "$VOLUME" "$STATE" "$EVIDENCE" > "$EVIDENCE/binding.json"
sha256sum -- "$EVIDENCE/mappings" "$EVIDENCE/before.json" "$EVIDENCE/binding.json" \
    "$EVIDENCE/holders-time.txt" "$EVIDENCE/holders.log" "$EVIDENCE/holders-exit.txt" \
    "$EVIDENCE/bind.log" "$EVIDENCE/bind-exit.txt" "$EVIDENCE/host.txt" \
    "$EVIDENCE/volume-type.txt" "$EVIDENCE/no-iommu.txt" "$EVIDENCE/bind-inputs.sha256"
cat -- "$EVIDENCE/before.json" "$EVIDENCE/binding.json" "$EVIDENCE/mappings" "$EVIDENCE/bind.log"
