#!/bin/bash
set -u
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
out=${PAIR_OUT:-}
name=${1:-}
[ -n "$out" ] && [ -n "$name" ] || { echo "usage: PAIR_OUT=<directory> build.sh NAME [CPUS]"; exit 2; }
cpus=${2:-}
mkdir -p "$out/bin" "$out/logs"
[ -x "$out/bin/chase" ] || rustc -O --edition 2021 "$here/chase.rs" -o "$out/bin/chase" || exit 3
[ -f "$out/bin/thp.so" ] || gcc -O2 -shared -fPIC -o "$out/bin/thp.so" "$here/thp.c" || exit 3
export CARGO_TARGET_DIR="$out/target"
export SPDK_PKG_CONFIG_PATH="${SPDK_PKG_CONFIG_PATH:-/usr/local/lib/pkgconfig}"
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
export CARGO_PROFILE_RELEASE_DEBUG=line-tables-only
export RUSTFLAGS="-C target-feature=+lse"
export KESTRIKE_MEASURE_INSTALL_RUN=shipped
export TARGET=lean_pair
cd "$root" || exit 2
pin=()
[ -n "$cpus" ] && pin=(taskset -c "$cpus")
"${pin[@]}" cargo rustc --locked -p kestrike --test "$TARGET" --release --message-format=json-render-diagnostics -- \
  -C link-arg="$here/fake/fakelib.o" -C link-arg="$here/fake/wrap.o" -C link-arg=-Wl,--wrap=spdk_vtophys \
  -C link-arg="$here/fake/ena35lib.o" -C link-arg="$here/fake/wrap35.o" \
  -C link-arg=-Wl,--wrap=memfd_create -C link-arg=-Wl,--wrap=mmap64 \
  2> "$out/logs/$name.stderr" | jq -r 'select(.executable != null and .target.name == env.TARGET) | .executable' > "$out/logs/$name.exe"
status=${PIPESTATUS[0]}
exe=$(tail -1 "$out/logs/$name.exe")
if [ "$status" = 0 ] && [ -n "$exe" ]; then
  cp "$exe" "$out/bin/$name"
  sha256sum "$out/bin/$name"
fi
echo "build $name status $status"
exit "$status"
