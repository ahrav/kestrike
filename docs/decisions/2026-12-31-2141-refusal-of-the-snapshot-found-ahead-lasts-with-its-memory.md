# 2026-12-31. The refusal of the snapshot found ahead lasts while the reader remembers the pair, and earlier causes come first

This file corrects two sentences of the entry of 2026-12-28 of
[Decisions](../DECISIONS.md) that opens "The segment reader does not trust the
last snapshot that a reading found ahead of the clock". The entry stays as
written. Where this file and one of the two sentences differ, this file holds.
No code changes with it: the reader, `Reader` of
`crates/kestrike/src/storage/portable/segment_v2.rs`, did what this file says
when the entry was written.

**The first sentence.** The entry's opening says that the reader "keeps the
generation and body of the snapshot that a reading last read whole with a
monotonic sample, taken behind the body's reads, below the body's `as_of`, and
no later reading trusts that generation and body". The refusal lasts while the
reader remembers the pair, and no longer. The reader keeps one pair, and a
later snapshot found ahead takes its place, whatever the dates of the two. A
displaced pair that returns is judged by its `as_of` alone, as the entry's own
first limit says, unless it is also the pair whose judgment last set the
reader's floor, which the reader refuses while it keeps that pair.

**The second sentence.** Of a restarted daemon that publishes the remembered
generation with every field of the remembered body, the entry says that "every
reading of that publication reads `NoWriterUpdate` or `Suspended` until a
publication that differs in the generation or in one field". A reading names
the first check that fails, and the check of the remembered pair stands behind
the checks of the status, the `as_of`, the `void_after`, the support flag and
the marker. So a reading of that publication reads an earlier cause where one
applies: `Stale`, for one, once the monotonic sample has passed the body's
`void_after`. Those readings also end where a later snapshot found ahead takes
the pair's place.

**What `Suspended` says there.** The remembered pair reads `Suspended` where a
bracket has shown a suspend, and `NoWriterUpdate` otherwise. `Suspended` then
says that a suspend was detected and that the snapshot's freshness is not
shown. It dates no write: the body can have been written on either side of the
suspend.

**The texts.** The module text and the comment of the field `ahead` in
`segment_v2.rs`, the comment of `Untrusted::Suspended` in
`crates/kestrike/src/storage/portable/clock.rs` and check 12.2 of
`docs/runbooks/failover/RB-activation.md` say the same. Check 12.2 also says
where the last cause of a reading stands: `Malformed` for a bound that passes
its range once grown comes behind the writer's order, on a snapshot that
passed every check.

**The cases.**
`the_snapshot_found_ahead_is_refused_where_a_later_reading_judges_it_from_the_reader_s_hold`
and `the_pair_last_found_ahead_is_the_one_the_reader_keeps` of
`segment_v2_tests.rs` hold how long the refusal lasts. No case reads the
remembered pair past its `void_after`.
