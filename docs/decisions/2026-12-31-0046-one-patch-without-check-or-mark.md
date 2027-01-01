# 2026-12-31. Let one native patch stand with no check and no mark, as a named exception

A native patch that the install does not require, and whose effect the
build cannot read in the archives of every build host, has neither a
check of the build nor a row of `MARKED_PATCHES`: one patch stands as a
named exception, and
`each_patch_of_the_checkout_has_a_check_or_a_mark_that_the_build_knows`
of `crates/spdk-sys/src/select_tests.rs` holds its name and its file's
digest on a list of its own, `HEADER_HELD`.

This narrows one clause of the entry of 2026-12-29 under
"Install records" of [Decisions](../DECISIONS.md),
"A change that adds a patch adds a check or a row for it". The clause
guarantees that a release build links no archive without a patch its
checkout holds.

The patch is
`0013-config-find-no-optional-library-of-the-build-host.patch` of
[the decision of 2026-12-30](2026-12-30-2224-native-build-host-libraries-and-local-records.md).
Its hunks name `dpdk/config/meson.build` alone and hold five lookups to
"not found". The install does not require the five libraries. That is
another statement than "no archive is compiled from them", and the
patch can change an archive:

- On a build host that holds libarchive, a build without the patch
  compiles the member `eal_unix_eal_firmware.c.o` of `librte_eal.a`
  with that library's calls: `rte_firmware_read` then reads a
  compressed firmware file through `archive_read_data`. Under the patch
  the member opens and reads a plain file alone.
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

The different archive is accepted, each member on its own ground:

- The firmware member: no driver of the controlled build reads
  firmware through it. At the pinned DPDK commit the callers of
  `rte_firmware_read` are the drivers `ml/cnxk`, `net/bnx2x`,
  `net/intel/ice`, `net/nfp` and `net/qede`. `DPDK_DRIVERS` of
  `crates/spdk-sys/native/install.sh` names none of them, and the
  static archives of a controlled install hold the definition of
  `rte_firmware_read` and no reference to it.
- The members that call `strlcpy` or `strlcat`: the two definitions
  were compared at the pinned commit, and they are one contract below a
  length and not above it. The header's `rte_strlcpy` returns the `int`
  result of `snprintf` cast to `size_t`, where the library's function
  returns the source's length as a `size_t`: for a source of more than
  `INT_MAX` bytes, or a size above `INT_MAX`, the two can return and
  copy otherwise. Below those lengths neither function writes at a size
  of 0, and at a size above 0 each copies at most one byte fewer than
  the size; `strlcpy` and the header's `rte_strlcpy` end the
  copy with a NUL where the size is not 0 and return the source's
  length, and `strlcat` and the header's `rte_strlcat` end it with a
  NUL where the destination held fewer bytes than the size, write
  nothing where it held the size or more, and return the length the
  destination held, up to the size, and the source's length together.
  Whether a call that the product
  reaches passes such a length was not looked at: the sources and the
  sizes of those calls were not read. The exception for these members
  stands by a decision taken in the owner's place on 2027-01-01, whose
  ground is that no call of the product is known at a length where the
  two functions' results differ. It rests on that decision and on the
  comparison of the two definitions, and on no reading of the calls.

So the build reads no archive for the patch. For the firmware member a
check would hold an effect that nothing the product links can observe;
for the members that call the two string functions the check is left
out by the decision above. Three changes take this decision up again: a
driver, or another caller, that reads firmware through that member, a
change of either string function's definition at a later pin, and a
call of the product found at a length where the two differ.

On a host that holds none of the five libraries, an install built
without the patch is built from the same answers as one built with it
and digests alike, so a header digest that matches is no proof that the
patch was applied. On a host that holds one, its `rte_build_config.h`
differs, and the header digest refuses it against a record taken from
an install with none of the five lines, as each shipped record is, in a
debug and in a release build alike;
`the_build_script_refuses_an_install_whose_headers_differ_from_its_record_s`
of the same file holds that refusal for a further line of that header.
A record that a builder regenerates in a private checkout from such an
install holds that install's digest and accepts it, with the archives
that build compiled: the refusal covers what a record holds and no
more.

The list holds the name and the digest of that one file; a change of
the patch, or another patch with neither check nor mark, fails the
case until a decision in a file of this directory argues it.
