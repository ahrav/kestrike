#!/usr/bin/env bash
# The controlled native build of the pinned SPDK release with its bundled DPDK,
# and the sole writer of an install record's lineage.
#
# Usage:
#   crates/spdk-sys/native/install.sh build PREFIX [CONFIGURE_OPTION...]
#   crates/spdk-sys/native/install.sh record PREFIX
#   crates/spdk-sys/native/install.sh measure LIBDIR INCLUDEDIR DIR
#   crates/spdk-sys/native/install.sh normalize LINE...
#
# PREFIX, LIBDIR, INCLUDEDIR and DIR are absolute paths: the script runs from
# crates/spdk-sys, where it reads native/patches and src/generated/installs.
# `build` measures and records PREFIX, so a `--prefix` or `--libdir` among the
# CONFIGURE_OPTIONs is refused, and PREFIX starts absent or empty, so the
# measurement covers this build's archives alone.
# `build` validates PREFIX before cloning: the tool `native-install` holds the
# rule, which docs/agents/tools.md states under "The tool native-install".
# The rule applies to PREFIX alone: every other CONFIGURE_OPTION reaches `configure` as the caller wrote it.
# `build` configures, installs, measures and records under PREFIX as spelled
# where each of its components is a plain name, and under its resolved path
# where the spelling holds an empty component, `.` or `..`.
# The installed headers embed the prefix spelling passed to configure, so that spelling affects the recorded
# header digest.
# `build` and `record` start the tool through scripts/tool.sh, so each needs
# rustup and the pinned stable toolchain, with which the launcher builds the
# tool under target/tools as the user who runs the script.
#
# `build` requires a PREFIX that its user owns and runs every step as that user.
# To create PREFIX under a root-owned directory, run `mkdir -m 0755 -- PREFIX` and then
# `chown -h -- <user> PREFIX` as root before running `build`.
# `mkdir` fails on a name that stands, and `chown -h` changes the owner of the name itself.
# The checks assume that processes running as the build user preserve the checked state between
# system calls.
# To prevent a job account from modifying PREFIX, the operator makes PREFIX read-only for that
# account after `build` exits 0.
#
# `build` clones SPDK_URL (default https://github.com/spdk/spdk) into a fresh
# tree and checks out SPDK_COMMIT with its dpdk submodule at DPDK_COMMIT and
# its isa-l and isa-l-crypto submodules. It copies native/patches/*.patch into
# that tree, hashes the copy and applies it in name order to the tree's files.
# Each index stays as the checkout made it: a patch names a file by its path
# from the SPDK root, and the SPDK index records `dpdk` as a gitlink
# (`dpdk/drivers/net/ena/ena_ethdev.c` is a file of that submodule). `build`
# then configures with the options
# crates/spdk-sys/src/lib.rs names, `--prefix=PREFIX` and each
# CONFIGURE_OPTION (`--target-arch=x86-64-v2`, `--enable-asan`), builds with
# the DPDK driver set and installs with `setup_cmd=true`: the install step of
# the pinned SPDK's python/Makefile runs `$(setup_cmd)`. The install's
# metadata names the tree it was built in, a directory `mktemp -d` makes
# under TMPDIR, among SPDK's libraries, and the crate's build reads that
# answer in the reader's form (crates/kestrike-tools/src/tools/native_install/reader.rs): build under a TMPDIR of plain ASCII
# that holds no space and none of the characters crates/spdk-sys/src/lib.rs
# lists for a prefix. `build` itself ends ahead of its clone where that
# directory's path, as spelled or as resolved, holds a byte outside LISTED,
# bytes that lie inside that form.
# `build` records its build inputs in
# PREFIX/share/spdk-sys/build-inputs.txt, whose lines "The tool native-install"
# of docs/agents/tools.md lists, writes
# PREFIX/share/spdk-sys/build.txt (the `Source` line of the checked-out
# commits and the measurement `measure` takes of the fresh install), and runs
# `record`.
#
# `build` reads the build host's Arm implementer and part from cpu0's
# MIDR_EL1 through the tool `native-install`. For Neoverse V3 (Graviton5,
# implementer 0x41, part 0xd84), `build` appends `-Dplatform=v2` to
# DPDKBUILD_FLAGS. `v2` is the DPDK platform of Neoverse V2 (part 0xd4f), so
# the install's flags name `-mcpu=neoverse-v2` and the install selects the
# record <target>-neoverse-v2. If the MIDR_EL1 path is missing on x86-64 or
# on an Arm host, `build` passes MAKE_VARIABLES as pinned. A failed read, or a
# text other than `0x` and 1 to 16 hexadecimal digits, stops `build` before
# cloning.
#
# Ahead of the clone `build` reads the version of the compiler, of each
# program of HOST_PROGRAMS and, on x86-64, of each of HOST_PROGRAMS_X86_64.
# A version read that fails or prints an empty first line stops `build` with
# a line that names the program. There `build` also tells, by rows M1 and M2
# of the table below and with no Python started, whether the host holds the
# module `elftools` where a Python reads it, and stops with a line that
# names the module where a means answers and none tells it present. There
# `build` also asks the host, by rows H1 to H3, for the development files
# that DPDK's configuration looks up and the host of each install record
# holds, and stops with a line that names each probe that failed, with what
# its program printed.
#
# `build` runs `configure`, `make` and `make install` as one job in a process
# group of its own and records the group's id. On HUP, INT or TERM, `build`
# sends TERM and CONT to that group, then sleeps for 0.1 seconds after each
# successful probe, up to 50 times, sends KILL to a group that still holds a
# process, waits for the job, removes its scratch tree and exits with 128
# plus the signal's number. A signal that arrives
# during another step takes effect when that step ends. The removal of the
# scratch tree, and of the scratch directory of `record`, runs with HUP, INT
# and TERM ignored. The copy into PREFIX ignores HUP, INT and TERM so those
# signals cannot leave a partial copy.
#
# `record` rewrites the lineage of the install record the install selects,
# src/generated/installs/<target>-<core>[-asan], whose target line must equal
# the install's with the include root normalized and whose `Header digest`
# must equal the install's headers' (native/header-digest.sh), taken with the
# install's prefix replaced by the record's. The lineage is build.txt's
# `Source` line and the `Patches` line of the install's measurement, and that
# measurement must equal the one build.txt holds. `record` asks `pkg-config`
# nothing itself: the word `answer` of the tool `native-install` starts each
# query over the install's metadata and prints the words of its answer one a
# line, as the crate's build takes them (the reader of that word), and `record`
# stops with the word's exit code at a query that failed and at an answer
# outside the reader's table. The install's prefix is the `prefix` variable
# of its libdpdk metadata, and the record's is its include root without the
# final `/include`; where the install's include root is another path than its
# prefix and `/include`, or the record's does not end in `/include`, the
# digest is taken of the raw bytes. The word `digest-prefixes` of the tool
# `native-install` holds that rule: `record` starts it through
# scripts/tool.sh behind its checks of the install's flags and target line,
# and stops at a nonzero exit with that exit code. regenerate.sh rewrites a
# record without its lineage, so run it before `record` when the headers
# change; `record` refuses a record whose header digest is other than the
# install's. That refusal names the record and both digests, sends the
# builder to what DPDK's configuration found on the build host and to the
# install's rte_build_config.h, and gives the two routes on: a build on a
# host with the development files of the record's host, into a new, empty
# prefix and with the options of the install's own build, since a build
# named bare gives a native install of no sanitizer, and a regeneration in a
# private checkout, with `record` behind it where that checkout holds the
# pins, the patch set and the build inputs the install's build recorded.
# Where no record names the install's target and core, or the record of the
# core holds other flags, `record` names the regeneration with the variable
# that points it at this install, and on x86-64, for an install of another
# core than the portable one, the portable build as well
# (`--target-arch=x86-64-v2`), whose install selects a shipped record where
# its flags are that record's. On AArch64 each refusal goes by the machine
# the install's rte_build_config.h defines, which the crate's CPU guard
# reads: for a machine the guard holds no rule for it names that machine and
# no route. Each refusal states what `record` read and names a route with
# its condition. For a `-march=native` install the
# refusal by the header digest names the portable build too, since such an
# install's headers hold what its build host's compiler and configuration
# gave. An install without
# build.txt carries no controlled build, and
# `record` refuses it, as it refuses a build.txt that resolves, through a
# link, outside the resolved PREFIX and one of more than 1 MiB, the bound
# under which the crate's build reads that record.
# `build.txt` must contain the exact line `Source: SPDK $SPDK_COMMIT DPDK $DPDK_COMMIT` with both pins expanded.
#
# `measure` writes DIR/native-archives.txt, the `sha256sum` listing of
# LIBDIR's libspdk_*.a and librte_*.a in the C locale, and
# DIR/native-configure.txt, the `SPDK_CONFIG_` and `RTE_MACHINE` defines of
# INCLUDEDIR, and prints the measurement: `Patches` (the digest of the
# repository's native/patches set, the one line of the measurement that a
# record's lineage holds), `Build inputs` (the sha256 of the install's
# build-inputs.txt, `unrecorded` without one, or `stale` when it lacks a
# configure option or make variable this script names; `build_inputs` also
# accepts the DPDKBUILD_FLAGS line with ` -Dplatform=v2` appended), `Compilers` (the
# `.comment` entries of every static archive in LIBDIR), `Configure` (the
# configure text's sha256) and one `Archive` line per static archive in
# LIBDIR. It also writes DIR/native-archive-rows.txt, the `Archive` lines in
# output order with one line feed after each line. The SHA-256 of that file
# is the `archives_sha256` of an artifact reference (docs/agents/ci.md, the
# QEMU lane).
#
# `normalize` prints each target LINE with its first `-I` token other than
# `-Inative` replaced by `-I<includedir>`, one per line.
# crates/spdk-sys/native/select.rs uses this normalized form to select a
# record; `record` and the lanes use it to compare target lines.
#
# Of the inputs this script reads and does not write, four take a form the
# script must hold them to: what a start-up file left in its shell, the
# entries of native/patches, where the build host holds a Python module, and
# the development files the build host holds for DPDK's lookups.
# This table states the one form of each that the script accepts and what it
# does with every other form.
#
# A noninteractive Bash runs the file BASH_ENV names in the script's own
# shell, ahead of the script's first command. Of what that file can leave:
#
#   S1  A value, an attribute or a reference on a name this script assigns
#       by that name as a variable of the whole shell, outside a function
#       or in one without `local` (`declare -i`, `-l`, `-u`, `-n`, `-A`,
#       `-r`). The script accepts none: its first command behind `set`
#       unsets each such name with `unset -n` and `unset -v`, so each starts
#       as a plain variable, and the script ends there with a line that
#       names a name that does not unset, as a read-only one.
#   S2  CDPATH, GLOBIGNORE, GLOBSORT. Any value: the script unsets each
#       ahead of its first `cd` and its first glob, and ends with a line
#       that names one that does not unset.
#   S3  The option `nocasematch`. On or off: the script turns it off ahead
#       of its first match.
#   S4  Another checkout at the path the script was started by, with the
#       started one renamed. The script enters the crate's directory by a
#       physical `cd` on the path it was started by and takes the crate's
#       path, and the directory a relative TMPDIR, RUSTUP_HOME or CARGO_HOME
#       stands in, from its process, so a script started by a relative path
#       reads and writes the checkout it was started in.
#   S5  BASH_ENV itself, which stays set. Each start of the tool
#       `native-install` runs without it.
#   S6  IFS. Any value: `record` and `normalize` join the words of a
#       target line and part a line into words under a local IFS of a
#       space, a tab and a line feed, so the join is by single spaces, as
#       the crate's build joins an install's flags (select.rs, flags_line),
#       and the parting at blanks.
#   S7  Everything else: a function or an alias under a name the script
#       calls, a trap, another option, another variable of the shell, a name
#       a function declares `local` under the option `localvar_inherit`, and
#       an attribute on a name of the caller's that the script reads or
#       exports, as TMPDIR, RUSTUP_HOME and CARGO_HOME, and as CC, which the
#       job of `build` exports in its own subshell. The script checks none
#       of it and, beyond the options it sets by `set` and `shopt`, the mask
#       of `build` and the traps of its stop, resets none of it. The file is
#       its caller's own text and runs as the caller does: what it changes
#       is the caller's to answer for, as a program ahead on PATH is.
#
# Of the entries of native/patches, which `measure` and `build` read through
# the words `patches` and `apply` of the tool `native-install`:
#
#   P1  A name that opens with a dot or does not end in `.patch` is no patch
#       of the set and is passed over, whatever its kind and its bytes.
#   P2  A regular file, reached through any links, is a patch: hashed, and
#       by `build` copied and applied, in the byte order of the names. One
#       that cannot be opened or read is refused by its name.
#   P3  An entry of another kind (a FIFO, a directory, a device, a link to
#       one of them or to no entry) is refused by its name ahead of any read
#       of its bytes: the tool opens it without waiting for a writer and
#       reads the kind from the descriptor it holds.
#   P4  A name that P1 keeps and that is not UTF-8 or holds a carriage
#       return is refused by that name, and a directory that cannot be
#       listed by its path.
#
# Of the build host, ahead of the clone: the module `elftools` of the package
# pyelftools, which DPDK's build imports for its driver information files.
# `configure` and `make` start under the fixed list of variables, so the
# build's Python finds the module only where it reads with no variable set.
#
#   M1  A file test. `elftools/__init__.py` stands in a directory
#       `<root>/*/site-packages` or `<root>/*/dist-packages`, where <root>
#       is `.local/lib` of HOME or one of MODULE_ROOTS: the per-user
#       directory, the system's directories of a Python's packages, and the
#       environment into which `scripts/pkgdep.sh` of the pinned SPDK
#       installs the module on a host whose system Python takes no package
#       from `pip`.
#   M2  A package query, started as `configure` is. `rpm -q` or
#       `dpkg-query -W` answers that MODULE_PACKAGE is installed.
#
#   Either means tells the module present, and the build goes on. Where a
#   means answers and neither tells it present, `build` exits 1 with one
#   line that names the module, its package and the directories of M1. M1
#   answers where such a directory stands, and a query where its program
#   starts. Where no means answers, the build goes on. The means read the
#   host and ask no Python: a module that only a path file (`.pth`) adds, or
#   one under the prefix of a Python that stands elsewhere, is told as
#   absent, and the line names where a host may hold it; a module that
#   stands for another Python than the build starts is told as present, and
#   the build then ends inside DPDK as it did.
#
# Of the build host, ahead of the clone as well: the development files that
# the configuration of the pinned DPDK looks up (config/meson.build and
# lib/vhost/meson.build at DPDK_COMMIT) and that the host of each install
# record of this repository holds. For each one it finds, the configuration
# writes a line into rte_build_config.h, a header the records' digests cover,
# so a build on a host that lacks one would end at `record`, behind the whole
# build, on other headers than a shipped record holds. The pinned build
# needs libnuma with numaif.h: DPDK's configuration stops with an error
# where it is set for more than one NUMA node and finds no libnuma. By the
# pinned sources it ends at status 0 on a host without execinfo.h, without
# linux/userfaultfd.h or without OpenSSL's pkg-config metadata, so for those
# three the refusal is a rule of this script: it holds a build to what the
# shipped records' hosts hold, and it closes one route, to build on a host
# without one of those three and then regenerate a local record from that
# install in a private checkout. Such a host installs the development files
# first.
#
#   H1  A header of HOST_HEADERS. The compiler preprocesses the presence test
#       of Meson's `cc.has_header`, `__has_include("NAME")`, or includes
#       <NAME> where it defines no such operator: numaif.h (RTE_HAS_LIBNUMA,
#       with the library of H2), execinfo.h (RTE_BACKTRACE) and
#       linux/userfaultfd.h (RTE_LIBRTE_VHOST_POSTCOPY).
#   H2  A library of HOST_LIBRARIES. The compiler links a program of no
#       statement with `-lNAME`, as `cc.find_library` does: numa
#       (RTE_HAS_LIBNUMA, and through it RTE_EAL_NUMA_AWARE_HUGEPAGES and
#       RTE_LIBRTE_VHOST_NUMA).
#   H3  A package of HOST_PACKAGES. `pkg-config --exists NAME`: openssl
#       (RTE_HAS_OPENSSL).
#
#   The word `lookups` of the tool runs the probes, each started as
#   `configure` is, under the fixed list of variables, with the words of CC
#   and no word of CFLAGS or LDFLAGS: SPDK starts DPDK's configuration with
#   CC and with compile and link arguments of its own, so that configuration
#   reads neither variable. `build` starts the word from a directory of its
#   scratch tree, where a probe's compiler writes each output it names by a
#   relative path. Each probe runs under the word's limit, and one that runs
#   past it is ended and leaves the probes as not run. Where a probe fails,
#   `build` exits 1 with one line that names each failed probe with what its
#   program printed: a failed probe is not yet a file the host lacks, as
#   where the compiler could not write its output, and that text tells.
#   The five libraries the configuration also looks up and no build needs
#   (libfdt, libarchive, libbsd, jansson, libpcap) are held to "not found"
#   on every host by a patch of native/patches, so `build` probes none of
#   them.
set -euo pipefail
# Row S1. `plain` holds each name in a positional parameter, which carries no attribute: `unset -n` clears a
# reference itself, and `unset -v` a variable with its value and its attributes.
plain() {
  while [ $# -gt 0 ]; do
    { unset -n "$1" && unset -v "$1"; } 2>/dev/null \
      || { echo "install.sh: the name $1 does not unset, so the script cannot hold it as a plain variable" >&2; exit 1; }
    shift
  done
}
plain variable line CRATE SPDK_COMMIT DPDK_COMMIT NEOVERSE_V3 NEOVERSE_V3_PLATFORM LISTED TREE_NAME RECORD_BYTES_MAX \
  CONFIGURE MAKE_VARIABLES MIDR_EL1 HOST_PROGRAMS HOST_PROGRAMS_X86_64 MODULE MODULE_PACKAGE MODULE_ROOTS \
  HOST_HEADERS HOST_LIBRARIES HOST_PACKAGES TOOL lock group stopped starting earlier tree work probes
# A shell that inherits BASHOPTS can start with `nocasematch` on, and each `[[ ]]` match below would then be blind
# to case where select.rs compares bytes: `normalize` would take the `-include` of a target line for an include
# root. With the option off, every match of this script reads the bytes it names.
shopt -u nocasematch
# For a relative `cd` operand whose first component is neither `.` nor `..`, CDPATH can direct Bash to another
# checkout, and Bash prints the directory it takes there.
unset CDPATH || { echo "install.sh: CDPATH does not unset, so a relative cd can leave this checkout" >&2; exit 1; }
unset GLOBIGNORE || { echo "install.sh: GLOBIGNORE does not unset, so a glob can drop an entry" >&2; exit 1; }
# In Bash 5.3 and later, `GLOBSORT` controls glob ordering. The caller's `BASH_ENV` can set `GLOBSORT`.
unset GLOBSORT || { echo "install.sh: GLOBSORT does not unset, so a glob can leave the order of the names" >&2; exit 1; }
# Row S4. A relative TMPDIR, RUSTUP_HOME or CARGO_HOME resolves against the caller's working directory, which the
# script leaves before it starts the launcher and `mktemp`. Bash keeps the path of that directory as it read it at
# its start, the text PWD shows, and that path names another checkout once the started one was renamed: the
# program `pwd` reads the directory the process stands in. A plain assignment ends the script where `pwd` fails,
# which an `export` of the same words passes over.
for variable in TMPDIR RUSTUP_HOME CARGO_HOME; do
  [[ ${!variable:-/} == /* ]] || { variable+="=$(env pwd -P)/${!variable}"; export "$variable"; }
done
unset variable
# Bash forms a logical `cd` from that kept path as well. A physical `cd` hands the relative operand to the kernel,
# which resolves it from the directory the process stands in. The builtin `pwd -P` still prints the kept path, so
# the program `pwd` reads the crate's path from the process.
cd -P -- "$(dirname -- "$0")/.."
CRATE=$(env pwd -P)

SPDK_COMMIT=44b23be7c35469bc0aba4b942c08c935125e2315
DPDK_COMMIT=cf36799c473a686fa14fde9af97f917a2125d3d5
# config/arm/meson.build at DPDK_COMMIT defines the platform `v2`. NEOVERSE_V3 holds the implementer and part of
# Neoverse V3 in the output format of `native-install arm-part`.
NEOVERSE_V3="0x41 0xd84"
NEOVERSE_V3_PLATFORM=-Dplatform=v2
# LISTED holds the bytes of `LISTED` in crates/kestrike-tools/src/tools/native_install/prefix.rs.
LISTED=ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789/._+-
# TREE_NAME gives the build tree's paths in an archive one name across builds.
TREE_NAME=/spdk-sys-build
# The most bytes of an install's build record that `record` reads, 1 MiB: `RECORD_BYTES_MAX` of native/select.rs,
# under which the crate's build reads the same record.
RECORD_BYTES_MAX=1048576
CONFIGURE=(--without-shared --disable-tests --disable-unit-tests --disable-examples --disable-apps
  --without-crypto --without-fuse --without-uring --without-rdma --without-vhost --without-virtio
  --without-vfio-user --without-idxd --without-iscsi-initiator --without-xnvme --without-nvme-cuse
  --without-ocf --without-fio --without-usdt --without-avahi --without-golang --without-sma --without-daos
  --without-rbd --without-ublk --without-aio-fsdev --without-fc --without-vtune)
MAKE_VARIABLES=(DPDKBUILD_FLAGS=-Denable_driver_sdk=true
  "DPDK_DRIVERS=bus bus/pci bus/vdev mempool/ring net/ena power/acpi power/amd_pstate power/cppc power/intel_pstate power/intel_uncore power/kvm_vm")
MIDR_EL1=/sys/devices/system/cpu/cpu0/regs/identification/midr_el1
HOST_PROGRAMS=(meson ninja autoreconf)
HOST_PROGRAMS_X86_64=(nasm)
# Rows M1 and M2. The module DPDK's build imports, the package that holds it under `rpm` and under `dpkg`, and the
# directories below which a Python keeps its packages: the system's, and the environment of the pinned SPDK's
# `scripts/pkgdep.sh`.
MODULE=elftools
MODULE_PACKAGE=python3-pyelftools
MODULE_ROOTS=(/usr/lib /usr/lib64 /usr/local/lib /usr/local/lib64 /var/spdk/dependencies/pip/lib)
# Rows H1 to H3. The lookups of the pinned DPDK's configuration that the host of each install record answers with
# "found": the headers its compiler finds, the library it links and the package `pkg-config` knows.
HOST_HEADERS=(numaif.h execinfo.h linux/userfaultfd.h)
HOST_LIBRARIES=(numa)
HOST_PACKAGES=(openssl)
# Noninteractive Bash sources the file named by BASH_ENV before running scripts/tool.sh. Callers capture the
# sourced file's stdout along with the tool's stdout.
TOOL=(command env -u BASH_ENV bash "$CRATE/../../scripts/tool.sh" native-install)

die() {
  echo "install.sh: $*" >&2
  exit 1
}

# The script runs from crates/spdk-sys, so a relative path argument would resolve against that directory.
absolute() {
  local path
  for path; do
    [[ $path == /* ]] || die "$path is relative; name an absolute path"
  done
}

# `build_inputs INSTALL` reads INSTALL/share/spdk-sys/build-inputs.txt. It prints `unrecorded` where the listing
# of INSTALL, of `share` or of `share/spdk-sys` holds no entry of the next name. It fails where one of those
# listings fails, where `share` or `share/spdk-sys` resolves to other than a directory, and where
# `build-inputs.txt` resolves to other than a regular file.
build_inputs() {
  local inputs=$1 name kind option text sum
  for name in share spdk-sys build-inputs.txt; do
    kind=$(find "$inputs/" -maxdepth 1 -name "$name" -printf %Y) || return
    [ -n "$kind" ] || { echo unrecorded; return; }
    inputs+=/$name
    [ "$kind" = d ] || break
  done
  [ "$name" = build-inputs.txt ] && [ "$kind" = f ] || return 1
  # Line checks map NUL to SOH to keep NUL-containing lines distinct from valid options. The digest covers the
  # original bytes.
  text=$'\n'$(tr '\0' '\1' < "$inputs")$'\n' || return
  for option in "${CONFIGURE[@]/#/configure }" "${MAKE_VARIABLES[@]/#/make }"; do
    [[ $text != *$'\n'"$option"$'\n'* ]] || continue
    [[ $option == "make DPDKBUILD_FLAGS="* && $text == *$'\n'"$option $NEOVERSE_V3_PLATFORM"$'\n'* ]] \
      || { echo stale; return; }
  done
  sum=$(sha256sum < "$inputs") || return
  echo "${sum:0:64}"
}

measure() (
  local libdir=$1 includedir=$2 dir=$3 patchset inputs configure archives compilers rows staged
  { grep '^#define SPDK_CONFIG_' "$includedir/spdk/config.h" \
      && grep '^#define RTE_MACHINE ' "$includedir/rte_build_config.h"; } \
    > "$dir/native-configure.txt" || die "the install records no configure settings"
  patchset=$("${TOOL[@]}" patches "$CRATE/native") || die "reading the patch set under $CRATE/native/patches failed"
  inputs=$(build_inputs "$libdir/..") \
    || die "reading $libdir/../share/spdk-sys/build-inputs.txt failed"
  configure=$(sha256sum < "$dir/native-configure.txt") || die "reading $dir/native-configure.txt failed"
  configure=${configure:0:64}
  archives=$("${TOOL[@]}" archives "$libdir") || exit
  { grep -E '^\\?[0-9a-f]{64}  libspdk_' <<<"$archives" && grep -E '^\\?[0-9a-f]{64}  librte_' <<<"$archives"; } \
    > "$dir/native-archives.txt" || die "hashing the archives in $libdir"
  compilers=$( (cd -P -- "$libdir" && readelf -p .comment ./*.a 2>/dev/null) | sed -n 's/^ *\[ *[0-9]*\] *//p' \
    | LC_ALL=C sort -u | paste -sd';') || die "measuring the static archives in $libdir"
  [ -n "$compilers" ] || die "the native archives name no compiler"
  rows=$(sed 's/^/Archive: /' <<<"$archives") || die "composing the archive rows of $libdir failed"
  # If native-archive-rows.txt is a symlink, the rename replaces the symlink and preserves the target's contents.
  staged=$dir/native-archive-rows.txt.staged
  { rm -f -- "$staged" && (set -o noclobber && printf '%s\n' "$rows" > "$staged") \
    && mv -fT -- "$staged" "$dir/native-archive-rows.txt"; } \
    || { rm -f -- "$staged"; die "writing $dir/native-archive-rows.txt failed"; }
  printf '%s\n' "Patches: $patchset" "Build inputs: $inputs" "Compilers: $compilers" "Configure: $configure" "$rows"
)

normalize_include_root() {
  local token tokens out=() replaced=
  # Row S6. The `read` parts the line at the bytes of IFS, and the join below is by its first byte.
  local IFS=$' \t\n'
  read -r -a tokens <<<"$1"
  for token in "${tokens[@]}"; do
    if [ -z "$replaced" ] && [[ $token == -I* && $token != -Inative ]]; then
      out+=("-I<includedir>")
      replaced=1
    else
      out+=("$token")
    fi
  done
  printf '%s' "${out[*]}"
}

# `record` runs in a subshell, whose EXIT trap removes its scratch directory. `build` runs in the shell that calls
# it, and that shell's EXIT trap removes the build's scratch tree.
record() (
  local prefix=$1 held=${2:-} written=${3:-} pc target cflags core includedir roots sanitizer install line
  local recorded scratch measured sources source headers patchset status=0 new= text answer configured
  local root resolved snapshot portable native regeneration lineage machine guarded unguarded routes
  local digest=(native/header-digest.sh)
  local build=$prefix/share/spdk-sys/build.txt
  # Row S6. `line` below joins the install's flags by the first byte of IFS.
  local IFS=$' \t\n'
  # When `held` is nonempty, `record` requires `prefix` to name the directory the build installed into before
  # reading `build` and again before writing `install`.
  [ -z "$held" ] || [ "$("${TOOL[@]}" identity "$prefix")" = "$held" ] \
    || die "$prefix no longer names the directory the build installed into"
  [ -f "$build" ] || die "$prefix holds no $build; only the controlled build writes a lineage"
  # The record is the prefix's own, as the crate's build holds it (`Held` of native/select.rs): `build` resolves,
  # each link followed, to a file under the resolved prefix.
  root=$(realpath -e -- "$prefix") && resolved=$(realpath -e -- "$build") || die "resolving $build"
  [[ $resolved == "${root%/}"/* ]] \
    || die "$build resolves to $resolved, outside the resolved prefix $root; record reads the record of the prefix's own build"
  [ -z "$written" ] || cmp -s -- "$build" "$written" || die "$build holds other bytes than this build wrote"
  # Where `build` calls `record`, `record` reads the Source line and the lineage from `written`, the file the
  # build wrote in its scratch tree, and compares the install's `build` with it here and before its write.
  text=${written:-$build}
  # Both searches below read one snapshot of the record, of the bound's bytes and one more at the most, with each
  # NUL mapped to SOH as `build_inputs` maps it: a longer record is refused ahead of them. The snapshot reaches
  # each search through a pipe, so no file of it is made ahead of the tool's check of the scratch directory.
  snapshot=$(head -c $((RECORD_BYTES_MAX + 1)) -- "$text" | tr '\0' '\1' && echo .) || die "reading $build"
  snapshot=${snapshot%.}
  [ "$(printf %s "$snapshot" | wc -c)" -le "$RECORD_BYTES_MAX" ] \
    || die "$build holds more than $RECORD_BYTES_MAX bytes; the controlled build writes about ten kilobytes"
  # The one Source line select.rs (lineage) requires of a record.
  sources=$(printf '%s\n' "$snapshot" | grep -c '^Source: ') || [ $? -eq 1 ] || die "reading $build"
  [ "$sources" -eq 1 ] || die "$build names its Source $sources times; the controlled build writes one"
  source=$(printf '%s\n' "$snapshot" | grep '^Source: ') || die "reading $build"
  [[ $source == "Source: "?* ]] || die "$build names an empty Source"
  [ "$source" = "Source: SPDK $SPDK_COMMIT DPDK $DPDK_COMMIT" ] \
    || die "$build names \`$source\`, not the pinned SPDK $SPDK_COMMIT and DPDK $DPDK_COMMIT"
  pc=$prefix/lib/pkgconfig
  target=$(uname -m)-unknown-linux-gnu
  # Each line of the word's answer is one word of `pkg-config`'s: a word holds no white space.
  answer=$("${TOOL[@]}" answer "$pc" --cflags libdpdk spdk_nvme spdk_env_dpdk) || exit
  mapfile -t cflags <<<"$answer"
  core=$(printf '%s\n' "${cflags[@]}" | sed -n 's/^-m\(cpu\|arch\)=//p' | head -n 1)
  [ -n "$core" ] || die "the install's flags name no -mcpu or -march core"
  includedir=$("${TOOL[@]}" answer "$pc" --variable=includedir libdpdk) || exit
  # The include-root rule the readers apply: select.rs (include_root) and scripts/rust-lane.sh (native_identity).
  [ "${cflags[0]:-}" = "-I$includedir" ] \
    || die "the install's flags open with ${cflags[0]:-}, not its include root -I$includedir"
  roots=$(printf '%s\n' "${cflags[@]}" | grep -cxF -- "-I$includedir")
  [ "$roots" -eq 1 ] || die "the install's flags name its include root -I$includedir $roots times"
  # `-ef` compares the device and inode the two paths resolve to, so the header digest reads the headers of the
  # install whose archives `measure` hashes under PREFIX/lib.
  [ "$includedir" -ef "$prefix/include" ] \
    || die "the install's pkg-config names the include root $includedir, which is another directory than $prefix/include"
  # The install links `-lasan` where that word is one of libdpdk's static libraries, a whole line of the word's
  # answer, as select.rs (sanitizer) reads the same words. The test is a pattern of the shell over the answer
  # between two line feeds: it starts no process, so the answer alone decides it.
  answer=$("${TOOL[@]}" answer "$pc" --static --libs libdpdk) || exit
  sanitizer=
  [[ $'\n'"$answer"$'\n' != *$'\n'-lasan$'\n'* ]] || sanitizer=address
  install=src/generated/installs/$target-$core${sanitizer:+-asan}
  # Each refusal below states what `record` read and names each route on with the condition under which it
  # applies; none says how a build that `record` has not read would end. The build's own refusals, in
  # native/refusal.rs, name the same routes under the same conditions.
  #
  # The regeneration writes this install's record: it is a route where no record names the install, where the
  # record named holds other flags and where it holds another header digest. regenerate.sh reads the install
  # through SPDK_PKG_CONFIG_PATH, and /usr/local/lib/pkgconfig where that variable is unset, and writes into the
  # checkout it runs in, so each line names the variable with this install's metadata directory and a private
  # checkout. `record` then writes the lineage of an install whose build record names the pins of the checkout
  # it runs in and that measures as that record says, under the checkout's patch set and build inputs: it asks
  # for those inputs, in whichever checkout holds them, and refuses an install that does not meet them, as one
  # made by hand. A line names `record` with that condition.
  regeneration="in a private checkout on a host that regenerate.sh serves, SPDK_PKG_CONFIG_PATH=$pc crates/spdk-sys/regenerate.sh writes this install's record (the script reads /usr/local/lib/pkgconfig where that variable is unset)"
  lineage="where that checkout holds the pins, the patch set and the build inputs that this install's build recorded in $build, and the install measures as that file records, install.sh record $prefix then writes its lineage"
  # On x86-64 a second route stands beside the regeneration: the portable install, which selects a shipped
  # record where its flags are that record's. DPDK's configuration can add a word to them, as the -mno-avx512f
  # it adds for a toolchain that fails its probe, so the line states the condition. An install whose core is
  # the portable one is not sent to that build: it is a portable install already. The headers of a
  # `-march=native` install hold what its build host's compiler and configuration gave, so such an install meets
  # its record where both builds wrote the same bytes, and the refusal by the header digest names the portable
  # build for it as well. The portable build of a sanitized install takes `--enable-asan` beside its
  # `--target-arch`: the portable sanitized install selects a record of its own, and the build named without
  # that option gives an install of no sanitizer.
  portable= native=
  if [[ $target == x86_64-* ]]; then
    portable="crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2${sanitizer:+ --enable-asan} into a new, empty PREFIX builds the portable install, which selects a shipped record where its flags are that record's; set SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig"
    [[ $core != native ]] \
      || native=". On x86-64 the headers of a -march=native install hold what its build host's compiler and DPDK's configuration gave, so such an install of another CPU or toolchain than the record's can digest otherwise as well: $portable"
    [[ $core != x86-64-v2 ]] || portable=
    portable=${portable:+"; or $portable"}
  fi
  # The crate's build compiles its CPU guard, native/cpu.c, against an AArch64 install's headers, and the guard
  # asserts that RTE_MACHINE, which rte_build_config.h defines, is one of three machines. The -mcpu word of the
  # flags does not decide it: DPDK's configuration writes -mcpu=neoverse-v1+crypto for an install whose header
  # defines the machine neoverse-v1. So each refusal reads the header's machine. An install of one of the three
  # is sent on, one of another machine is told that no route goes on, whatever record its flags name, and where
  # the header shows no one definition the routes stand under the guard's condition.
  guarded= unguarded=
  if [[ $target == aarch64-* ]]; then
    machine=
    [ ! -f "$includedir/rte_build_config.h" ] \
      || machine=$(sed -n 's/^#define RTE_MACHINE "\([^"]*\)"$/\1/p' -- "$includedir/rte_build_config.h") || machine=
    case $machine in
      neoverse-n1 | neoverse-v1 | neoverse-v2) ;;
      "" | *$'\n'*) guarded="where $includedir/rte_build_config.h defines RTE_MACHINE as neoverse-n1, neoverse-v1 or neoverse-v2, the machines that the crate's CPU guard, crates/spdk-sys/native/cpu.c, holds a rule for, " ;;
      *) unguarded="no route goes on for this install: $includedir/rte_build_config.h defines RTE_MACHINE as \"$machine\", and the crate's CPU guard, crates/spdk-sys/native/cpu.c, which the crate's build compiles against that header, holds a rule for neoverse-n1, neoverse-v1 and neoverse-v2 alone" ;;
    esac
  fi
  [ -f "$install" ] || die "no install record $install; ${unguarded:-$guarded$regeneration$portable}"
  [ ! -L "$install" ] || die "the install record $install is a link; record rewrites a regular file of this checkout"
  "${TOOL[@]}" scratch || exit
  scratch=$(mktemp -d) || die "making a scratch directory"
  # `rm` inherits the ignored dispositions of HUP, INT and TERM.
  trap 'trap "" HUP INT TERM; rm -rf "$scratch" ${new:+"$new"}' EXIT
  cp -- "$install" "$scratch/read" || die "reading $install"
  "${TOOL[@]}" named-output "$scratch/read" > /dev/null \
    || die "$install is no install record, so it stays as it is; ${unguarded:-$guarded$regeneration; $lineage}"
  line="Target: $target.${sanitizer:+ Sanitizer: $sanitizer.} Flags: ${cflags[*]} -Inative"
  # The record's target line, as the word `target-line` of the tool reads it from the copy's stored bytes. The word
  # refuses a line that is other than words of the answers' bytes parted by single spaces, the form in which the
  # crate's build reads a record (select.rs, spaced): `normalize_include_root` parts a line at every blank.
  recorded=$("${TOOL[@]}" target-line "$scratch/read") \
    || die "$install holds a target line that the crate's build does not read, so it stays as it is"
  # A record of the install's core that holds other flags is no record of this install. The line states both
  # target lines and names the regeneration, which writes this install's record in the place of that one in a
  # private checkout, and on x86-64 the portable build for an install of another core.
  [ "$(normalize_include_root "$recorded")" = "$(normalize_include_root "$line")" ] \
    || die "$install records \`$recorded\`, not this install's \`$line\`; ${unguarded:-$guarded$regeneration, in the place of the record of that name; $lineage$portable}"
  # The word `digest-prefixes` of the tool `native-install` holds the prefix rule, as select.rs (prefixes) holds it
  # for the build. It answers `record` and the record's prefix where the digest is taken with the install's prefix,
  # which its DPDK metadata names, replaced by the record's, and `raw` where it is taken of the raw bytes.
  configured=$("${TOOL[@]}" answer "$pc" --variable=prefix libdpdk) || exit
  answer=$("${TOOL[@]}" digest-prefixes "$includedir" "$configured" "$recorded") || exit
  [ "$answer" = raw ] || digest+=(--prefixes "$configured" "${answer#record }")
  # regenerate.sh rewrites a record whose headers changed, and drops its lineage, so the lineage lands on a record
  # whose Header digest is this install's.
  headers=$("${TOOL[@]}" cleared -- "${digest[@]}" "$includedir" "${cflags[@]}")
  [[ $headers =~ ^[0123456789abcdef]{64}$ ]] \
    || die "native/header-digest.sh answered \`$headers\`, which is no SHA-256 digest"
  # The record's header digest, as the word `header-digest` of the tool reads it from the copy's stored bytes:
  # the value of the first line that opens with `Header digest: `, as the crate's build takes it (select.rs,
  # recorded), held to 64 lowercase hexadecimal digits. A command substitution over the line's own text drops a
  # NUL byte among the digits and keeps the carriage return of a line that a carriage return and a line feed
  # end, so it compares other bytes than the build reads.
  recorded=$("${TOOL[@]}" header-digest "$scratch/read") \
    || die "$install holds no header digest that the crate's build reads, so it stays as it is"
  # The two digests alone tell a builder nothing of what moved them, so the refusal names where to read it and
  # both routes on, under the CPU guard's condition for an AArch64 install.
  routes="build again on a host that holds the development files of the record's host, into a new, empty prefix and with each option this install's own build took, --enable-asan and --target-arch among them; or, $regeneration; $lineage$native"
  if [ -n "$unguarded" ]; then
    routes=${unguarded^}
  elif [ -n "$guarded" ]; then
    routes="${guarded^}two routes go on: $routes"
  else
    routes="Two routes go on: $routes"
  fi
  [ "$recorded" = "$headers" ] \
    || die "$install records headers with digest $recorded, and this install's headers digest $headers; read what DPDK's configuration found on the build host, the \`found\` and \`Has header\` lines of the build's output, against $includedir/rte_build_config.h: a library that the host's discovery finds or misses changes a line of that header. $routes"
  measure "$prefix/lib" "$includedir" "$scratch" > "$scratch/measured"
  measured=$(cat "$scratch/measured" && echo .) || die "reading the measurement of $prefix"
  measured=${measured%.}
  printf '%s\n%s' "$source" "$measured" | cmp -s - "$text" \
    || die "$prefix measures other than its controlled build recorded in $build"
  [[ $measured =~ ^(Patches:\ [0-9a-f]{64})$'\n'Build\ inputs:\ ([0-9a-f]{64}|unrecorded|stale)$'\n' ]] \
    || die "the measurement of $prefix opens with other lines than its Patches and Build inputs digests"
  patchset=${BASH_REMATCH[1]}
  [[ ${BASH_REMATCH[2]} != unrecorded && ${BASH_REMATCH[2]} != stale ]] \
    || die "$prefix holds no build-inputs.txt naming every input this script names"
  # `record` assembles the complete record in `scratch` before writing any checkout file.
  grep -a -v -E '^(Source|Patches|Build inputs|Compilers|Configure|Archive): ' "$scratch/read" > "$scratch/record" \
    || [ $? -eq 1 ] || die "reading the copy of $install"
  printf '%s\n' "$source" "$patchset" >> "$scratch/record"
  "${TOOL[@]}" named-output "$scratch/record" > /dev/null \
    || die "$install with the lineage of $prefix is no install record, so it stays as it is"
  [ -z "$held" ] || [ "$("${TOOL[@]}" identity "$prefix")" = "$held" ] \
    || die "$prefix no longer names the directory the build installed into"
  [ -z "$written" ] || cmp -s -- "$build" "$written" || die "$build holds other bytes than this build wrote"
  status=0
  cmp -s "$scratch/record" "$scratch/read" || status=$?
  case $status in
    0) echo "install.sh: $install holds the lineage of $prefix"; exit 0 ;;
    1) ;;
    *) die "comparing the lineage of $prefix with the copy of $install" ;;
  esac
  # The sweep must preserve every output a record names. A reader needs its selected output from the record read
  # through the final output read.
  [[ ! -L src/generated/lock ]] && exec {lock}<>src/generated/lock && [[ -f /dev/fd/$lock ]] \
    || die "src/generated/lock is no regular file of this checkout, so $install stays as it is"
  flock -w 600 -x "$lock" \
    || die "flock gave no exclusive lock on src/generated/lock within 600 seconds (exit $?), so $install stays as it is"
  status=0
  cmp -s -- "$install" "$scratch/read" || status=$?
  case $status in
    0) ;;
    1) die "$install changed while record ran, so it stays as it is; run install.sh record $prefix again" ;;
    *) die "comparing $install with the copy record read" ;;
  esac
  # Replacing `install` by rename preserves the contents of symlink targets and files reachable through other
  # hard links.
  new=$(mktemp src/generated/record.XXXXXX)
  cat "$scratch/record" > "$new"
  chmod --reference="$install" -- "$new"
  mv -fT -- "$new" "$install"
  exec {lock}>&-
  echo "install.sh: wrote the lineage of $prefix to $install"
)

# `group` holds the job's process group ID while the job runs, and `tree` holds the scratch tree's path or is empty.
# CONT lets stopped group members resume and handle TERM. `rm` inherits the ignored dispositions of HUP, INT and
# TERM.
stop_traps() {
  work=$1
  trap 'trap "" HUP INT TERM PIPE
    [ "$starting" != 1 ] || [ "${!-}" = "$earlier" ] || group=${!-}
    if [[ $group =~ ^[123456789][0123456789]*$ ]]; then
      kill -s TERM -- "-$group" 2>/dev/null || :
      kill -s CONT -- "-$group" 2>/dev/null || :
      probes=0
      while kill -s 0 -- "-$group" 2>/dev/null; do
        [ "$probes" -lt 50 ] || { kill -s KILL -- "-$group" 2>/dev/null || :; break; }
        sleep 0.1 && probes=$((probes + 1)) || probes=50
      done
      ! kill -s 0 "$group" 2>/dev/null || wait "$group" 2>/dev/null || :
    fi
    [ -z "$tree" ] || rm -rf "$tree" || echo "install.sh: the scratch tree $tree stays, its removal failed" >&2 || :
    [ -z "$stopped" ] || echo "install.sh: the signal $stopped stops $work" >&2 || :' EXIT
  trap 'trap "" HUP INT TERM; stopped=HUP; exit 129' HUP
  trap 'trap "" HUP INT TERM; stopped=INT; exit 130' INT
  trap 'trap "" HUP INT TERM; stopped=TERM; exit 143' TERM
  # The job inherits the ignored TTOU, so its writes pass on a terminal under `stty tostop`, which stops a
  # background job at a write.
  trap "" TTOU
}

# With `set -m`, the background `record` leads its process group, so `$!` is the process group ID.
record_job() {
  local status=0
  group= stopped= starting= tree=
  stop_traps record
  earlier=${!-} starting=1
  set -m
  record "$1" &
  group=$! starting=
  set +m
  wait "$group" || status=$?
  group=
  exit "$status"
}

# Rows M1 and M2. `module_absent` returns 0 where a means answers and neither tells MODULE present. A pattern
# that matches no directory stays as written and names none. The word `cleared` exits 126 or 127 for a program it
# cannot start, and such a query answers nothing.
module_absent() {
  local root site answer status told=
  for root in ${HOME:+"$HOME/.local/lib"} "${MODULE_ROOTS[@]}"; do
    for site in "$root"/*/site-packages "$root"/*/dist-packages; do
      [ -d "$site" ] || continue
      [ ! -f "$site/$MODULE/__init__.py" ] || return 1
      told=1
    done
  done
  status=0
  "${TOOL[@]}" cleared -- rpm -q "$MODULE_PACKAGE" > /dev/null 2>&1 || status=$?
  case $status in 0) return 1 ;; 126 | 127) ;; *) told=1 ;; esac
  status=0
  answer=$("${TOOL[@]}" cleared -- dpkg-query -W -f '${db:Status-Status}' "$MODULE_PACKAGE" 2> /dev/null) || status=$?
  case $status in 126 | 127) ;; *) [ "$answer" != installed ] || return 1; told=1 ;; esac
  [ -n "$told" ]
}

# Rows H1 to H3. `host_lacks DIRECTORY` exits 0 where each probe of a lookup the records' hosts answer with
# "found" passes on the build host, and where one fails it prints each failed probe with what its program
# printed, parted by `; `, and exits 1. The word `lookups` of
# the tool runs the probes, each under the fixed list of variables, as `configure` starts, with the words of CC
# as that list hands them on. The subshell stands in DIRECTORY, a directory of the build's scratch tree, while
# the probes run: a compiler writes there what its words name by a relative path, as a coverage or a dependency
# file, and the link probe writes its program to DIRECTORY/probe. An output that a word of CC names by an
# absolute path, or by a path that leaves DIRECTORY, lands where that path names. Where the change of directory
# fails, the subshell exits 1 with no answer, which `build` reads as probes that did not run.
host_lacks() (
  cd -P -- "$1" || exit 1
  "${TOOL[@]}" lookups "$1/probe" "${HOST_HEADERS[@]}" --libraries "${HOST_LIBRARIES[@]}" \
    --packages "${HOST_PACKAGES[@]}"
)

build() {
  local spelled=$1 answer resolved of judged prefix part stage spdk dpdk option variable variables=() name here
  local applied entry new compiler shared held machine program programs version status=0 physical map lacking
  shift
  # `build` rejects every `--prefix=*` and `--libdir=*` option because it measures and records the installation
  # under PREFIX.
  for option; do
    case $option in
      --prefix=*|--libdir=*) die "the configure option $option moves the installation away from PREFIX" ;;
    esac
  done
  umask 022
  # Exporting CC, CFLAGS and LDFLAGS gives `configure` and `make` the values recorded in build-inputs.txt.
  export CC CFLAGS LDFLAGS
  # measure hashes every archive under PREFIX/lib, so the measurement describes this build alone when PREFIX starts empty.
  answer=$("${TOOL[@]}" prefix "$spelled") || exit
  part=$("${TOOL[@]}" arm-part "$MIDR_EL1") || exit
  resolved=${answer%%$'\n'*}
  # The stage path incorporates `resolved`, so `build` requires each component of `resolved` to be nonempty and
  # distinct from `.` and `..`.
  [[ $resolved == /* && $resolved != *[!$LISTED]* && $resolved/ != *//* && $resolved/ != */./* && $resolved/ != */../* \
    && ${answer#"$resolved"} =~ ^$'\n'(directory|parent)\ ([0123456789]+\ [0123456789]+)$ ]] \
    || die "native-install prefix answered \`$answer\`, which is no absolute path of plain names of the bytes $LISTED with the judged directory's device and inode on a second line"
  of=${BASH_REMATCH[1]} judged=${BASH_REMATCH[2]}
  [[ -z $part || $part =~ ^0x[0123456789abcdef]{2}\ 0x[0123456789abcdef]{3}$ ]] \
    || die "native-install arm-part answered \`$part\`, which is neither empty nor a pair as \`$NEOVERSE_V3\`"
  prefix=$resolved
  [[ $spelled/ == *//* || $spelled/ == */./* || $spelled/ == */../* ]] || prefix=$spelled
  # The first line of the compiler's version is a build input, so a compiler that prints none stops the build
  # before the clone.
  compiler=$("${TOOL[@]}" cleared -- ${CC:-cc} --version) \
    || die "the compiler ${CC:-cc} prints no version, which build-inputs.txt records"
  compiler=${compiler%%$'\n'*}
  [ -n "$compiler" ] || die "the compiler ${CC:-cc} prints an empty first line for its version, which build-inputs.txt records"
  machine=$(uname -m) || die "reading the machine name with uname -m failed"
  programs=("${HOST_PROGRAMS[@]}")
  [ "$machine" != x86_64 ] || programs+=("${HOST_PROGRAMS_X86_64[@]}")
  for program in "${programs[@]}"; do
    version=$("${TOOL[@]}" cleared -- "$program" --version) && [ -n "${version%%$'\n'*}" ] \
      || die "the program $program prints no version, and this build starts it"
  done
  ! module_absent \
    || die "the Python module $MODULE, which DPDK's build imports, is absent: no package $MODULE_PACKAGE is installed, and no $MODULE/__init__.py stands in a directory <root>/*/site-packages or <root>/*/dist-packages for <root> among ${HOME:+$HOME/.local/lib, }${MODULE_ROOTS[*]}, where a Python reads it with no variable set"
  for variable in "${MAKE_VARIABLES[@]}"; do
    if [ "$part" = "$NEOVERSE_V3" ] && [[ $variable == DPDKBUILD_FLAGS=* ]]; then
      variable+=" $NEOVERSE_V3_PLATFORM"
    fi
    variables+=("$variable")
  done
  "${TOOL[@]}" scratch || exit
  # The EXIT trap runs once the shell has left `build`, so `tree`, `group`, `starting` and `stopped` are global.
  group= stopped= starting=
  tree=$(mktemp -d)
  # `group` identifies the process group shared by `configure`, `make` and `make install` while that job runs.
  stop_traps "the build"
  physical=$(cd -P -- "$tree" && pwd -P) || die "the build tree $tree does not resolve"
  [[ $tree != *[!$LISTED]* && $physical != *[!$LISTED]* ]] \
    || die "the build tree $tree, which resolves to $physical, holds a byte outside $LISTED, and the compilers' prefix map names it as one word; set TMPDIR to a directory of those bytes"
  map="-ffile-prefix-map=$tree=$TREE_NAME -fdebug-prefix-map=$tree=$TREE_NAME"
  [ "$physical" = "$tree" ] \
    || map+=" -ffile-prefix-map=$physical=$TREE_NAME -fdebug-prefix-map=$physical=$TREE_NAME"
  # Rows H1 to H3, ahead of the clone: a host that lacks one of the lookups would build headers no shipped record
  # holds.
  # The word exits 1 with the failed probes, and any other status means that the probes did not
  # run, as where the launcher does not start or a probe runs past the word's limit. The probes run in a
  # directory of their own in the scratch tree. A failed probe is what the host lacks or a probe that could not
  # do its work, so the line hands on what each program printed. The two causes of a host that lacks a file
  # differ: without libnuma the pinned DPDK's configuration stops where it is set for more than one NUMA node,
  # and without one of the other three the build runs to `record` and ends there on other headers.
  mkdir -- "$tree/probes"
  lacking=$(host_lacks "$tree/probes") || status=$?
  [ "$status" -eq 0 ] || [[ $status -eq 1 && -n $lacking ]] \
    || die "the probes of what the build host holds of DPDK's lookups did not run (exit $status)"
  [ "$status" -eq 0 ] \
    || die "of DPDK's lookups that the host of each shipped install record answers with \"found\", these probes failed on this host: $lacking. Each is named with what its program printed; read it, since a failed probe is not yet a development file the host lacks, as where the compiler could not write its output. Where the host lacks libnuma, its library or numaif.h, DPDK's configuration stops with an error where it is set for more than one NUMA node, as on x86-64, and elsewhere writes other lines into rte_build_config.h; where it lacks execinfo.h, linux/userfaultfd.h or OpenSSL's pkg-config metadata, this build would run to its last step and end there on other headers than a shipped record holds, since the records' digests cover rte_build_config.h. Install the development files that hold each and run build again"
  git clone --quiet "${SPDK_URL:-https://github.com/spdk/spdk}" "$tree/spdk"
  git -C "$tree/spdk" checkout --quiet "$SPDK_COMMIT"
  git -C "$tree/spdk" submodule update --quiet --init dpdk isa-l isa-l-crypto
  spdk=$(git -C "$tree/spdk" rev-parse HEAD)
  dpdk=$(git -C "$tree/spdk/dpdk" rev-parse HEAD)
  [ "$spdk" = "$SPDK_COMMIT" ] && [ "$dpdk" = "$DPDK_COMMIT" ] \
    || die "the tree holds SPDK $spdk and DPDK $dpdk, not $SPDK_COMMIT and $DPDK_COMMIT"
  # `git apply` and the digest read one copy of the patch set, in the build's tree.
  applied=$("${TOOL[@]}" apply native "$tree/applied" "$tree/spdk") || exit
  stage=$tree/stage$prefix
  mkdir -p "$stage"
  # With `set -m`, the background subshell leads its process group, so `$!` is the process group ID.
  earlier=${!-} starting=1
  set -m
  (cd "$tree/spdk" && export CC="${CC:-cc} $map" \
    && "${TOOL[@]}" cleared -- ./configure "${CONFIGURE[@]}" "--prefix=$prefix" "$@" \
    && "${TOOL[@]}" cleared -- make -j"$(nproc)" "${variables[@]}" "CXX=c++ $map" \
    && "${TOOL[@]}" cleared -- make install "DESTDIR=$tree/stage" setup_cmd=true) &
  group=$! starting=
  set +m
  wait "$group" || status=$?
  [ "$status" -eq 0 ] || exit "$status"
  group=
  (
    # `cp`, `measure` and each other command of the copy inherit the ignored dispositions of HUP, INT and TERM.
    trap "" HUP INT TERM
    # `setsid` starts each tool of the copy in a separate session. A signal sent to the script's process group
    # reaches the members of that group alone.
    TOOL=(command setsid --wait "${TOOL[@]:1}")
    # The copy keeps the mode of each staged entry, and under a default ACL of the scratch directory `make
    # install` can stage an entry that its group can write. The read covers the entries below `stage`, the
    # set the copy takes. `stage` and the directories above it, which `mkdir -p` made under that ACL, stay in
    # the scratch tree.
    shared=$(find "$stage/" -mindepth 1 ! -type l -perm /022 -printf x -quit) \
      || die "the modes of the stage cannot be read"
    [ -z "$shared" ] \
      || die "the stage holds an entry whose mode lets its group or others write it, and the copy keeps each mode"
    if [ "$of" = parent ]; then
      name=${resolved##*/}
      cd -P -- "${resolved%/*}/" && [ "$("${TOOL[@]}" identity .)" = "$judged" ] \
        || die "${resolved%/*}/ is no longer the directory the build judged before its clone"
      # `mkdir -m` sets the mode in the creating call. Under a default ACL of the parent, that mode bounds the
      # new directory's group class, which a plain `mkdir` under the umask leaves to the ACL.
      mkdir -m 0755 -- "./$name" || die "$resolved named no entry before the clone, and the build cannot make it"
      cd -P -- "./$name" && [ -O . ] && [ "$("${TOOL[@]}" identity ..)" = "$judged" ] \
        || die "$resolved is no longer the directory the build made"
      here=$("${TOOL[@]}" identity .)
    else
      here=$judged
      cd -P -- "$resolved" && [ "$("${TOOL[@]}" identity .)" = "$here" ] \
        || die "$resolved is no longer the directory the build judged before its clone"
    fi
    # The mode's group bits are the mask of an access ACL, so a mode without the group and other write bits
    # leaves a named user or group of an ACL no write access either.
    shared=$(find . -maxdepth 0 -perm /022 -printf x) || die "the mode of $resolved cannot be read"
    [ -z "$shared" ] || die "$resolved has a mode that lets its group or others write it"
    entry=$(find . -mindepth 1 -maxdepth 1 -printf x -quit) \
      || die "$resolved cannot be listed, so the build cannot tell that it still holds no entry"
    [ -z "$entry" ] || die "$resolved holds an entry made after the build judged it empty"
    [ "$("${TOOL[@]}" identity "$prefix")" = "$here" ] \
      || die "$prefix no longer names $resolved, the directory the build judged before its clone"
    # Copying the stage's entries preserves PREFIX's mode and owner.
    # For staged files, `--remove-destination` preserves the contents of files linked from the destination by
    # replacing the destination entry.
    (shopt -s nullglob dotglob; set -- "$stage"/*; [ $# -eq 0 ] || cp -a --remove-destination -- "$@" .)
    [ "$("${TOOL[@]}" identity "$prefix")" = "$here" ] \
      || die "$prefix no longer names $resolved, the directory the build judged before its clone"
    [ ! -L share ] && [ ! -L share/spdk-sys ] \
      || die "$resolved/share/spdk-sys stands behind a link of the install; build writes its two files into the install"
    for name in share share/spdk-sys; do
      [ -d "$name" ] || mkdir -m 0755 -- "$name"
    done
    # Renaming each temporary file over its destination replaces any symlink at that path.
    new=$(mktemp share/spdk-sys/build-inputs.txt.XXXXXX)
    { printf 'configure %s\n' "${CONFIGURE[@]}" "--prefix=$prefix" "$@"
      printf 'make %s\n' "${variables[@]}"
      printf 'cc %s\n' "$compiler"
      printf 'env CC=%s CFLAGS=%s LDFLAGS=%s\n' "${CC:-}" "${CFLAGS:-}" "${LDFLAGS:-}"
      printf 'map -ffile-prefix-map=TREE=%s -fdebug-prefix-map=TREE=%s\n' "$TREE_NAME" "$TREE_NAME"
      [ "$resolved" = "$spelled" ] || printf 'prefix %s resolves to %s\n' "$spelled" "$resolved"; } \
      > "$new"
    chmod 0644 -- "$new"
    mv -T -- "$new" share/spdk-sys/build-inputs.txt
    { echo "Source: SPDK $spdk DPDK $dpdk"
      measure lib include "$tree"; } > "$tree/build.txt"
    grep -qxF "Patches: $applied" "$tree/build.txt" \
      || die "$CRATE/native/patches holds other patches than the build applied"
    new=$(mktemp share/spdk-sys/build.txt.XXXXXX)
    cat "$tree/build.txt" > "$new"
    chmod 0644 -- "$new"
    mv -T -- "$new" share/spdk-sys/build.txt
    printf '%s\n' "$here" > "$tree/held"
  )
  # `record` runs its two identity comparisons for a nonempty `held`. `read` fails on a file that cannot be
  # read, that is empty or that ends short of its line feed, and the form is the one `identity` prints.
  IFS= read -r held < "$tree/held" \
    || die "the build's note of the directory it installed into cannot be read whole"
  [[ $held =~ ^[0123456789]+\ [0123456789]+$ ]] \
    || die "the build's note of the directory it installed into holds \`$held\`, which is no device and inode"
  record "$prefix" "$held" "$tree/build.txt"
}

case "${1:-}" in
  build) [ $# -ge 2 ] || die "usage: install.sh build PREFIX [CONFIGURE_OPTION...]"; shift; build "$@" ;;
  record) [ $# -eq 2 ] || die "usage: install.sh record PREFIX"; absolute "$2"; record_job "$2" ;;
  measure) [ $# -eq 4 ] || die "usage: install.sh measure LIBDIR INCLUDEDIR DIR"; absolute "$2" "$3" "$4"; measure "$2" "$3" "$4" ;;
  normalize) shift; for line; do normalize_include_root "$line"; echo; done ;;
  *) die "usage: install.sh build PREFIX [CONFIGURE_OPTION...] | record PREFIX | measure LIBDIR INCLUDEDIR DIR | normalize LINE..." ;;
esac
