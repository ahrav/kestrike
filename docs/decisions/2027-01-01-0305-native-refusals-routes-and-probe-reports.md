# 2027-01-01. A refusal of the native install states what was read and names each route with its condition, and a failed probe is reported with its program's words

Each refusal of `crates/spdk-sys/native/install.sh record` and of the
build script of `spdk-sys` by an install record states what was read,
the flags line or the record and a header digest, and names each route
on with the condition under which that route applies. Where a header
digest differs, `record` prints the record's digest and the install's,
and the build script's text prints the install's digest and the
record's path and no digest of the record. A refusal says nothing of
how a build that it has not read would end, and the two texts name the
same routes under the same conditions. The probes of the build host's
lookups ahead of the clone, rows H1 to H3 of the install script's
table, run under a limit and report a failure as a failure.

This narrows three sentences of
[the decision of 2026-12-30](2026-12-30-2224-native-build-host-libraries-and-local-records.md):
that the refusal ahead of the clone "names what is missing", that both
refusals by a record "name the portable build for an install that no
record names", and that a `-march=native` install's headers "name one
CPU's features". It replaces none of that decision's choices. That
decision's words on the five libraries "that no part of the install
uses" read as libraries the install does not require:
[the decision of 2027-01-02](2027-01-02-0210-the-lookups-patch-has-a-mark.md)
says what the patch changes in an archive on a host that holds one.

The routes:

- The regeneration is named in a private checkout and with
  `SPDK_PKG_CONFIG_PATH` naming the refused install's metadata, since
  `regenerate.sh` reads `/usr/local/lib/pkgconfig` without it. The
  script's line holds the install's metadata directory, and the build
  script's text names the variable as the build read it.
- The portable build is named for an x86-64 install that is no
  portable one, with its condition: its install selects a shipped
  record where its flags are that record's. DPDK's configuration can
  add a word to them, as the `-mno-avx512f` it adds where its probe of
  the toolchain fails, so neither text says that the install of that
  build will select a record. A portable install whose flags line no
  record holds is sent to the regeneration and to no portable build,
  and its text says what was found and gives no cause.
- Flags that name no `-mcpu` and no `-march` word are flags that
  `regenerate.sh` refuses. The build script's text names the portable
  build for such an x86-64 install and no route for an AArch64 one;
  `record` stops at such flags by a rule of its own.
- An AArch64 install goes by the machine that its `rte_build_config.h`
  defines, which the CPU guard `crates/spdk-sys/native/cpu.c` asserts,
  and not by the `-mcpu` word of its flags: DPDK's configuration writes
  `-mcpu=neoverse-v1+crypto` for a header of the machine `neoverse-v1`.
  `record` reads the header. An install of `neoverse-n1`, `neoverse-v1`
  or `neoverse-v2` is sent on; one of another machine is told its
  machine and that no route goes on, in each of `record`'s refusals;
  and where the header shows no one definition the routes stand under
  the guard's condition. The build script is handed no header, and its
  text states the condition. The guard stays as it is.
- An install of a target that neither script writes a record of, a
  musl one among them, is told the two targets of the records and sent
  to no script.
- `install.sh record` is named behind a regeneration under its
  condition: the checkout holds the pins, the patch set and the build
  inputs that the install's build recorded, and the install measures as
  its build record says. `record` compares those and no identity of a
  checkout, so an identical checkout records an install that another
  one built.

Three forms were set aside. A check in fact of the last point, a
comparison of the patch digest in the install's `build.txt` with the
checkout's ahead of the line, adds a second holder of what `record`
already refuses by a line of its own. A diagnosis of an unserved target
ahead of the selection of a record belongs to the build script; the
text of the refusal reads the target
and the flags it is handed. A read of the install's header for the
build script's text needs the include root from the build script as
well; the text states the guard's condition in its place.

<!-- figures: bound -->
The probes. The word `lookups` of the tool `native-install` runs each
probe of rows H1 to H3 under a limit of 60 seconds, counted from ahead
of the probe's start. A probe's program leads a process group of its
own, and the word ends that group through the crate's group stop,
`stop_group` of `crates/kestrike-tools/src/process.rs`, at the
program's exit, at the limit and at a signal it records, with a reap
bounded by 10 seconds: a compiler that the program started and waits
on ends with it. A probe that the word does not see exit within the
limit leaves the probes as not run, whatever its exit status. Ahead of
its first probe the word asks the host once whether that stop can hold
a program, by a witness: it forks a child whose only call is its own
end, opens a process descriptor on that child, waits by the child's id
until the child has ended, and asks `waitid` through the descriptor.
The host passes only where that wait reports that the unreaped child
has ended. Where the open is refused, or where the wait fails, answers
`ECHILD`, reports a running child or is interrupted 32 times in a row,
as on a kernel older than Linux 5.4 or under a process policy that
answers a wait through a descriptor with `ECHILD`, the stop would end
ahead of any signal and a probe's compiler would run on, so the word
starts no probe and exits 1. The word reaps the witness on every road,
behind a pass and behind a refusal, and ahead of the answer it sends no
signal to a process group by its number: a witness that has not ended
within 10 seconds gets SIGKILL through its own descriptor. The witness
is the check that `stoppable` of
`crates/kestrike-tools/src/bounded_start.rs` makes ahead of its spawn,
copied into the word's module, since that file and `process.rs` stand
under `frozen_paths` of `chaos/project.yaml` and this change edits
neither. It takes the place of a question that the word asked of its
own process and that read `ECHILD` as the kernel's pass: a host that
answers every wait through a descriptor with `ECHILD` passed that
question, and the stop then sent no signal to the probe the word had
started. The function that starts a probe's program takes the
witness's answer, so no caller of the word's module starts one without
it. The limit does not bound the
start itself, since the call that starts a program returns only once
the program is loaded, and the word holds no supervisor for that call.
A signal that the word records while it waits for the rest of a failed
probe's standard error ends that wait as it ends the wait for the
program. The
build's other reads of the host ahead of the clone stand under no
limit: the versions of the compiler and of the programs the build
starts, and the package queries for the Python module, each started
through the word `cleared`. The word's write of a probe's text cannot
wait on the probe, since a text of at most 4,096 bytes fits the
smallest buffer of a pipe, and a longer header operand is the usage, as
is a library or a package operand that holds a line feed or a carriage
return, which the word's one line of result cannot carry. A probe that
fails is printed with its program, its exit status and the first 512
bytes of what the program wrote on standard error: a link that cannot
write its output exits as a link that finds no library does, so the
line of `build` speaks of failed probes, says that one is not yet a
file the host lacks, says what the lookups decide, and says to install
the package that holds the file for a probe that failed on an absent
file alone.
It says nothing of how far a build on the host would run.

One form was set aside here. A control link ahead of each library's
probe would tell a failed link from a missing library by one more start
of the compiler for each; the program's own words tell it with none.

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
the shipped seven. The duplicate of a shipped record, in the case on a
copy of one, is the eighth record of a set of its own and holds the
shipped record's bytes with another include root alone.
