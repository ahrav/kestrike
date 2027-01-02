# 2027-01-02. The C interface's `abi` target reads the build that ships: on AArch64 the release build asserts the committed layout, and a test process reads one copy of the library

The library that ships is the release build of `crates/kestrike-c` alone.
Its test target `abi` (`crates/kestrike-c/tests/abi.rs`) measures the
boundary's records and types the exported items in a build of its own, with
debug assertions on. A record whose members change places in the release
build alone passed every case: the release build gave that target its
exported names and its version call's answer, and no layout.

**The decision.** The committed rows stand as constant items in a file of
the boundary in the cache crate,
`crates/kestrike/src/native/hosted/boundary/layout.rs`, beside the records
they measure. The file stands under AArch64, the architecture of the rows,
as its one condition, and the boundary's root names its module under none.
Each AArch64 build of the cache crate evaluates the items, the release
build of the library among them, and they add no symbol. There a build in
which a record's size, its alignment, a member's offset or a member's width
is another than its committed row does not compile. The C crate's root
holds the exported items alone, as it did: the entry of 2026-12-20 in
`docs/DECISIONS.md` that opens "The C boundary's checked code is a module
of the hosted client in the cache crate" holds unchanged, and this decision
adds a file to that module.

**An exported item's type takes no assertion.** A second definition of an
export under a build setting would give the release build another type
than the one the `abi` target reads. The root's closed form, which the
`header` target holds, refuses one: an attribute ahead of an item's export
mark, or behind it, makes the root or an item of another form, and the case
`interface::a_second_definition_of_an_export_under_a_build_setting_is_of_another_form`
plants both. The root is one text, so the items that target types are the
items a build compiles.

**Why the numbers are written out and held by a case.** The rows are
`crates/kestrike-c/tests/abi/layout.aarch64`, a file of the C crate's
tests. A build script that read them would make the cache crate's build
read a file of another crate's tests, and a test's fixture would then
decide whether the product compiles. So the file states each row as a line
of its own, and the `abi` target's case
`pins::the_boundary_s_layout_holds_each_committed_row_and_stands_under_one_condition`
renders the whole file behind its text: the block from the committed file,
and the lines ahead of it, the file's condition and the macro among them,
from a copy of its own. It fails where the file differs from that
rendering by a byte and prints the text as it should stand, and it holds
the root's line for the module to no attribute. A changed row therefore
changes its line in the same change, and a row with no line fails the
case. So does a second condition laid on the file and a macro that asserts
less than the four numbers of a row: neither would stop a build, and the
plant below moves offsets alone. A stale line stops the cache crate's
build ahead of each case, so a writer changes a record, its row and its
line together; `docs/agents/c-interface.md` gives the rule by which a row
gives its line.

**What the plant shows, on AArch64.**
`crates/kestrike-c/tests/abi/plants/two-members-exchanged-in-the-release-build-alone.patch`
exchanges `busy` and `late_results` of the counters' record in a build
without debug assertions alone. Its case makes three private copies of
what the build needs and runs one command on each, into a directory of the
case's own, with the release profile's debug assertions stated by the case
and not taken from its caller. The release build of a copy under the plant
stops, with the row of `busy` up to its type as the failed assertion's
message in the compiler's error. The release build of a copy without the
plant builds. A check of a copy under the plant with debug assertions on
passes, so a patch that exchanged the members in each build fails the
case. With no assertion in the cache crate the planted copy builds as
well, so the case fails where the block is taken out. A copy is the
workspace's manifest and lock, a link for each crate, and the cache crate
mirrored by links down to the one file the plant changes, which is copied.
On another architecture the case builds nothing and asks nothing. The
layout pin asks for the shipped library ahead of its own readings, so a
run of that case alone starts the release build that stops at a wrong row.

**What it does not show.**

- Nothing on an architecture other than aarch64: the file stands under
  that architecture alone, and a release build for another one asserts no
  row.
- No member's type. A member retyped at an equal width, in the release
  build alone, passes the assertions; the coverage case holds the types in
  the target's own build.
- No number of the table of values and no exported name. The symbol pin
  reads the names from the library that ships; the values are read in the
  target's own build and by the two compilers.
- No setting that changes the machine code and leaves each record's layout
  and each item's type: what a call does with a record is the boundary's
  cases' to hold.
- One plant, of one record. The case that compares the file is what
  holds each other row to its line.

Reason: the layout of a record is a property of one build, and the build a
C caller links is the release build. An assertion that the release build
evaluates is the one reading of the layout that cannot be of another
build.

## One copy of the library for the readings of a test process

Every test target of the crate takes the library through
`crates/kestrike-c/tests/shipped/mod.rs`, which builds it into a directory
that the runs of one checkout share. The helper composed the library's
path below that directory and handed out the path. A test process so read
a file that the next run's build could replace: it could report the digest
of one build and the version call's answer of another, and the `abi`
target linked its table against that path behind the copy it had made for
its four other readings. A build under a named target triple, whose file
stands below a directory of the triple's name, was reported as one that
left no library, and so was a path that JSON escapes.

**The decision.** The library's path is the one the build's own artifact
message names. The helper reads each line of the build's messages whole as
JSON, with a reader of its own and no dependency, and takes the messages
of the crate's own `cdylib` target, by their manifest; no path is
composed. The one file those messages name is `libkestrike_c.so`, and it
records that name as its own, or the helper fails ahead of any copy: a
copy under the right name would repair a wrong one and hide it. The build
and the copy are one act: the helper holds one lock on a file of the
shared directory from ahead of the build to behind the copy, and each test
process reads a copy in a snapshot of its own, the `abi` target's table
among its readers. A program that the helper links against the copy is
held to it ahead of its run, by the name it needs and by the device and
number of the file its loader maps: a run path does not say which file
answers a call.

**The lock holds two runs of one checkout apart.** A run that waits for
the lock builds behind the run that holds it. The file a run copies is
therefore the one its own Cargo invocation named, as that invocation built
it or found it fresh, and no other run that takes the lock writes there
between that build and that copy. Behind the copy a later build changes no
reading. A process takes a lock on its copy before the build's lock is let
go. A later run removes, under the build's lock, each snapshot that no
process holds: a directory under a name of the helper's own form that
carries the helper's mark, of which it removes the library, the mark and
then the directory. What else stands below the directory of copies stays,
a file that something else left in a snapshot among it, and so does a
snapshot of which one reading fails. The sweep follows no link and waits
on no file: the directory of copies is a directory of its own, and the
lock's file and a snapshot's library are opened as regular files, with no
link followed.

**The two C programs stand in a bundle of their own.** The `c_client`
target placed the service and the reload host in its process's snapshot,
where the next run's sweep took them, or their library, away. It now
leaves them with that copy of the library, under a second name of the
one file, in the directory `bundle` of the shared directory, beside the
directory of copies, which is the one place the sweep looks below. The
bundle so stands behind the run for an operator, and the next run of that
target puts its own three files in the place of the three, each by one
rename. Two runs of the target in one checkout at the same time are not
held apart there: a program the earlier one starts behind the later one's
renames is the later one's file, with the later one's library beside it.

**What the lock does not hold off.** A writer that builds into the shared
directory without the lock, as a Cargo started there by hand. Two
checkouts build into two directories and take two locks, as before. Where
two runs give Cargo variables that Cargo's own freshness does not tell
apart, the second run's copy is of the first run's build.

Reason: a digest, a symbol listing, a load and a link are evidence about
one library only where all four read one file, and a path into a
directory that another run builds into names no one file.
