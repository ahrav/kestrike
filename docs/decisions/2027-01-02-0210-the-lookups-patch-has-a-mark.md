# 2027-01-02. The patch of the build host's lookups has a mark, as each marked patch has

`0013-config-find-no-optional-library-of-the-build-host.patch` of
[the decision of 2026-12-30](2026-12-30-2224-native-build-host-libraries-and-local-records.md)
defines a mark, `eal_config_finds_no_optional_library`, and
`MARKED_PATCHES` of `crates/spdk-sys/native/metadata.rs` holds a row for
it: the patch file, `librte_eal.a` and that symbol. The entry of
2026-12-29 under "Install records" of [Decisions](../DECISIONS.md)
stands unchanged: a change that adds a patch adds a check or a row for
it, and each build of `kestrike` in the release profile needs an install
made from a tree that holds each patch of the tree it builds. A release
build over an install that lacks the mark stops and names the patch by
its file, and a debug build goes on with one warning, as for the patches
`0008` to `0011`.

The mark. The patch's hunks on `dpdk/config/meson.build` hold five
lookups of DPDK's configuration to "not found", which changes what the
configuration is given and, on a build host that holds none of the five
libraries, no archive. So the patch defines a constant that no code
reads, `const char eal_config_finds_no_optional_library[] = "1";`, in
`dpdk/lib/eal/common/eal_common_config.c`, a file that
`lib/eal/common/meson.build` compiles on every target and that no other
patch of the set touches. The member is `eal_common_eal_common_config.c.o`
of `librte_eal.a`, whose symbols the build script reads already for the
mark of `0011`. No installed header changes, so no record's header
digest changes.

What the mark shows, and what it does not. `git apply` takes a patch
file whole or not at all, so an archive that defines the symbol was
built from a tree that the whole patch was applied to. The mark shows no
more: the build reads one archive's symbols for the name and does not
ask that no other object defines it, it does not read what the build
host held, and it does not read the effect of the five lookups, which
the header digest covers on a host that holds one of the five.

What the patch changes in an archive. The install does not require the
five libraries; where DPDK's configuration finds one, a part of the
build can use it:

- On a build host that holds libarchive, a build without the patch
  compiles the member `eal_unix_eal_firmware.c.o` of `librte_eal.a`
  with that library's calls: `rte_firmware_read` then reads a
  compressed firmware file through `archive_read_data`. Under the patch
  the member opens and reads a plain file alone. At the pinned DPDK
  commit the callers of `rte_firmware_read` are the drivers `ml/cnxk`,
  `net/bnx2x`, `net/intel/ice`, `net/nfp` and `net/qede`. `DPDK_DRIVERS`
  of `crates/spdk-sys/native/install.sh` names none of them, and the
  static archives of a controlled install hold the definition of
  `rte_firmware_read` and no reference to it.
- On a build host that holds libbsd, a build without the patch defines
  `RTE_USE_LIBBSD`, and `lib/eal/include/rte_string_fns.h` (lines 92
  to 97 at the pinned DPDK commit) then takes `strlcpy` and `strlcat`
  from that library's header; under the patch both names are the
  header's own `rte_strlcpy` and `rte_strlcat` (lines 60 to 77). The
  flag reaches each member that includes that header and calls one of
  the two names. A search of the source directories of a controlled
  install's DPDK archives, without their FreeBSD and Windows files,
  finds 209 lines that call one of the two, in 52 files of `lib/eal`, `lib/ethdev`,
  `lib/cmdline`, `lib/telemetry`, `lib/mbuf`, `lib/ring`,
  `lib/mempool`, `lib/reorder`, `lib/cryptodev`, `lib/compressdev`,
  `lib/hash`, `lib/vhost`, `drivers/bus/pci`, `drivers/bus/vdev` and
  `drivers/net/ena`. The three files of `lib/telemetry` that call them
  undefine `RTE_USE_LIBBSD` ahead of the header (`telemetry.c` line 17,
  `telemetry_data.c` line 10, `telemetry_legacy.c` line 14), so their
  members call the header's own in either build and the patch changes
  none of them.
- The two definitions were compared at the pinned commit, and they are
  one contract below a length and not above it. The header's
  `rte_strlcpy` returns the `int` result of `snprintf` cast to
  `size_t`, where the library's function returns the source's length as
  a `size_t`: for a source of more than `INT_MAX` bytes, or a size above
  `INT_MAX`, the two can return and copy otherwise. Below those lengths
  neither function writes at a size of 0, and at a size above 0 each
  copies at most one byte fewer than the size; `strlcpy` and the
  header's `rte_strlcpy` end the copy with a NUL where the size is not 0
  and return the source's length, and `strlcat` and the header's
  `rte_strlcat` end it with a NUL where the destination held fewer bytes
  than the size, write nothing where it held the size or more, and
  return the length the destination held, up to the size, and the
  source's length together. Whether a call that the product reaches
  passes a length above `INT_MAX` was not looked at: the sources and the
  sizes of those calls were not read.

The case
`each_patch_of_the_checkout_has_a_check_or_a_mark_that_the_build_knows`
of `crates/spdk-sys/src/select_tests.rs` holds each patch file of the
directory to a check or a row, and each row to a definition of its
symbol in its patch, with no list beside the two.
