# 2027-01-02. The C interface's `abi` target reads the build that ships: on AArch64 the release build asserts the committed layout, and a test process reads the library where its build left it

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
Each build of the cache crate for AArch64 Linux evaluates the items, the release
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
case's own, with the compiler's flags stated by the case and not taken
from its caller or from a configuration file. The case holds the patch's
text to the exchange of those two members and nothing else; their
committed rows stand directly behind each other at one width, so the
plant changes those two rows. The release build of a copy under the plant
stops, and the compiler names one row, found by the error's code: the row
of `busy` up to its type, the first of the two, at which the record's
block ends. The release build of a copy without the
plant builds. A check of a copy under the plant with debug assertions on
passes, so a patch that exchanged the members in each build fails the
case. With no assertion in the cache crate the planted copy builds as
well, so the case fails where the block is taken out. A copy is the
workspace's manifest and lock, a link for each crate, and the cache crate
mirrored by links down to the one file the plant changes, which is copied.
On another architecture the case makes no build, asks nothing and prints
one line that says so, and its pass there is no evidence about the release
rows; it holds its condition to the one at the head of
the file of rows on each architecture, so neither changes alone. The
layout pin asks for the shipped library ahead of its own readings, so a
run of that case alone starts the release build that stops at a wrong row.

**What the release build is not held to.** The assertions hold the four
numbers of a row and nothing else. The release build is held to none of
these, and each is left to a later unit:

- A row, on an architecture other than aarch64. The file stands under
  that architecture alone, a release build for another one asserts no
  row, and on x86-64 no case holds the release build to the rows.
- A member's type. A member retyped at an equal width, in the release
  build alone, passes the assertions; the coverage case holds the types in
  the target's own build.
- A further member inside padding. A member that a build setting adds
  where a record's padding stands moves no size, alignment, offset or
  width of a row; the pattern that names each member of a record stands in
  the target's own build.
- The numbers that the header gives to the probes. The table's probes
  print each number as their compiler reads it from the header, and Rust
  reads each in the target's own build. The one value a probe takes from
  the library is the version call's answer, so a release build that
  numbered an outcome or a cause otherwise passes.
- The machine code. A setting that changes it and leaves each record's
  layout passes: what a call does with a record is the boundary's cases'
  to hold.
- A second plant. The one plant is of one record, and the case that
  compares the file is what holds each other row to its line.

The exported names and the version call's answer are read from the
library that ships.

Reason: the layout of a record is a property of one build, and the build a
C caller links is the release build. An assertion that the release build
evaluates is the one reading of the layout that cannot be of another
build.

## The library is read where its build left it, under one lock

Every test target of the crate takes the library through
`crates/kestrike-c/tests/shipped/`, which builds it into a directory that
the runs of one checkout share, where the next run's build can replace it.

**The decision.** The helper takes one lock on a file of that directory:
exclusively from ahead of its Cargo invocation to behind it, and shared
from there until the test process ends. The process reads the file at the
path that the build's own artifact message names, in its place: the
loader's map of both load probes, `readelf`'s dynamic listing and `nm`'s
symbol listing of the `load` target, and each linked probe and listing of
the other targets. No copy stands in for that file. A run that needs to
build waits until each process that reads has ended. The change from the
exclusive lock to the shared one is not one act, and another run can build
in between: the helper holds the named file's device, number, length and
time of change across it and starts again from the exclusive lock where
they differ, three times at most; then it fails and says so.

**What the helper takes from a build.** It reads the messages as strict
UTF-8 and each line whole as JSON, with a reader of its own and no
dependency, and takes the one file of the crate's own `cdylib` target, by
the manifest. That file is `libkestrike_c.so`, lies inside the build's own
directory as an absolute path, in `release` or in `release` below a target
triple's directory, is a regular file, and records that name as its own,
under a tag read in its own column. A program that the helper links
against the library is held to it ahead of its run, by the name it needs
and by the device and number of the file its loader maps.

**The `abi` target's copy is its own.** The symbol pin's digest, its two
listings and the C host's two loads read one copy that the target makes,
as before this change, credited as no reading of the file where the build
left it.

**The two C programs stand in a finished directory.** The `c_client`
target makes a copy of the library and the two programs in a directory of
its call's own, and one rename gives that directory its final name, made
of the digests of the three files; an equal build finds it there and uses
it where its three files are that build's. Each case starts the programs
by that directory's path, and one rename of a link then puts `bundle` to
it, for an operator. Nothing is renamed into a finished directory and
nothing removes one: two builds that finish at one time leave two whole
sets, a run that ends early leaves `bundle` at the set it named, and the
directories stay until the target directory is cleaned.

**What went out.** The helper makes no copy, so the directory of copies,
its mark, its sweep and the two flags of its opens are gone with their
cases: the sweep's refusals stood for a sweep, and where nothing is
removed nothing needs them.

**What the lock does not show.** It proves nothing about a build's inputs:
Cargo finds a build fresh by its own record of them, so where a run
changes an input that the record does not hold, the file is of the earlier
build. And it proves nothing about a writer that takes no lock, as a Cargo
started in the shared directory by hand.

**Three limits.** An exported item's type is held by no build that ships:
the `abi` target types the items in its own build. The map that a linked
probe's preflight shows is of a run of the loader ahead of the credited
one, and the `dlopen` probe is given its path and not held to it. A path
that holds a line feed is not read by the readers of a map, as before.

Reason: a load is evidence about the library that ships only where it is
of the file that the build left, in that file's place, with no other build
there meanwhile.
