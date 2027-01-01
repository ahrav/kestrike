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
- On a build host that holds libbsd, a build without the patch compiles
  each member that copies a string by `strlcpy` against that library's
  function, which has the contract of the header's own. Under the patch
  the members use the header's own.

The different archive is accepted, each member on its own ground:

- The firmware member: no driver of the controlled build reads
  firmware through it. At the pinned DPDK commit the callers of
  `rte_firmware_read` are the drivers `ml/cnxk`, `net/bnx2x`,
  `net/intel/ice`, `net/nfp` and `net/qede`. `DPDK_DRIVERS` of
  `crates/spdk-sys/native/install.sh` names none of them, and the
  static archives of a controlled install hold the definition of
  `rte_firmware_read` and no reference to it.
- The members that copy a string: the library's function and the
  header's own have one contract, so nothing the product links can
  observe which of the two a member was compiled against.

So the build reads no archive for the patch: a check of those members
would hold an effect that nothing the product links can observe. Two
changes take this decision up again: a driver, or another caller, that
reads firmware through that member, and a change of either function's
contract at a later pin.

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
