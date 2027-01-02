# 2026-12-31. The segment reader's first ordered snapshot sets its floor on every host

This file replaces in part the entry of 2026-12-28 of
[Decisions](../DECISIONS.md) that opens "The segment reader does not trust the
last snapshot that a reading found ahead of the clock". Where this file and
that entry differ, this file holds. Its rule also overrides one statement each
of two other entries of that page, which stay as written: in the entry of
2026-12-20 that opens "No case that starts the built probe shows its trusted
reading", the reason that the writer's update "falls between its construction
and its reading" and the unit case's procedure that follows from it no longer
hold, since the update must fall at or behind the floor that the reader's
first judged ordered snapshot sets and the unit case's reader takes that first
reading before the case stores the fresh body through a shared mapping; and in
the entry of 2026-12-21 that opens "The clock probe opens its two inputs
itself", the reason that `--wait-ms 0` "could end 0 behind a writer's update"
no longer holds, since that one reading is its reader's first and is trusted
on neither target. The reader is `Reader` of
`crates/kestrike/src/storage/portable/segment_v2.rs`.

**The rule.** A reader sets its floor at the clock bracket of the first
reading that judges an ordered snapshot, on a host with no recorded writer as
on one that admits its writer: `Reader::new` starts `admitting` as `true`,
whatever `Host::writer` reads. The reader trusts only a snapshot whose `as_of`
lies at or after that floor and, behind a detected suspend, after the bracket
that showed it, and no reading trusts the generation and body whose judgment
set the floor while the reader keeps that pair. Until an ordered snapshot is
judged, a provisional floor stands at the first bracket that succeeds,
construction's where that one does, or one nanosecond after a later one that
shows a suspend, and it decides only the cause that an unordered snapshot
reports.

**The pair that set the floor.** The reader keeps the generation and body of
the ordered snapshot whose judgment set the floor, in its field `floored`,
beside the pair it last found ahead of the clock, which stays as it is. No
reading trusts the kept generation and body while the reader keeps them: not
the reading that set the floor, and not a later one. The floor is the second
monotonic sample of the bracket that judged the pair, or one nanosecond after
that sample where a bracket with that second sample has shown a suspend. A
pair that its attempt did not find ahead of the clock is dated at or below
that floor, and at it where the floor is that sample and the closing sample of
the attempt and both samples of the bracket equal the pair's `as_of`: the
floor alone then passes a body that stood in the segment before the reading.
The verdict refuses the pair at the check that refuses the pair found ahead,
and each earlier cause comes first. The cause is `NoWriterUpdate`, also behind
a shown suspend where the pair is dated at the second monotonic sample of the
bracket that last set the floor; it is `Suspended` where a bracket has shown a
suspend and the pair is dated before that sample or is also the pair last
found ahead of the clock. The floor is not raised: another update dated at the
floor, one that differs in its generation or in one field of its body, passes
the floor's check, and each other check still judges it.

The refusal lasts while the reader keeps the pair. A later reading puts
another pair in its place only where it sets the floor over an ordered
snapshot: the first reading that judges one behind an attempt that was
unordered or read a wiped header. That reading keeps the generation and body
it judges, and the earlier pair is judged by its `as_of` against the new floor
if it returns, unless it is also the pair last found ahead of the clock. An
unordered attempt alone keeps the pair. A reading behind a detected suspend
keeps it as well, unless that reading also sets the floor over an ordered
snapshot: the bracket that shows the suspend moves the floor to one nanosecond
after its second monotonic sample and replaces no pair, and the pair then
reads `Suspended` where it is dated before that sample and `NoWriterUpdate`
where it is dated at it.

**Behind a detected suspend.** The bracket that shows a suspend moves the
floor to one nanosecond after its second monotonic sample, so behind it the
reader trusts only a snapshot whose `as_of` lies after that sample. A reading
that sets the floor over an ordered snapshot never lowers the floor: it takes
the later of the floor that stands and its bracket's second sample, so the
floor that a suspend set stays where a bracket with the same second sample
also judges the snapshot that sets the floor. Where no bracket with that
second sample has shown a suspend, the floor that such a reading sets is that
sample, as before, and another update dated at it passes the floor's check,
and each other check still judges it. The reason: a
body dated at exactly that sample can have stood in the segment ahead of the
suspend, where the reader can have read and trusted it. With the floor on the
sample itself the same bytes read trusted behind the suspend with no update of
the writer, where a refusal is due; on a host that admits its writer the
reader's held sample gave that answer with no read of the segment. A reading
that sets the floor over an ordered snapshot at such a bracket would put the
floor back on the sample, so it keeps the later floor. A reading trusted
behind a suspend therefore rests on a publication dated after the bracket that
showed the suspend. The cost: an update that the writer stamps at exactly that
sample behind the resume is refused, with the cause `NoWriterUpdate`, and the
writer's next publication is judged like any other.
`behind_a_detected_suspend_only_a_snapshot_dated_after_the_bracket_that_showed_it_is_trusted`
of `segment_v2_tests.rs` holds the rule on both kinds of host, from the held
sample and behind a new attempt, and
`a_reading_that_sets_the_floor_at_a_bracket_that_shows_a_suspend_leaves_the_floor_after_that_bracket`
holds that the reading which shows the suspend and sets the floor leaves the
floor after its bracket.

