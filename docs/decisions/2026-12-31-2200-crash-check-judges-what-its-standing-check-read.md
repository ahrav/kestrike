# 2026-12-31. The crash exercise's check judges what its standing check read: the ledger it handed, the start it timed, and the keys it refilled

This file replaces in part the entry of 2026-12-20 of [Decisions](../DECISIONS.md)
that opens "The cell's `check` takes its caller's publisher of the check report,
and the crash exercise's `check` alone hands one", and the file of 2026-12-31
18:00 UTC on the two gated checks, in its item "The rule of the digest". Where
this file and one of them differ, this file holds. Paths are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`. The file says what
was decided and why. The code holds each rule with its order and its
exceptions.

**The standing check hands its caller the ledger it judged.** `checked` of
`cell/commands.rs` leaves a caller of `Seam::keeping` one value, `Kept`: the
ledger as the judgment left it, with the row of each refill that its owner
acknowledged, the count of the rows that the check read ahead of that judgment,
and the `Book` that holds the ledger's lock. The crash exercise's check judges
the whole ledger. The held check and the replace check read the rows below the
count, which are the rows they read before. The entry of 2026-12-20 said that
`checked` leaves the ledger as it read it, and that the crash's rules judge that
read with one row for each acknowledged refill: the check made those rows a
second time, from the refills that its tap noted. Reason: two builders of one
ledger agree only while both are right, and the copy was made inside the span
that the check's clock covers.

**The judged start is the one whose record gave the clock.** `Kept` also names
the start that the standing check selected and the digest of that start's
record, taken from the one read that gave the check its clock (`started` of
`cell/exercise.rs`). Both members stand in a test build alone, as the gated
tree does that reads them. `read_start` of `gated/crash.rs` names a judged
start only where the record under that start's name has that digest at the
judgment, behind no later start and behind one, and a record that does not
read there names none. The crash exercise's check samples no digest ahead of
the standing check any more. It still reads the last start there, for its look
at a takeover's form and for the judgment behind a standing exit of 1.
`sampled` of `gated/check.rs` stays the one function of both checks, and the
reading exercise's check alone reads its digest. The entry of 2026-12-20 held
the start "behind no later start only where the record under the last start's
name has the digest that `checking` sampled ahead of the standing check", and
its way (7) names that sample; the file of 18:00 UTC said that the crash
exercise's check takes two absent digests as equal. Reason: the sample was of
older bytes than the ones that were timed. It withheld a report that was owed
where a start began, or a record was written again, between the sample and the
standing check's selection, and it admitted a report under an ordinal whose
record another launch wrote behind the selection. The witness is of the bytes
that gave the clock, so the command prints a clock and publishes a report only
under the start that those bytes name. What brings the question back: a
confirmed sequence that the witness wrongly admits and that a sample ahead of
the standing check rightly refuses.

**A miss that a check refilled stays on record.** Under the ledger's lock and
ahead of its first refill's send, the standing check of the crash exercise's
`check` writes `cell-missed.<ordinal>`: the session of the judged start's open
and the keys whose first read missed and that it is about to refill. The
record stays behind the command's publication. Each later `check` of that
start reads it and judges its keys beside its own reads, as it judges a key
that the start's reuse record names as missed: a recorded key whose fill a
recovery owed fails the cycle with `check:missed-fill`, also where this check
read a hit. The recorded keys stand outside `missed_noted`, the count that is
held to the standing check's `missed_fills`. A record that stands and does not
read is no result: the standing check ends with 1 ahead of a refill that it
would record, and the judgment refuses the cycle, so the command publishes the
standing report with a null `result`. The crash exercise's check alone asks
for the record, through the seam that it hands `checked` (`Seam::noting`); the
cell's own `check`, the reading exercise's check, the held check and the
replace check write none. The reading exercise's check refuses a cycle that
holds one, as it refuses the crash exercise's other records: the kind joins
`CRASH_KINDS` of `gated/instants.rs`. The record is read under the text limit
and one list of the exercise's keys, by the reader of a recorded instant, as
the reuse record is. Reason: the standing check repairs what it judges. A
second `check` of one start read the refilled key as a hit and replaced a
failing report with a passing one, wherever the first ended. Limits: a check
of the start by another command than the crash exercise's `check`, ahead of
it, writes no record, so its refills are not held by this rule; and the row of
an earlier check's refill stands in the ledger that a later check's rules
read, under the judged start's session, as the row of a `reuse` does.
