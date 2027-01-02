# 2026-12-31. A run opens no file for writing with a wait and reads its steps' outputs within a bound

A run of `crates/kestrike-tools/src/test_run/` opens each file it
writes in its directory through one open, `output` of
`crates/kestrike-tools/src/test_run/supervise.rs`: a step's two
outputs and a case's two transcripts, which `truncated` makes, and the
record `artifact.json`, which `Run::save` writes. The open waits for no
reader of a FIFO and gives a regular file alone. It follows no link at
the name, but for one spelling: `/proc/self/fd/<number>`, the path of
one of the descriptors this process holds, which it follows and holds
to a regular file. The flags end two waits, for a FIFO's other end and
for the holder of a lease on the file, a read lease or a write lease;
they set no deadline on a filesystem's
or a device driver's own open, and what stands at the name is read
from the opened descriptor, behind the open. The fault controller's
open of its case log, `open_case_log` of
`crates/kestrike-tools/src/fis_controller/run.rs`, holds the same
rule. The run reads the outputs it judges through the lane's one
opener and within a bound, `read` of
`crates/kestrike-tools/src/test_run/run.rs`: 64 MiB (`OUTPUT_BYTES`)
of a probe's output, of the metadata step's, of the build's and of an
attempt's standard output, and 1 MiB (`LISTING_BYTES`) of a listing.

Reason: every case of a role runs as the lane's user with the role's
run directory writable, and a transcript's name is made of the case's
name. An earlier case, or a leftover of an earlier run, could put a
FIFO at a later case's transcript name, and that case's start then
waited in the open, ahead of the spawn and so ahead of every deadline.
A link there sent the lane's truncation and the case's output to the
file it names. The run's read of a step's output waited the same way
and took a file of any length whole.

`truncated` takes its caller's path. The public `supervise` of the
run's module and a `Start` of the lane's supervision pass on the paths
they were given. Each command of the crate that reaches them hands in
names it composed, in a directory the run made by an exclusive `mkdir`,
or, as the row judge does, the path of its own descriptor of a file it
made; the save composes the record's
name in the run directory. So in a run of one of the crate's commands
an entry at such a name that is no regular file, a link among them,
was put there behind the directory's making, and is refused.

What a user reads differently, for the hardware lane and for the tool
`reproduce-test` alike, which share the module:

- A FIFO with no reader at an output's, a transcript's or the record's
  name fails the open at once, where the tool waited: `the artifact
  directory refused <path>: No such device or address (os error 6)` as
  a rejected input, `save: <path>: ...` for the record, and the
  controller's system error for its case log.
- A FIFO with a reader and a device there are refused by what the
  descriptor is, where the tool wrote into them. A socket there fails
  the open itself, as it did.
- A link there is refused, where the tool truncated its target. One
  path is opened with no refusal of a link: `/proc/self/fd/<number>`,
  the path of one of the descriptors this process holds, which the row
  judge (`child` of
  `crates/kestrike-tools/src/verify_receipts/row_workspace.rs`) hands
  the supervisor for a stream's file that it made itself, new, so that
  no name can be put in the file's place. That path is the kernel's
  link to the file the descriptor names; the open follows it and holds
  what it opens to a regular file, as for every path. The rule gives
  up the refusal of a link for that spelling alone. It takes `/proc`
  for the kernel's own: the listing of this process's descriptors
  holds the descriptors this process holds, whether it opened,
  inherited or received them, and nothing written into a run's
  directory puts an entry there. `own_descriptor` reads the spelling
  and no descriptor, so the caller answers for what its descriptor
  names. Every other spelling of a descriptor's path,
  `/dev/fd/<number>` and `/proc/<pid>/fd/<number>` among them, keeps
  `O_NOFOLLOW` on its last component: it is a link at a name and is
  refused.
- A file there on which another process holds a lease fails the open
  at once with `EWOULDBLOCK`, where the open waited for the lease's
  holder.
- A step's output that is no regular file when the run reads it, and
  one longer than its bound, is the step's fault, `<step>: <path>: the
  entry is no regular file` and `<step>: <path>: longer than <bound>
  bytes`, and no part of a longer output is judged. For
  `reproduce-test` that ends the run as a rejected input; an attempt
  that prints more than 64 MiB to standard output ends it that way
  where the attempt reaches the judgment of its standard output, where
  the output was judged whole. An attempt that its watchdog ends first
  is not read.
- An output's path at which the opener finds no entry reads the
  sentence of a missing file, a link to itself and a path through a
  file among them, where the plain read gave the kernel's own sentence
  for each.
- `O_NONBLOCK` stays set on the open file description that a child
  inherits as its standard output or error. The descriptor names a
  regular file then, which reads and writes the same with the flag.

The 64 MiB are the number the lane reads of a case's transcript, of
which each of these outputs is the like: the transcript of one
supervised child. The 1 MiB are the lane's number for its own listing
of a case; the constant stands once, in the run's module. Both guard
the run's memory and are no model of a run.

This replaces two limits of the entries of 2026-12-30 in
[Decisions](../DECISIONS.md). In the entry that opens "The hardware
lane's tools make four reads of a run's files": the words from "Three
opens for writing still wait for a reader where a FIFO stands at the
name" to "a cure of them with their cases is a change of its own". In
the entry that opens "The hardware lane, its judge and the fault
controller read three files of a run within a byte budget each": the
words "The run's own steps read their outputs with a plain read and no
bound", with the sentence that names `probe`, `metadata` and `build`.
