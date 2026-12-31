# 2026-12-31. `red-green` reads a leg's evidence with no wait for a writer and within a bound

`evidence` of `crates/kestrike-tools/src/red_green/evidence.rs` opens a
leg's `artifact.json` through `open_regular` of
`crates/kestrike-tools/src/ownership.rs`, the crate's opener, and reads
each of the leg's three files one byte past a bound at the most: the
artifact within 16 MiB (`LOG_BOUND` of
`crates/kestrike-tools/src/plants/proof_log.rs`) and each attempt
output within 64 MiB (`OUTPUT_BYTES` of
`crates/kestrike-tools/src/test_run/run.rs`). Each number stands once,
at the constant that held it already, and `evidence` names it there.

Reason: the artifact was opened by a plain open and read to its end. A
FIFO at its name held the command until a writer came, under no
deadline of the tool, and the function's own text said so. The three
files stand in a directory that the leg's runner and the test it runs
can write, each was taken whole at any length, and the readings of a
leg hold all three in memory together. A file past its bound was not
written by the run it claims to record. The runner's record of one
attempt holds under 64 KiB, and the plant runner reads the same record
within the same 16 MiB. The runner reads an attempt's standard output
within the same 64 MiB and ends as a rejected input past it, so a leg
that reports a verdict wrote no longer one; the standard error is the
other transcript of the same child.

What a user of `red-green` reads differently:

- An `artifact.json` that is a FIFO makes the leg's evidence unreadable
  at once, `<path>: the entry is no regular file`, where the command
  waited for a writer and took what it wrote. A directory, a socket and
  a device there read the same sentence, where a directory and a socket
  gave the system's error and a device was read.
- An `artifact.json` at which the opener finds no entry reads the
  sentence of a missing file, a link to itself and a path through a
  file among them, where the plain open gave the kernel's own sentence
  for each.
- An `artifact.json` on which another process holds a lease is
  unreadable at once, with the open's `EWOULDBLOCK`, where the open
  waited for the lease's holder. The attempt outputs keep their second
  open, which waits for a lease to break.
- An `artifact.json` longer than 16 MiB and an attempt output longer
  than 64 MiB are unreadable, `<path>: longer than <bound> bytes`, and
  no part of such a file is searched or hashed. A red base or a green
  head with such a file is refused for its missing evidence, where it
  was judged.
- A file of exactly its bound reads as before.

Two constants are named from another module than their own and keep
their values: `LOG_BOUND` is `pub(crate)` and stands in the list of
`crates/kestrike-tools/src/plants/mod.rs`, and `OUTPUT_BYTES` is
`pub(crate)` and stands in the list of
`crates/kestrike-tools/src/test_run/mod.rs`.
