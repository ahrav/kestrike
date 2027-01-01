# 2027-01-01. A gated start leaves exactly one record on its instant, bound to its start record

This file replaces in part the entry of 2026-12-15 of [Decisions](../DECISIONS.md)
that opens "The gated `start` takes the instant of a crash exercise in
`KESTRIKE_CELL_INSTANT` and hands it to its owner's unit", in what it says of the
armed record. Where this file and that entry differ, this file holds. Paths are
under `crates/kestrike/src/storage/device/spdk/hardware_tests/`. The file says
what was decided and why. The code holds each rule, and `gated/guide.md` states
the commands.

**The record names its start.** `cell-armed.<ordinal>` states `started`, the
SHA-256 of that start's own record, as the record of a takeover's form does
(`gated/takeover/form.rs`), by the same reader (`launched` of
`gated/reading.rs`) and with the same refusal where the two differ. The
record's form number is its own and rose to 2, so a reader refuses a record of
the form before it as one of another form. Reason: a start behind a wipe that
left the record draws the same ordinal again, and a record that stated its
run, cycle and ordinal alone was then taken as the later start's.

**A start that was given no instant says so.** The owner's entry of a gated
start lodges exactly one record on the start's instant, under the owner lock
and ahead of its tenure record: the armed record, or `cell-given.<ordinal>`,
which states the start's digest and nothing else. The owner's entry is the
one writer of the two: `start` reads the armed record of the start that its
own launch made, behind that launch, and writes none. Reason: an absent armed
record read as "no stream", so a later start with no stream was accepted
behind a start that streamed and had lost its record, and a later start with
that start's own stream was refused.

**Each reader that concludes from the record asks for the one that stands.**
A reader that holds or can read the accepted open of a gated start, and that
concludes something from what the start was given, reads that start's one
record (`given_to` of `gated/instants.rs`) and refuses a start that left
neither or both. These are the stream check of `start`; the crash exercise's
`reuse`; its `check`, for the start it judges, for an interrupted start and
for each earlier start that holds the reservation of a cut pass; the look of a
refused open behind `late`; the check of the reading exercise, for each
accepted start of its cycle, beside its refusal of a crash exercise's records;
and the zone loop's bound of the tenure's log. Reason: each of them took an
absent armed record for "no instant". A stream that ended whole and lost its
record was handed the standing verdict, an interrupted start that lost it was
judged as a plain restart's, and a cut pass of a tenure of `late` that lost it
withheld nothing. A judged start that left no record on its instant, or both,
ends the cycle as no result ahead of the grading, also where the history
holds a miss: what that start was given can explain the miss, so the miss is
not proven. The check of the reading
exercise refuses an armed record that its look at a start reads, by that
record's name, as its listing does: the record can come to stand between the
two looks. A record that is required and a record that is read are two
things: `fill` and `settle` hold no open and read the armed record where it
stands, and conclude nothing from its absence but that they were given no
instant to serve.

**What the new record is not.** `cell-given` is no mark of a crash exercise:
a plain start leaves it, so it does not join `CRASH_KINDS`, and the reading
exercise's check does not refuse a cycle for it. It is written ahead of the
tenure record, so it shows no entered tenure: it joins neither the cell's
`OWNED` nor the kinds that the lookup of an earlier start counts. No file
under `cell/` changes, and no record that stood before carries the word.

**Whose open asks for the record.** The reader asks only where the start's
open record names the cache's own owner. The fixture owner lodges
neither record, and nothing holds the starts of one state directory to one
owner, so behind its open no record is required and the start reads as it did:
given no instant, or what an armed record at its name states. The owner of a
returned host's start enters by another command and lodges neither record
either. Its open is refused in every sound cycle, and a refused open is asked
for no record; where such an open is accepted, a later start of that
directory is refused for the absent record.

What brings the question back: a step list in which a gated start stands
behind an accepted open of a gated owner that entered by another command than
`gated::commands::owner`.

**Limits.**

- `started` holds a record to the bytes of its start's record and to no more.
  A start record states no identifier of its launch, so two launches whose
  start records read alike to the byte, the same boot, ordinal, settings and
  clock reading behind a partial wipe, are not told apart.
- Behind the fixture owner's accepted open the armed record's name is still
  read. A fixture owner's start beside an armed record of another launch is not
  told from one that was given it, and the next gated start refuses the foreign
  digest.
- Two `start` commands that overlap ahead of the lifecycle's lock are not
  held apart here: the stream check reads the start history, and `start` reads
  the directory's last start and takes the start behind it for its own, both
  ahead of the launch's lock. So a start that another start overtakes there
  can launch behind a stream that it did not read, or look for the record of a
  start that is not its own. The commands of a cycle are sent one behind the
  other, and each run's log is held to that.
- A record on the judged start's instant that stands and does not read is no
  lost record. Behind an interrupted start the crash exercise's `check` names
  it beside a miss that its rules count, and ends the cycle as no result only
  where the start left neither record, or both. So a disk that fails under
  the record can end a sound cycle as a failure, and never a bad one as a
  pass.
