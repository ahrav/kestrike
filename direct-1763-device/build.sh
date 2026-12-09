#!/bin/bash
set -euo pipefail
if (($# != 4)); then echo 'usage: build.sh A|B1|B2 END_CHECKOUT NEW_BUILD_DIRECTORY BIN_DIRECTORY' >&2; exit 2; fi
label=$1
end=$(realpath -e -- "$2")
out=$(realpath -m -- "$3")
bins=$(realpath -e -- "$4")
here=$(cd -- "$(dirname -- "$0")" && pwd -P)
case $label in
    A) pin=a07ba799a8f085ce6c058aabf34011be665cbdad ;;
    B1|B2) pin=97c8191ea06bc71013813b380ebfa419a8cddcd9 ;;
    *) exit 2 ;;
esac
[[ $(git -C "$end" rev-parse HEAD) == "$pin" && -z $(git -C "$end" status --porcelain) ]]
if compgen -e | grep '^CARGO_PROFILE_' >&2; then echo 'unset release profile overrides' >&2; exit 2; fi
mkdir -- "$out"
cp -- "$end/Cargo.toml" "$out/Cargo.toml"
sed -i 's/^members = \["crates\/\*"\]$/members = ["crates\/*", "direct-1763-device"]/' "$out/Cargo.toml"
ln -s -- "$end/crates" "$out/crates"
ln -s -- "$end/.cargo" "$out/.cargo"
mkdir -- "$out/direct-1763-device"
cp -r -- "$here/Cargo.toml" "$here/src" "$out/direct-1763-device/"
python3 - "$end/Cargo.lock" "$here/Cargo.lock" "$out/Cargo.lock" <<'PY'
from pathlib import Path
import sys
base, driver, out = map(Path, sys.argv[1:])
entry = b'\n[[package]]\nname = "direct-1763-device"\nversion = "0.1.0"\ndependencies = [\n "kestrike",\n "libc",\n "serde_json",\n "sha2 0.10.9",\n]\n'
locked = driver.read_bytes()
if locked != base.read_bytes() + entry:
    raise SystemExit("driver lock must equal the pinned end's lock plus its package entry")
out.write_bytes(locked)
PY
sha256sum "$end/Cargo.lock" "$out/Cargo.lock" "$here/Cargo.toml" "$here/Cargo.lock" "$here"/src/*.rs > "$out/build-inputs.sha256"
(cd -- "$out" && cargo build --locked --release -p direct-1763-device)
git -C "$end" diff --exit-code -- Cargo.lock
[[ ! -e $bins/$label ]]
install -m 0555 -- "$out/target/release/direct-1763-device" "$bins/$label"
stat -c '%s %n' -- "$bins/$label"
sha256sum -- "$bins/$label"