**The cause of a refusal behind a detected suspend.** The floor's check names
`Suspended` where a bracket has shown a suspend and the snapshot is dated
before the second monotonic sample of the bracket that last set the floor, or
is the pair last found ahead of the clock. Every other refusal of that check
reads `NoWriterUpdate`. Behind a shown suspend those are a snapshot dated at
exactly that sample, which the floor one nanosecond after it refuses, and the
pair whose judgment set the floor where it is dated at that sample. Every
bracket that showed a suspend took its second sample at or before such a date,
and a body stamped at the second sample of the bracket that showed the suspend
can have been written on either side of it, so the cause names no suspend. The
reader keeps that sample beside the floor in its bracket chain, as `set_at` of
`Chain`: the bracket that shows a suspend and the reading that sets the floor
over an ordered snapshot each write it.
`behind_a_detected_suspend_an_update_stamped_at_the_second_sample_of_the_bracket_that_showed_it_reads_no_writer_update`
holds the cause of an update stamped at that sample and stored behind the
resume,
`behind_a_detected_suspend_the_body_that_set_the_floor_at_its_own_date_reads_no_writer_update`
the cause of the pair that set the floor, at the reading that sets it and at
the next, and
`behind_a_detected_suspend_a_snapshot_trusted_ahead_of_it_and_the_pair_found_ahead_read_suspended`
the two refusals that keep `Suspended`, each on both kinds of host.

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
every reader that judges an ordered snapshot sets the floor and is not
trusted, and the generation and body it judges are trusted by no reading while
the reader keeps the pair. A start that waits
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
that took that snapshot's place in the segment behind that attempt's last read
of it and ahead of the floor's bracket, and with a body that no attempt read
ahead of a detected
suspend. The entry's other statements stand.

**The cases.**
`a_body_that_stood_at_construction_is_trusted_at_no_first_reading_with_or_without_a_recorded_writer`
of `segment_v2_tests.rs` holds the rule on both kinds of host: a body dated
behind construction and first read behind that date reads `NoWriterUpdate`, an
update dated just below that reading's bracket reads the same, and one dated
at it is trusted.
`the_body_that_set_the_floor_is_trusted_by_no_reading_and_an_update_dated_at_the_floor_is_trusted`
holds the kept pair on both kinds of host: generation 4 dated behind
construction and first read at exactly that instant reads `NoWriterUpdate` at
that reading and at the next, and generation 6 with the same date is then
trusted. The cases that took trust at a reader's first reading take it behind
one: over the scripted host through `reader_over`, over a start's wait through
a first reading that the case takes ahead of it
(`the_start_s_wait_passes_a_trusted_reading_wider_than_its_caller_admits` and
`a_kept_reader_whose_reading_turns_inside_its_wait_is_replaced_at_once_and_waits_one_bound`),
and over a real file through `Live::updated`, whose update goes in through a
shared mapping that stored before the reader opened, since a write call moves
the file's status-change time.

**Limits.** No case shows the kept pair refused through an unordered attempt.
Behind a detected suspend,
`behind_a_detected_suspend_the_body_that_set_the_floor_at_its_own_date_reads_no_writer_update`
shows it refused by the pair alone, dated at the floor, and
`a_reading_that_sets_the_floor_at_a_bracket_that_shows_a_suspend_leaves_the_floor_after_that_bracket`
reads it at the reading that keeps it and dates it below the floor, which
refuses it as well. Cases put another pair in its place behind a wiped header
and behind an unordered attempt. Behind a wiped header the first of the two
cases above dates the new pair at the new floor and so shows it kept; every
other such case dates the body below the new floor, so none shows the exchange
behind an unordered attempt by itself. No x86-64 host
ran the change. The case
`the_production_reader_trusts_a_fresh_segment_on_the_host_clocks` compiles on
x86-64 alone, and the x86-64 arm of the inspector's case
`a_fresh_segment_with_an_equal_marker_ends_0_on_x86_64_and_1_by_the_writer_s_order_on_aarch64`
runs there alone.
