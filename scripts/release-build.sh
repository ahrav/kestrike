#!/usr/bin/env bash
# `bash scripts/release-build.sh WORDS...` runs `cargo build --locked --release WORDS...` in the
# checkout this file stands in, with the profile `crates/kestrike/profile/aarch64.profdata` as the
# compiler's `-Cprofile-use` on Linux on AArch64. It is the command of every release build that ships.
#
# Cargo joins the `rustflags` arrays of every `target.<cfg>` key that matches the target, so the flags
# of `.cargo/config.toml` stay in force beside the profile's, the path is one item whatever characters
# it holds, and a caller adds flags of its own with a `--config` word among WORDS.
#
# No build starts where the environment holds a name that replaces or adds to those flags
# (`RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`, `CARGO_BUILD_RUSTFLAGS`, `CARGO_TARGET_<TRIPLE>_RUSTFLAGS`),
# or a name that can change the crate hashes in the profile's names (`CARGO_PROFILE_RELEASE_*`,
# `CARGO_INCREMENTAL`, `CARGO_BUILD_INCREMENTAL`, `CARGO_BUILD_TARGET`), or where WORDS hold `--target`,
# which changes those hashes too. Each refusal is one line on standard error and exit status 2.
#
# The flags in force come from Cargo: an empty package in a scratch directory, built from the
# checkout's top with the same `--config` words, whose build script writes the flags Cargo hands it.
# A Cargo configuration file above the checkout or in `CARGO_HOME` that adds flags therefore shows in
# the one line on standard error, which names the profile by its SHA-256, or `none` on a host that is
# no Linux on AArch64, and every flag in force. Flags that lack the profile are refused. The build
# replaces the script, so the exit status is Cargo's.
#
# With `--instrumented` as its first word the script hands `-Cprofile-generate` in the profile's
# place, on every host and under the same refusals: the build a recording runs, and the build the tool
# `release-profile` reads a tree's function names from. Compiler flags leave the crate hashes as they
# are, so an instrumented build names its functions as the build that ships names them. The build
# scripts and procedural macros of such a build are instrumented too and each writes a profile where
# it ends, so the script gives the build `LLVM_PROFILE_FILE=/dev/null`.
set -euo pipefail

refuse() {
  printf 'release-build: %s\n' "$1" >&2
  exit 2
}

instrumented=
if [ "${1-}" = --instrumented ]; then
  instrumented=1
  shift
fi

top=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd -- "$top"

exported=$(compgen -e)
while IFS= read -r name; do
  case "$name" in
    RUSTFLAGS | CARGO_ENCODED_RUSTFLAGS | CARGO_BUILD_RUSTFLAGS | CARGO_TARGET_*_RUSTFLAGS)
      refuse "the environment sets $name, which replaces or adds to the flags this build takes" ;;
    CARGO_PROFILE_RELEASE_* | CARGO_INCREMENTAL | CARGO_BUILD_INCREMENTAL | CARGO_BUILD_TARGET)
      refuse "the environment sets $name, which can change the crate hashes the profile's names hold" ;;
  esac
done <<< "$exported"

configs=()
value=
for word in "$@"; do
  if [ -n "$value" ]; then
    configs+=(--config "$word")
    value=
    continue
  fi
  case "$word" in
    --config) value=1 ;;
    --config=*) configs+=("$word") ;;
    --target | --target=*)
      refuse "the words hold --target, which changes the crate hashes the profile's names hold" ;;
  esac
done

host=$(uname -sm)
profile="$top/crates/kestrike/profile/aarch64.profdata"
own=()
handed=
named="none (this host is $host, and the committed profile is of Linux aarch64)"
if [ -n "$instrumented" ]; then
  export LLVM_PROFILE_FILE=/dev/null
  handed=-Cprofile-generate
  own=(--config "target.'cfg(all())'.rustflags=['$handed']")
  named="none (an instrumented build, which records a profile)"
elif [ "$host" = "Linux aarch64" ]; then
  digest=$(sha256sum -- "$profile") || refuse "the profile $profile cannot be read"
  case "$profile" in
    *[[:cntrl:]]*) refuse "the checkout's path holds a control character, which no Cargo configuration value spells" ;;
  esac
  quoted=${profile//\\/\\\\}
  quoted=${quoted//\"/\\\"}
  handed="-Cprofile-use=$profile"
  own=(--config "target.'cfg(all(target_arch = \"aarch64\", target_os = \"linux\"))'.rustflags=[\"-Cprofile-use=$quoted\"]")
  named="sha256 ${digest%% *}"
fi

probe=$(mktemp -d)
trap 'rm -rf -- "$probe"' EXIT
mkdir -- "$probe/src"
: > "$probe/src/lib.rs"
printf '[package]\nname = "flags-in-force"\nversion = "0.0.0"\nedition = "2024"\n\n[workspace]\n' > "$probe/Cargo.toml"
cat > "$probe/build.rs" << 'EOF'
fn main() {
    let flags = std::env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    std::fs::write(std::env::var("RELEASE_BUILD_FLAGS").unwrap(), flags).unwrap();
}
EOF
RELEASE_BUILD_FLAGS="$probe/flags" cargo build --quiet --offline --manifest-path "$probe/Cargo.toml" \
  --target-dir "$probe/target" "${own[@]}" "${configs[@]}" >&2 \
  || refuse "Cargo did not build the package that reads the flags in force"
mapfile -d $'\037' -t flags < "$probe/flags"
rm -rf -- "$probe"
trap - EXIT

if [ -n "$handed" ]; then
  found=0
  for flag in "${flags[@]}"; do
    [ "$flag" != "$handed" ] || found=1
  done
  [ "$found" -eq 1 ] || refuse "Cargo hands the build no $handed; the flags in force are${flags[*]+ ${flags[*]}}"
fi
printf 'release-build: profile %s; flags in force:%s\n' "$named" "${flags[*]+$(printf ' %q' "${flags[@]}")}" >&2
exec cargo build --locked --release "${own[@]}" "$@"
