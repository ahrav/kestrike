# 2026-12-31. `red-green` opens a leg's artifact with no wait for a writer and reads a leg's evidence within a bound

`evidence` of `crates/kestrike-tools/src/red_green/evidence.rs` opens a
leg's `artifact.json` through `open_regular` of
`crates/kestrike-tools/src/ownership.rs`, the crate's opener, and reads
each of the leg's three files one byte past a bound at the most: the
artifact within 16 MiB (`ARTIFACT_BYTES`) and each attempt output
within 64 MiB (`OUTPUT_BYTES`). Both numbers stand once, in
`crates/kestrike-tools/src/red_green/runner.rs`, beside the runner's
exit codes and verdicts.

Reason: the artifact was opened by a plain open and read to its end. A
FIFO at its name held the command until a writer came, under no
deadline of the tool, and the function's own text said so. The three
files stand in a directory that the leg's runner and the test it runs
can write, each was taken whole at any length, and the readings of a
leg hold all three in memory together.

The bounds are the reader's rule: they guard the memory of the command
that reads a leg and say nothing of what a run may write. The runner
writes its record and an attempt's standard error with no cap. It reads
an attempt's standard output alone within the same 64 MiB, and ends as
a rejected input past it only where the attempt reaches the judgment of
its standard output: an attempt that its watchdog ends first is not
read. So a leg whose record or whose standard error passes its bound is
unreadable here though its runner reported a verdict. The 16 MiB are
what a reader accepts of the record, the plant runner among them, and
no length that a writer keeps: the record holds the run's environment
and each attempt's summary at any length.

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
- An `artifact.json` on which another process holds a write lease is
  unreadable at once, with the open's `EWOULDBLOCK`, where the open
  waited for the lease's holder. An open for reading is refused under a
  write lease alone; a read lease lets it through. The attempt outputs
  keep their second open, which waits for a write lease to break.
- An `artifact.json` longer than 16 MiB and an attempt output longer
  than 64 MiB are unreadable, `<path>: longer than <bound> bytes`, and
  no part of such a file is searched or hashed. A red base or a green
  head with such a file is refused for its missing evidence, where it
  was judged. A leg whose test wrote more than 64 MiB to standard error
  is such a leg: its runner reads no standard error, reported its
  verdict, and the leg is refused here.
- One file past its bound costs the receipt the leg's two other files
  as well, as every unreadable file of a leg does: the leg's evidence is
  one error, which names that file's path, and the receipt holds no
  path and no SHA-256 of the leg's artifact and no SHA-256 of an attempt
  output, also where those read well.
- A file of exactly its bound reads as before.

What stays open: one open of the three files still waits by name. An
attempt output is opened first with no wait. Where that open fails with
`EWOULDBLOCK` and the status of the path shows a regular file, as under
another process's write lease, a second open of the same name waits for
the lease to break. A FIFO put at that name between the status and the
second open holds the command until a writer comes, under no deadline
of the tool. The artifact's open and an output's first open wait for no
writer.

The two numbers stood in modules that the crate builds on Linux alone:
the record's bound as `LOG_BOUND` of
`crates/kestrike-tools/src/plants/proof_log.rs`, the output's as
`OUTPUT_BYTES` of `crates/kestrike-tools/src/test_run/run.rs`. The
modules of `red-green` and of the quarantine lane are declared for
every system, and a module declared for every system names none that
is built on Linux alone. So the numbers moved to the runner's contract
in `red_green/runner.rs`, which is declared for every system and from
which the runner's own module already takes its exit codes, and the
two older constants are those numbers under their modules' names. The
crate as a whole does not build on a system other than Linux today, for
errors in files of other tools; these readers add none to them. The
cases of the bounds build on Linux alone, as the helpers they take from
the host module's cases do.
