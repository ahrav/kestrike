# 2026-12-31. The segment reader keeps a second floor at its first ordered snapshot

This file holds beside three entries of [Decisions](../DECISIONS.md) and
changes none of their words. It names one statement of each that no longer
holds:

- the entry of 2026-12-20 that opens "No case that starts the built probe
  shows its trusted reading": the unit case's procedure, "the unit case writes
  a fresh segment whose `as_of` lies behind the construction, constructs the
  reader over files it owns and runs the word's report", no longer gives a
  trusted reading, since that report's one reading is its reader's first;
- the entry of 2026-12-21 that opens "The clock probe opens its two inputs
  itself": the reason that `--wait-ms 0` "could end 0 behind a writer's
  update" no longer holds, since that one reading is its reader's first and is
  trusted on neither target;
- the entry of 2026-12-28 that opens "The segment reader does not trust the
  last snapshot that a reading found ahead of the clock": the limit "a
  snapshot found ahead and then displaced by a later one found ahead is judged
  by its `as_of` alone if it returns" no longer holds for a snapshot that the
  reader's first reading found ahead, and the limit on "a snapshot whose
  `as_of` lay ahead of the clock when the reader set its floor, at
  construction" no longer holds for a body that the reader's first reading
  judges. Each still says what the checks do; the condition below refuses
  behind them.

The reader is `Reader` of
`crates/kestrike/src/storage/portable/segment_v2.rs`.

**The rule.** The reader's checks stand as they stood: their clock samples,
their floor in the bracket chain, their memory of the pair last found ahead of
the clock, their order and their causes. Behind them, and only where every
check passes and the grown bound fits, stands one condition. The reader keeps
a second floor: the second monotonic sample of the bracket of its first
reading that judged an ordered snapshot, with the generation and body that
reading judged. A reading that the checks pass reads `NoWriterUpdate` where

- the snapshot's `as_of` lies before the second floor, or
- the snapshot is the generation and body that set the second floor, or
- the snapshot's `as_of` is the second monotonic sample of the last bracket
  that showed a suspend.

**The reading that sets the second floor.** It is the first reading whose
attempts yield an ordered snapshot and whose bracket is usable, and not the
first attempt: a reading that yields no snapshot, yields an unordered one or
ends at its brackets sets nothing. Two events set it anew, at the first such
reading behind them: an attempt that was unordered, and an attempt that read a
wiped header. That reading takes its own bracket's second sample and the pair
it judges. Nothing else moves the second floor, and a detected suspend does
not.

**Two pairs that no reading trusts.** While the reader keeps them, no reading
trusts the generation and body last found ahead of the clock, which the
writer-update check refuses as before, and the generation and body whose
judgment set the second floor, which the condition refuses at the reading that
judged them and at each later one.

**The second floor is a date.** The condition orders dates and not
publications. A body dated at or after the second floor that is not the kept
pair passes it, whenever it was written, and each check still judges it.

**What the condition changes and what it leaves.** Two statements hold, in
these words.

(a) On every history, each call of `Reader::read` gives the answer that the
checks alone give, or the checks alone give a trusted reading and the call
gives `NoWriterUpdate`.

(b) Each call makes the calls of the segment, the marker, the writer's record
and each clock that the checks alone make, in number and in order.

<!-- figures: bound -->
So a snapshot that a check refuses keeps that check's cause: an unordered
body reads `UnorderedWriter`, a bound that passes its range reads `Malformed`,
and a body before the checks' floor behind a shown suspend reads `Suspended`,
also where the condition would refuse it. On AArch64 the reader holds a
reading that the checks pass for 100 ms behind the attempt that read it, also
where the condition refuses that reading, and each call inside the hold judges
the held snapshot again, by the checks and by the condition.

**Reason.** Construction takes a clock bracket and reads no segment. On a host
with no recorded writer the checks' floor stood at that bracket until an
attempt read unordered. A body that stood in the segment at construction,
dated a little ahead of it, passed that floor: where the reader's first
attempt ended past the body's `as_of`, no attempt found the body ahead of the
clock, the reader kept no pair, and the body read trusted with no update of
the writer behind the reader's construction. An owner's planned restart gives
its reader that history: `clocks` of
`crates/kestrike-aws/src/bin/kestrike-owner/run/clock.rs` opens it ahead of
the attachment's wait and reads it first behind that wait. The first reading
that judges an ordered snapshot is the reader's first ordered read of the
segment, so a body that stood in the segment at construction and still stands
there is the snapshot that reading judges.

