#!/usr/bin/env bash
# Rebuilds the pinned, patched GenMC checker and records its identity.
#
# Usage: verification/genmc/provision.sh PREFIX
#
# Runner provisioning supplies LLVM and clang 22.1.8 and GCC 14. This recipe
# never installs system packages or Rust toolchains. The lane builds the
# checker under its unprivileged UID, within its 40-minute deadline and shared
# resource limits. Every recipe or patch change selects a fresh cache entry.
# The identity binds the upstream commit, patches, recipe, checker, loaded
# libLLVM, rustc and shipped genmc-std to the versions used for qualification.
set -Eeuo pipefail

GENMC_REPOSITORY=https://github.com/MPI-SWS/genmc
GENMC_COMMIT=9f6c4c0772d0c42b325681581acc6a0f3eb9b5f7
LLVM_VERSION=22.1.8
: "${NIGHTLY:?the pinned nightly toolchain}"

prefix=${1:?usage: provision.sh PREFIX}
recipe=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$prefix"
prefix=$(cd "$prefix" && pwd)

llvm_config=$(command -v llvm-config-22)
clang=$(command -v clang-22)
cc=$(command -v gcc-14)
cxx=$(command -v g++-14)
[ "$("$llvm_config" --version)" = "$LLVM_VERSION" ]
[ "$("$clang" -dumpversion)" = "$LLVM_VERSION" ]
[ "$("$cc" -dumpversion)" = 14 ]
[ "$("$cxx" -dumpversion)" = 14 ]
llvm_cmake=$("$llvm_config" --cmakedir)

toolchain=$(rustc "+$NIGHTLY" --print sysroot)

rm -rf "$prefix/src" "$prefix/build"
git init -q "$prefix/src"
git -C "$prefix/src" fetch -q --depth 1 "$GENMC_REPOSITORY" "$GENMC_COMMIT"
git -C "$prefix/src" checkout -q FETCH_HEAD
[ "$(git -C "$prefix/src" rev-parse HEAD)" = "$GENMC_COMMIT" ]
for patch in "$recipe"/patches/*.patch; do
  git -C "$prefix/src" apply "$patch"
done

# CMake seeds its compiler and linker flags from CFLAGS, CXXFLAGS, LDFLAGS and
# a CMAKE_TOOLCHAIN_FILE in the environment at the first configure; the
# explicit empty flags and the cleared variables leave the build type's own.
env -u CFLAGS -u CXXFLAGS -u CPPFLAGS -u LDFLAGS -u CMAKE_TOOLCHAIN_FILE \
  cmake -S "$prefix/src" -B "$prefix/build" -DCMAKE_BUILD_TYPE=RelWithDebInfo \
  -DCMAKE_C_COMPILER="$cc" -DCMAKE_CXX_COMPILER="$cxx" \
  -DCMAKE_C_FLAGS= -DCMAKE_CXX_FLAGS= -DCMAKE_EXE_LINKER_FLAGS= -DCMAKE_SHARED_LINKER_FLAGS= -DCMAKE_MODULE_LINKER_FLAGS= \
  -DCMAKE_PREFIX_PATH="$llvm_cmake;$toolchain/bin" \
  -DCLANGPATH="$clang" -DENABLE_RUST=ON > "$prefix/cmake.log"
cmake --build "$prefix/build" --parallel 2 > "$prefix/build.log"

bash "$recipe/../../scripts/tool.sh" genmc-record "$prefix" "$recipe" "$GENMC_COMMIT" "$toolchain" "$NIGHTLY" \
  "$llvm_config" "$clang" "$cxx"
