# 2027-01-01. Two test targets of one crate hold the C interface's layout and exported names

`crates/kestrike-c` holds the layout of the header's records and the
exported names of the library that ships in two test targets: `abi`
(`crates/kestrike-c/tests/abi.rs`) and `c_abi`
(`crates/kestrike-c/tests/c_abi.rs`). `abi` stays the pin and stays as it
is; [the C interface's guide](../agents/c-interface.md#changing-the-interface)
states what it holds. This entry states what `c_abi` is for.

**What `c_abi` reads.** For the layout it reads the header alone, through
a C program. Its records cases compile
`crates/kestrike-c/tests/c_abi/records.c`, a C11 program that includes
`crates/kestrike-c/include/kestrike.h`, names each record and each
member, and prints one row for each. The program holds no number: the
compiler gives each size, alignment, offset and width, and selects each
member's type among the types the program lists. For the names it reads a
list. Its exports cases hold the defined dynamic symbols of the library
that ships equal, in both directions, to `DECLARED` of
`crates/kestrike-c/tests/c_abi/exports.rs`, which is copied by hand from
the header's prototypes.

**What it shares with `abi`.** Three things: the committed rows,
`crates/kestrike-c/tests/abi/layout.aarch64`; the stored plants under
`crates/kestrike-c/tests/abi/plants`; and the module
`crates/kestrike-c/tests/shipped/mod.rs`, through which each test target
of the crate builds the library that ships and runs a command. It
compiles nothing of `tests/abi.rs` and reads nothing else under
`tests/abi/`: not the probe, not the readers of a row and of the header's
text, not the list of the Rust records' members and not the list of
exported names. For `c_abi` the shared module builds the library whose
symbols the exports cases list, runs the compiler, the program, `nm`,
`git` and Cargo and fails on a status other than 0, names the crate's
directory and claims each case's scratch directory. It reads no layout
and names no export. A fault of that module is one that both targets
share, as a library other than the one that ships or a failed command
read as a pass would be: `c_abi` does not stand apart from `abi` there.

**The fault it is there for.** `abi` compares what its probe prints with
its own tables, the list of the Rust records' members and the committed
rows, and a change of a member changes the probe, that list and the rows
together. A mistake that the probe and those tables hold alike leaves
them equal, and `abi` passes. The program of `c_abi` was written from the
header's text by another hand and holds no copy of the probe or of that
list, so it takes no such mistake from them: where, on AArch64, its
reading of the header gives another row than the committed one, its case
fails.

**What it does not catch.**

- A record that the program does not name. The program prints no row for
  it, and `c_abi` fails only where the committed rows hold one.
- A member that changes no printed row, as one that the program does not
  name and that takes bytes which were padding.
- A prototype added to the header alone. The exports cases read no
  prototype: they compare the library's symbols with `DECLARED`.
- A changed row on an architecture other than AArch64. The tree holds one
  file of committed rows, an AArch64 build's, and on another architecture
  the records cases compare no compiled row with it.

**Why it is a target of its own.** A test target is a crate of its own,
so `c_abi` can name no item of `tests/abi.rs`. What the two share is what
both name by a path, and a later change that makes `c_abi` lean on the
probe, a reader or a table of `abi` has to add such a path. Folded into
`abi` as a module, its cases would stand in one crate with those items and
could call them as any case of that target does, and the two checks would
then share the mistakes that the second is there to find.

Reason: the layout and the names are what a C caller's compiled program
depends on, and a fault that one check's parts share is one that check
cannot show. A second check is worth its cases only while it is written
and kept apart from the first.
