# 2027-01-02. The C interface's `abi` target reads the build that ships: the release build asserts the committed layout, and a test process reads one copy of the library

The library that ships is the release build of `crates/kestrike-c` alone.
Its test target `abi` (`crates/kestrike-c/tests/abi.rs`) measures the
boundary's records and types the exported items in a build of its own, with
debug assertions on. A record whose members change places in the release
build alone, or an exported item with a second definition there, passed
every case: the release build gave that target its exported names and its
version call's answer, and no layout.

**The decision.** The committed rows and each call's type stand as constant
items in a module of the library, `crates/kestrike-c/src/assertions.rs`,
which the crate's root names under no condition. Every build of the crate
evaluates them, the release build among them, and they add no symbol. On
aarch64 a build in which a record's size, its alignment, a member's offset
or a member's width is another than its committed row does not compile, and
on every target one in which an exported item's type is another than its
call's. No line of the cache crate changes.

**Why the numbers are written out and held by a case.** The rows are
`crates/kestrike-c/tests/abi/layout.aarch64`, a file of the crate's tests.
A build script that read them would make the library's build read a file
of its tests, and a test's fixture would then decide whether the product
compiles. So the module states each row as a line of its own, and the `abi`
target's case
`pins::the_module_of_assertions_holds_each_committed_row_and_each_call_of_the_table`
renders the whole module behind its module text: the rows' block from the
committed file, the calls' block from its table's `CALLS`, and the lines
ahead of the blocks, the two macros among them, from a copy of its own. It
fails where the module differs from that rendering by a byte and prints
the text as it should stand. A changed row
therefore changes its line in the same change, and a row or a call with no
line fails the case. So does a second condition laid on a block and a
macro that asserts less than the four numbers of a row: neither would stop
a build, and the plant below moves offsets alone. The `header` target's
rule on the root's form holds
the module's line in the root, so a root that drops it, or sets it under a
condition, fails there.

**What the plant shows.**
`crates/kestrike-c/tests/abi/plants/two-members-exchanged-in-the-release-build-alone.patch`
exchanges `busy` and `late_results` of the counters' record in a build
without debug assertions alone. Its case builds two private copies of what
the build needs with the release command, each into a directory of the
case's own: the copy under the plant stops, with the row of `busy` as the
failed assertion's message, and the copy without it builds. With no
assertion in the crate the planted copy builds as well, so the case fails
where the rows' block is taken out. The copy is the workspace's manifest and lock, a link for each
crate, and the cache crate mirrored by links down to the one file the plant
changes, which is copied.

**What it does not show.**

- Nothing on an architecture other than aarch64: the rows' block stands
  under that architecture alone, and a release build for another one
  asserts each call's type and no row.
- No member's type. A member retyped at an equal width, in the release
  build alone, passes the assertions; the coverage case holds the types in
  the target's own build.
- No number of the table of values and no exported name. The symbol pin
  reads the names from the library that ships; the values are read in the
  target's own build and by the two compilers.
- No setting that changes the machine code and leaves each record's layout
  and each item's type: what a call does with a record is the boundary's
  cases' to hold.
- One plant, of one record. The case that compares the module is what
  holds every other row to its line.

Reason: the layout of a record is a property of one build, and the build a
C caller links is the release build. An assertion that the release build
evaluates is the one reading of the layout that cannot be of another
build.

## One copy of the library for every reading of a test process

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
message names, decoded as JSON writes a string; no path is composed, and
no dependency is added for the reading. The build and the copy are one
act: the helper holds one lock on a file of the shared directory from
ahead of the build to behind the copy, and each test process reads a copy
in a directory of its own, the `abi` target's table among its readers.

**The lock holds two runs of one checkout apart.** A run that waits for
the lock builds behind the run that holds it. The file a run copies is
therefore the one its own Cargo invocation named, as that invocation built
it or found it fresh, and no other run writes there between that build and
that copy. Behind the copy a later build changes no reading. A process
takes a lock on its copy before the build's lock is let go, and a later
run removes, under the build's lock, each copy that no process holds, so
the copies of a checkout's runs do not pile up and a running process keeps
its own.

**What the lock does not hold off.** A writer that builds into the shared
directory without the lock, as a Cargo started there by hand. Two
checkouts build into two directories and take two locks, as before. Where
two runs give Cargo variables that Cargo's own freshness does not tell
apart, the second run's copy is of the first run's build.

Reason: a digest, a symbol listing, a load and a link are evidence about
one library only where all four read one file, and a path into a
directory that another run builds into names no one file.
