#!/bin/bash
: "${BDF:?}" "${VOLUME:?}" "${STATE:?}" "${EVIDENCE:?}" "${BIN_DIR:?}" "${CORE:?}"
: "${KESTRIKE_N_REG:?}" "${KESTRIKE_T_REPORT:?}" "${KESTRIKE_T_PA:?}" "${KESTRIKE_N_RETRY:?}"
: "${KESTRIKE_SERVING_WINDOW_US:?}" "${KESTRIKE_REPORT_PERIOD_US:?}" "${KESTRIKE_CLOCK_ERROR_US:?}"
[[ $STATE == /* && $EVIDENCE == /* && $BIN_DIR == /* && $CORE =~ ^[0-9]+$ ]]
export PYTHONDONTWRITEBYTECODE=1
export NO_IOMMU=${NO_IOMMU:-0}

settings() {
    printenv CORE NO_IOMMU KESTRIKE_N_REG KESTRIKE_T_REPORT KESTRIKE_T_PA KESTRIKE_N_RETRY \
        KESTRIKE_SERVING_WINDOW_US KESTRIKE_REPORT_PERIOD_US KESTRIKE_CLOCK_ERROR_US
}

check_device() {
    [[ $(cat -- "$EVIDENCE/no-iommu.txt") == "$NO_IOMMU" ]] || return 1
    if [[ -f $EVIDENCE/settings.txt ]]; then
        cmp -- "$EVIDENCE/settings.txt" <(settings) || return 1
    fi
    python3 guard.py live "$BDF" "$VOLUME" "$STATE" "$EVIDENCE"
}

check_binaries() {
    [[ $(wc -l < "$EVIDENCE/drivers.sha256") -eq 3 ]]
    for label in A B1 B2; do
        grep -Eq "^[0-9a-f]{64}  $label$" "$EVIDENCE/drivers.sha256"
    done
    (cd -- "$BIN_DIR" && sha256sum --strict -c "$EVIDENCE/drivers.sha256")
}

one_run() {
    local label=$1 arm=$2 rounds=$3 base=$4
    if ! check_device > "$base.guard" 2>&1; then
        printf '%s\n' 125 > "$base.exit"
        return 125
    fi
    local status=0
    taskset -c "$CORE" "$BIN_DIR/$label" "$STATE" "$BDF" "$VOLUME" "$label" "$arm" "$rounds" 937 "$CORE" 1 "$base.json" >"$base.out" 2>"$base.err" || status=$?
    printf '%s\n' "$status" > "$base.exit"
    ((status == 0)) || return "$status"
    python3 analyze.py check "$EVIDENCE" "$BDF" "$VOLUME" "$base.json" "$label" "$arm" "$rounds" "$CORE"
}