<!-- figures: bound -->
**Cost.** One further publication of the daemon, at least, stands ahead of a
reader's first trusted reading: the first reading that judges an ordered
snapshot is not trusted, and the generation and body it judged are trusted by
no reading while the reader keeps them. A start that waits
(`SegmentV2::open_waiting`, the owner's start and the probe under `--wait-ms`)
reads again 10 ms apart and takes the daemon's next publication, so a wait can
run longer, up to its bound. On a host that admits its writer, where the
daemon's stamp, the attempt's closing sample and both samples of the first
reading's bracket fall on one instant, the checks pass and hold that reading,
and the start waits for the hold's 100 ms more. A start whose own wait is
shorter than that ends refused where the checks alone trust. A caller that
takes one reading of a fresh reader gets no trusted reading: the two modes of
one reading of `kestrike-inspect clock-probe`, `--no-wait-bound` and
`--wait-ms 0`, print that reading as untrusted on either target, and a run
under `--wait-ms 0` does not end 0. The probe's code is unchanged; the
runbooks give `--wait-ms 0` to no run, and the line behind `blocked` passes
nothing.

**Behind a detected suspend.** The checks' floor moves to the second monotonic
sample of the bracket that shows a suspend, so the checks pass a body dated at
exactly that sample. Such a body can have stood in the segment ahead of the
suspend, where the reader can have read and trusted it, and the stamp does not
say on which side of the suspend it was written. The third part of the
condition refuses it, with the cause `NoWriterUpdate`, which names no suspend.
The cost: an update that the
writer stamps at exactly that sample behind the resume is refused as well, and
the writer's next publication is judged like any other. Where the bracket that
shows the suspend has two different samples, the second is the date that
counts.

**The cases,** of `segment_v2_tests.rs` unless another file is named.

- The fault:
  `a_body_that_stood_at_construction_is_trusted_at_no_first_reading_with_or_without_a_recorded_writer`
  over the scripted host, on both kinds of host, and
  `a_body_that_stood_in_a_real_file_ahead_of_the_clock_at_construction_is_trusted_by_no_reading`
  over a file.
- The kept pair:
  `the_body_that_set_the_second_floor_is_trusted_by_no_reading_and_an_update_dated_at_it_is_trusted`,
  `the_pair_that_set_the_second_floor_stays_refused_across_an_unordered_attempt_at_its_own_date`
  and
  `a_snapshot_found_ahead_at_the_first_reading_and_displaced_by_a_later_find_stays_refused_if_it_returns`.
- Statement (a):
  `a_snapshot_that_the_condition_behind_the_checks_would_refuse_keeps_the_cause_a_check_names`
  holds the cause and `settled` of three snapshots that a check refuses.
- Statement (b):
  `a_reading_that_the_condition_behind_the_checks_refuses_makes_the_calls_of_one_that_every_check_passes`
  holds the whole list of calls of one refused history on both kinds of host,
  and
  `a_hold_begins_where_the_checks_pass_and_a_writer_that_ended_inside_it_is_read_at_the_call_behind_it`
  holds three calls around a writer's end, with each reading and each count of
  segment reads worked by hand.
- Behind a suspend:
  `behind_a_detected_suspend_only_a_snapshot_dated_after_the_bracket_that_showed_it_is_trusted`,
  `behind_a_detected_suspend_an_update_stamped_at_the_second_sample_of_the_bracket_that_showed_it_reads_no_writer_update`,
  `behind_a_suspend_shown_by_a_bracket_with_two_samples_the_second_sample_is_the_date_that_counts`,
  `a_body_dated_at_the_second_floor_is_refused_where_the_bracket_that_set_it_showed_a_suspend`,
  `behind_a_detected_suspend_the_body_that_set_the_second_floor_at_its_own_date_reads_no_writer_update`
  and
  `behind_a_detected_suspend_a_snapshot_trusted_ahead_of_it_and_the_pair_found_ahead_read_suspended`.
- The cost of a wait:
  `a_reader_opened_for_a_start_reads_the_segment_made_anew_that_an_earlier_reader_never_sees`
  counts the readings that wait at equal instants, one on a host with no
  recorded writer and ten on a host that admits its writer, and holds the
  wait to two readings where each generation is dated one nanosecond earlier.
- The probe: the case
  `a_fresh_segment_with_an_equal_marker_ends_0_on_x86_64_and_1_by_the_writer_s_order_on_aarch64`
  of `crates/kestrike/src/bin/kestrike-inspect.rs` holds a run that waits and
  the two runs of one reading.
- The cases that take trust take it behind a first reading: over the scripted
  host through `primed` and `primed_over`, over a start's wait through a first
  reading that the case takes ahead of it, and over a real file through
  `Live::updated`, whose update goes in through a shared mapping that stored
  before the reader opened, since a write call moves the file's status-change
  time. The cases that ask for a refusal ahead of the condition run on a
  reader that has read nothing, through `reader`, and on a primed one.

**Limits.** The reader keeps one pair beside the second floor. A pair that a
later reading displaced is judged by its `as_of` against the second floor if
it returns:
`a_pair_displaced_by_a_second_pair_at_the_same_date_is_judged_by_its_date_if_it_returns`
shows it trusted where it is dated at the second floor. A restarted daemon
that publishes the kept generation with every field of the kept body is not
told from the refused bytes. The third part of the condition holds the sample
of the last bracket that showed a suspend and of no earlier one; on a clock
that does not run backwards an earlier such sample lies before the checks'
floor. The cause `Suspended` is named by a date against the checks' floor
once a bracket has shown a suspend, whenever the body was written:
`a_body_published_behind_a_resume_and_ahead_of_the_bracket_that_shows_the_suspend_reads_suspended`
shows a body written behind the resume that reads it. No x86-64 host ran the
change. The case
`the_production_reader_trusts_a_fresh_segment_on_the_host_clocks` compiles on
x86-64 alone, and the x86-64 arm of the inspector's case runs there alone.
