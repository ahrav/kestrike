#!/bin/bash
set -euo pipefail
umask 077
cd -- "$(dirname -- "$0")"
source ./run-common.sh
check_device
check_binaries
[[ -s $EVIDENCE/issuer.log ]]
( set -o noclobber; printf '%s\n' "$CORE" > "$EVIDENCE/cpu.txt" )
( set -o noclobber; settings > "$EVIDENCE/settings.txt" )
mkdir -- "$EVIDENCE/smoke"
for label in A B1 B2; do
    for arm in unlogged log-open; do
        base=$EVIDENCE/smoke/$label-$arm
        one_run "$label" "$arm" 10 "$base"
        cat -- "$base.json"
    done
done
base=$EVIDENCE/smoke/B2-log-open
lifetime=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["lifetime"])' "$base.json")
[[ $lifetime == "$STATE"/direct-store/*-B2-log-open && $(realpath -e -- "$lifetime") == "$lifetime" ]]
sha256sum -- "$lifetime/shard-1" "$lifetime/page-1-0" "$lifetime/watermark" "$lifetime/format-id" > "$EVIDENCE/smoke/earlier.sha256"
one_run B2 log-open 10 "$base-restart"
sha256sum --strict -c "$EVIDENCE/smoke/earlier.sha256" > "$EVIDENCE/smoke/restart-lifetime.log"
python3 - "$base.json" "$base-restart.json" <<'PY'
from guard import load, require
from pathlib import Path
import sys
old, new = (load(Path(path)) for path in sys.argv[1:])
require(new['format_id'] != old['format_id'], 'restart reused the prior format ID')
require(new['session'] > old['session'], 'restart reused or regressed the tenure')
require(new['lifetime'] != old['lifetime'], 'restart reused the prior lifetime directory')
print('Restart: new format ID and increasing session; previous lifetime SHA-256 verified.')
PY
cat -- "$base-restart.json"
check_device
check_binaries
printf '%s\n' 'seven runs verified' > "$EVIDENCE/smoke/complete"
