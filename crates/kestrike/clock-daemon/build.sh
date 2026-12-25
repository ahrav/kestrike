#!/bin/bash
# Usage: build.sh PATCH DIR. PATCH may be an absolute path or a path relative to the caller's working
# directory. The script exits if DIR already exists. Otherwise, it creates DIR, builds the patched
# clock daemon there and prints the executable's SHA-256 digest.
# The build uses rustup with Rust 1.99.0 and requires a linker for aarch64-unknown-linux-gnu and
# network access to github.com and the crates registry.
set -euo pipefail
patch=$(readlink -f "$1"); mkdir -- "$2"; cd "$2"; here=$PWD
commit=75b754b234c7001021300a3ee10876e98cdfbc71 tree=7184b75d617b3eedf9a40d804fe2a73bbaf0b25d
git init -q src && cd src && git fetch -q --depth 1 https://github.com/aws/clock-bound "$commit" && git checkout -q FETCH_HEAD
[ "$(git rev-parse HEAD^{tree})" = "$tree" ] || { echo "another source tree" >&2; exit 1; }
git apply "$patch"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" PATH="$HOME/.cargo/bin:$PATH"
export CARGO_HOME="$here/cargo" CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$here/target"
export RUSTFLAGS="--remap-path-prefix=$here/src=/clock-bound --remap-path-prefix=$here/cargo=/cargo"
cargo +1.99.0 build --locked --release --target aarch64-unknown-linux-gnu -p clock-bound-d --bin clockbound
sha256sum "$here/target/aarch64-unknown-linux-gnu/release/clockbound"
