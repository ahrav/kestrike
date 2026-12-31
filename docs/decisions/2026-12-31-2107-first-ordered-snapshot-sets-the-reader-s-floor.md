# 2026-12-31. The segment reader's first ordered snapshot sets its floor on every host

This file replaces in part the entry of 2026-12-28 of
[Decisions](../DECISIONS.md) that opens "The segment reader does not trust the
last snapshot that a reading found ahead of the clock". Where this file and
that entry differ, this file holds. The reader is `Reader` of
`crates/kestrike/src/storage/portable/segment_v2.rs`.

**The rule.** A reader sets its floor at the clock bracket of the first
reading that judges an ordered snapshot, on a host with no recorded writer as
on one that admits its writer: `Reader::new` starts `admitting` as `true`,
whatever `Host::writer` reads. The reader trusts only a snapshot whose `as_of`
lies at or after that floor. Until an ordered snapshot is judged, the floor
stands at the bracket that construction takes, where it decides only the cause
that an unordered snapshot reports.

**Reason.** Construction takes a clock bracket and reads no segment. On a host
with no recorded writer the floor stood at that bracket until an attempt read
unordered. A body that stood in the segment at construction, dated a little
ahead of it, passed that floor: where the reader's first attempt ended past
the body's `as_of`, no attempt found the body ahead of the clock, the reader
kept no pair, and the body read trusted with no update of the writer behind
the reader's construction. An owner's planned restart gives its reader that
history: `clocks` of `crates/kestrike-aws/src/bin/kestrike-owner/run/clock.rs`
opens it ahead of the attachment's wait and reads it first behind that wait.
A reading is the reader's first read of the segment, so a floor at a reading
stands behind every body that the segment held before it.

**Cost.** One more publication of the daemon stands ahead of a reader's first
trusted reading on x86-64, as one already did on AArch64: the first reading of
every reader sets the floor and is trusted by none. A start that waits
(`SegmentV2::open_waiting`) reads again 10 ms apart and takes the daemon's
next publication. A caller that takes one reading of a fresh reader gets no
trusted reading: the two modes of one reading of `kestrike-inspect
clock-probe`, `--no-wait-bound` and `--wait-ms 0`, print that reading as
untrusted on x86-64 as on AArch64, and a run under `--wait-ms 0` does not end
0. The probe's code is unchanged; the runbooks give `--wait-ms 0` to no run,
and the line behind `blocked` passes nothing.

**The limit it replaces.** Of the limits of the entry of 2026-12-28, the one
that reads "a snapshot whose `as_of` lay ahead of the clock when the reader set
its floor, at construction, at a detected suspend or at the admission of a
writer, and that no reading read while it was ahead, is judged by its `as_of`
alone". No body passes a floor set at construction any more. The limit now
reads: a snapshot whose `as_of` lay ahead of the clock when the reader set its
floor, at its first ordered snapshot, at a detected suspend or at the first
ordered snapshot behind an unordered attempt, and that no reading read while
it was ahead, is judged by its `as_of` alone. The reading that sets the floor
judges the snapshot that an attempt read, so the limit is left with a body
that took that snapshot's place in the segment while each attempt of that
reading failed, and with a body that no attempt read ahead of a detected
suspend. The entry's other statements stand.

**The cases.**
`a_body_that_stood_at_construction_is_trusted_at_no_first_reading_with_or_without_a_recorded_writer`
of `segment_v2_tests.rs` holds the rule on both kinds of host: a body dated 35
ms behind construction and first read 1 s behind it reads `NoWriterUpdate`, an
update dated 1 ns below that reading's bracket reads the same, and one dated
at it is trusted. The cases that took trust at a reader's first reading take
it behind one: over the scripted host through `reader_over`, and over a real
file through `Live::updated`, whose update goes in through a shared mapping
that stored before the reader opened, since a write call moves the file's
status-change time.

**Limits.** No x86-64 host ran the change. The case
`the_production_reader_trusts_a_fresh_segment_on_the_host_clocks` compiles on
x86-64 alone, and the x86-64 arm of the inspector's case
`a_fresh_segment_with_an_equal_marker_ends_0_on_x86_64_and_1_by_the_writer_s_order_on_aarch64`
runs there alone.
