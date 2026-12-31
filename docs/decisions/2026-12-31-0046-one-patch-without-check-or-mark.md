# 2026-12-31. Let one native patch stand with no check and no mark, as a named exception

A native patch that changes no file an archive is built from has
neither a check of the build nor a row of `MARKED_PATCHES`: one patch
stands as a named exception, and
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
Its hunks name `dpdk/config/meson.build` alone, and it leaves the
build nothing to read in an archive. On a host that holds none of the
five libraries that script looks up, an install built without the
patch is built from the same answers as one built with it and digests
alike, so a header digest that matches is no proof that the patch was
applied. On a host that holds one, its `rte_build_config.h` differs,
and the header digest refuses it against a record taken from an
install with none of the five lines, as each shipped record is, in a
debug and in a release build alike;
`the_build_script_refuses_an_install_whose_headers_differ_from_its_record_s`
of the same file holds that refusal for a further line of that header.
A record that a builder regenerates in a private checkout from such an
install holds that install's digest and accepts it: the refusal covers
what a record holds and no more.

The list holds the name and the digest of that one file; a change of
the patch, or another patch with neither check nor mark, fails the
case until a decision in a file of this directory argues it.
