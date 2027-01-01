# 2027-01-01. A refusal of the native install names a route only where the route can work, and a failed probe is reported with its program's words

Each refusal of `crates/spdk-sys/native/install.sh record` and of the
build script of `spdk-sys` by an install record names a route on only
where that route can end in a build of the refused install, and the
probes of the build host ahead of the clone run under a limit and
report a failure as a failure.

This narrows three sentences of
[the decision of 2026-12-30](2026-12-30-2224-native-build-host-libraries-and-local-records.md):
that the refusal ahead of the clone "names what is missing", that both
refusals by a record "name the portable build for an install that no
record names", and that a `-march=native` install's headers "name one
CPU's features". It replaces none of that decision's choices. That
decision's words on the five libraries "that no part of the install
uses" read as libraries the install does not require:
[the decision of 2026-12-31](2026-12-31-0046-one-patch-without-check-or-mark.md)
says what the patch changes in an archive on a host that holds one.

The routes. Four refusals named a remedy that ended in the same
refusal, and each now names what can work:

- A portable install whose flags hold a word the portable record
  lacks, as the `-mno-avx512f` that DPDK's configuration adds where its
  probe of the toolchain fails, is sent to the regeneration and to no
  portable build: that build made the install, and made again on the
  same host it gives the same flags. The portable build is named for
  an x86-64 install that is no portable one, as a route that selects a
  shipped record where the configuration adds no such word.
- An install of a target that neither script writes a record of, a
  musl one among them, and an AArch64 install of a core that the CPU
  guard `crates/spdk-sys/native/cpu.c` holds no rule for are told so
  and sent to no regeneration. The guard stays as it is: a record does
  not make such an install build.
- The regeneration is named in a private checkout and with
  `SPDK_PKG_CONFIG_PATH`, since `regenerate.sh` reads
  `/usr/local/lib/pkgconfig` without it.
- `install.sh record` is named behind a regeneration for an install
  that `install.sh build` of that checkout made from its patch set, and
  for no other: `record` measures the install against the checkout's
  patches and refuses every other install.

Two forms were set aside. A check in fact of the last point, a
comparison of the patch digest in the install's `build.txt` with the
checkout's ahead of the line, adds a second holder of what `record`
already refuses by a line of its own. A diagnosis of an unserved target
ahead of the selection of a record belongs to the build script, a file
this change does not touch; the text of the refusal reads the target
and the flags it is handed.

The probes. The word `lookups` of the tool `native-install` runs each
probe under a limit of 60 seconds in the crate's bounded capture, which
ends a probe's program at the limit and reaps it, and a probe that runs
past it leaves the probes as not run. The word's write of a probe's
text cannot wait on the probe, since a text of at most 4,096 bytes fits
the smallest buffer of a pipe, and a longer header operand is the
usage. A probe that fails is printed with its program, its exit status
and the first 512 bytes of what the program wrote on standard error:
a link that cannot write its output exits as a link that finds no
library does, so the line of `build` speaks of failed probes, says that
one is not yet a file the host lacks, and parts the two ends of a host
that does lack one, the stop of DPDK's configuration without libnuma
and the end at the last step without one of the other three.

Two forms were set aside here as well. A control link ahead of each
library's probe would tell a failed link from a missing library by one
more start of the compiler for each; the program's own words tell it
with none. A stop of the processes a probe's program left behind needs
a second mechanism for a bounded child beside the capture; the capture
ends the program the word started.

The checkout. The README and the tools guide claimed that a
regeneration changes its own checkout alone. `regenerate.sh` takes the
checkout by the path it was started from, with a logical `cd`, so the
claim holds for a checkout whose path stays as it is while the script
runs, and the two texts now say that. The script is not changed for a
checkout that is renamed or replaced under that path during a run.

The cases. `no_two_records_name_one_install` and the cases on the
shipped names and on their prefixes, of
`crates/spdk-sys/src/select_tests.rs`, read the checkout's records and
a scratch set of the seven shipped records with an eighth beside them,
so a case that held the records by their count fails in a checkout of
the shipped seven.
