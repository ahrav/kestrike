# 2026-12-30. Hold DPDK's lookups of the build host to one answer, and let a local install record pass

The controlled native build gives DPDK's configuration one answer for
each library of the build host that no part of the install uses,
refuses ahead of its clone a host that lacks a lookup the records'
hosts answer with "found", and a record that `regenerate.sh` writes
beside the shipped ones is a state the cases of `spdk-sys` pass.

The fault: the pinned DPDK's `config/meson.build` looks for libfdt,
libarchive, libbsd, jansson and libpcap and writes a line into
`rte_build_config.h` for each one it finds, an install record's header
digest covers that header, and the pinned DPDK has no option for those
lookups, so `crates/spdk-sys/native/install.sh build` on a host with
the development files of one of the five ran the whole build and
exited 1 at `record`. The patch
`config-find-no-optional-library-of-the-build-host` of
`crates/spdk-sys/native/patches/` gives each of the five lookups
Meson's dependency that is never found.

Three other cures were set aside: a stop ahead of the clone where a
host holds one of the five, which turns a builder away for a library
the build does not use; an edit of the installed header behind the
compile, after which the digest no longer covers what the
configuration wrote; and a shipped record with a local digest, which
every other host's install would fail.

The lookups that the hosts of the seven records answer with "found"
stay as they are, libnuma with `numaif.h`, `execinfo.h`,
`linux/userfaultfd.h` and the pkg-config metadata of OpenSSL, since
the records' headers hold the lines they write. For those `build`
probes the host ahead of its clone, as the configuration does and
under the fixed list of variables, and exits 1 with one line that
names what is missing: the build needs those development files to
link, as `README.md` states, so the refusal closes no route a builder
has.

Where a header digest still differs, `record` and the build script
name the record, the header and the build host's lookups, and both
routes on, a build with matching development files into a new, empty
prefix and a regeneration in a private checkout; on x86-64 they also
name the portable build for an install that no record names and for a
`-march=native` install, whose headers name one CPU's features.
`crates/spdk-sys/native/refusal.rs` holds the build script's two
texts, where a case can read them for either target on any host.

The cases of `crates/spdk-sys/src/select_tests.rs` held the shipped
inventory by a count of seven and a positional list of prefixes over
every record of the checkout, so the one record the documented
regeneration adds failed them. They now hold the seven shipped records
by name with the prefix each was taken at (`SHIPPED`), read the
shipped records alone where a case states what the shipped inventory
serves, and hold every record of the checkout to being the one record
its own target line selects.

The three remedies of `crates/spdk-sys/native/metadata.rs` for an
install that lacks a patch named `install.sh build` with the prefix of
that install, which the script refuses as occupied; each now names a
build into a new, empty prefix and `SPDK_PKG_CONFIG_PATH` set to that
prefix's `lib/pkgconfig`.
