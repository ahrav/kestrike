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

**The judged start is the one whose record gave the clock.** The standing
check selects its start by one read of that start's record (`selected` of
`cell/commands.rs`, through `started` of `cell/exercise.rs`) and takes its
clock, the digest of the record and what it hands on from that one value; it
reads the record's name no second time. `Kept` names the selected start and
that digest. Both members stand in a test build alone, as the gated tree does
that reads them. `read_start` of `gated/crash.rs` names a judged start only
where the record under that start's name has that digest at the judgment,
behind no later start and behind one, and a record that does not read there
names none. The crash exercise's check holds no start to a digest that was
sampled ahead of the standing check any more. It still calls `sampled` of
`gated/check.rs` there, the one function of both checks, which hashes the last
start's record: the crash exercise's check reads the start's number, for its
look at a takeover's form and for the judgment behind a standing exit of 1, and
drops the digest, which the reading exercise's check alone reads. The entry of
2026-12-20 held the start "behind no later start only where the record under
the last start's name has the digest that `checking` sampled ahead of the
standing check", and its way (7) names that sample; the file of 18:00 UTC said
that the crash exercise's check takes two absent digests as equal. Reason: the
sample was of older bytes than the ones that were timed. It withheld a report
that was owed where a start began, or a record was written again, between the
sample and the standing check's selection, and it admitted a report under an
ordinal whose record another launch wrote behind the selection. A second read
of the record for the clock, behind the selection, admitted the same: the
verdict of one launch's opening with the clock and the digest of another's.
The witness is of the bytes that selected the start and gave the clock, so the
command prints a clock and publishes a report only under the start that those
bytes name. What brings the question back: a confirmed sequence that the
witness wrongly admits and that a sample ahead of the standing check rightly
refuses.

**A miss that a check read and was about to refill stays on record.** Under
the ledger's lock and ahead of its first refill's send, the standing check of
the crash exercise's `check` writes `cell-missed.<ordinal>`: the digest of the
judged start's record as the selection read it, the session of that start's
open, and the keys whose first read missed and that it is about to refill,
each with the count of the ledger's rows that the check read. The record
states a miss and no send: a check that ended behind the record may have
refilled none of its keys. It stays behind the command's publication. Each
`check` of that start reads it, the one that wrote it among them, and judges
its keys beside its own reads. Behind an interrupted start it judges them as it
judges a key that the start's reuse record names as missed: a recorded key
whose fill a recovery owed fails the cycle with `check:missed-fill`, also where
this check read a hit. Each read of a start that missed a key is judged by the
rows that it could see: the check's own first read by the whole ledger, a
recorded miss by the rows ahead of the count beside its key, and a key that the
reuse record names by the rows ahead of that record's first count. A key fails
where one of its misses does, and counts once. Reason: a later round that
invalidates the key excuses the later read's miss, and not the loss that an
earlier read met. Behind no interrupted start, where the check hands the
standing verdict on, it reads the record ahead of that and charges the tenure
for the fills of its own session alone: a key counts where the ledger, cut at
the count of rows that the record holds for the key, ends for that key with a
fill of the judged start's session, and one accepted open of the cycle alone
names that session. The rows of two opens under one session cannot be told
apart, so where two name it the record is unread evidence, as the reuse record
of such a tenure is. A key that both records name is one miss. A refill behind
the miss lies past that count and makes no debt, and what a clean stop and the
open behind it owe of earlier sessions stays with the standing check's own
rules, which know what the open was to drop. The pattern's first act with no
row, an invalidation that may have been applied, excuses such a key only where
the key's last fill stands ahead of that act's place in the pattern: a fill
that the tenure acknowledged behind that place, a refill among them, stands
behind whatever the act removed, and its miss is a loss. Behind `late`, a recorded key that the start's `reuse`
credits is charged as a refill that was lost only where its miss was read
behind the pass, which the count of rows tells: a miss that a check read ahead
of the pass is the one that the pass refilled. A count that the ledger cannot
hold, below 1, past its rows or at which the key was no filled key, is no
count of a check, and the record is no result, at the merge of a later note
and at the judgment. The recorded keys stand outside `missed_noted`, the count
that is held to the standing check's `missed_fills`.

**A miss right behind an acknowledged refill fails the cycle.** The standing
check reads a key again behind the refill of it that its owner acknowledged.
Where that read misses, the check's tap notes the key, and the judgment counts
it among the misses that need no rule of the grading, as it counts a carried
miss: the cycle reads `check:missed-fill` with the key under `missed_carried`,
behind an interrupted start and behind none, and a key that a record names too
counts once. Reason: the owner of the judged start took that fill in its own
tenure, and no sound cycle loses it. A fill's lifetime is 49.7 days, a fill of
a covered version is refused and not acknowledged, the check sends no
invalidation and holds the ledger's lock, and a tenure is sized so that its
owner evicts no key for space. Before, the command dropped the time `refill_s`
alone and passed, behind every cold open that refills but the one under
`replace` in the arm `event`, which rule 4 fails. A read that ends with an
error is no miss and ends the check as before. Limit: a standing check that
ends with 1 ahead of its report is judged as before, so a scan that did not
finish keeps no such miss, and its cycle is no result.

A record that does not read or does not write, or that states the start record
of another launch, has no refill sent and is no result, on two roads. Where
the standing check meets it at its note, that check ends with 1 and hands no
report, so the command publishes nothing and prints no line. Where the
judgment meets it, at a check that has nothing to refill, the judgment refuses
the cycle, and the command publishes the standing report with a null `result`.
On both roads a failure that was read by then stands ahead of the refusal, and
the report names the refusal under `refused`: at the note, a hit of the scan
that fails rule 1 or rule 2, which needs no refill and which the verdict of a
return does not cover there; at the judgment, those two standing failures and a
proven miss. One exit names no refusal: behind `late`, a standing exit of 1
behind a note that refused is judged as a scan that did not finish, and a hit
with other bytes, or a failing miss, that an admitted reuse record of the cycle
carries then fails the cycle with `check:1` or `check:missed-fill` in a report
that does not state the note's refusal.

The judgment selects the last start once more, and that selection reads the
start's record. Where it reads another record than the one whose digest the
standing check handed over, nobody knows whose answers that check read: the
command publishes no verdict and no void and exits 1.

The crash exercise's check alone asks for the record, through the seam that it
hands `checked` (`Seam::noting`); the cell's own `check`, the reading
exercise's check, the held check and the replace check write none. The reading
exercise's check refuses a cycle that holds one, as it refuses the crash
exercise's other records: the kind joins `CRASH_KINDS` of `gated/instants.rs`.
The record is read under the text limit and one list of the exercise's keys,
by the reader of a recorded instant, as the reuse record is. Reason: the
standing check repairs what it judges. A second `check` of one start read the
refilled key as a hit and replaced a failing report with a passing one,
wherever the first ended. Limits: a check of the start by another command than
the crash exercise's `check`, ahead of it, writes no record, so its refills
are not held by this rule; the row of an earlier check's refill stands in the
ledger that a later check's rules read, under the judged start's session, as
the row of a `reuse` does; and a check that is cut between the link of the
record's staging name and its rename leaves a stage that holds bytes, as for
every record that `state::publish` writes. A later check that has a miss to
record is refused at the write of its note, so it sends no refill and that
cycle ends with no result. A later check whose reads all hit writes no note:
it reads the record's final name, which the stage does not block, and is
judged by the record that stands there. The stage stays until a hand or the
next wipe takes it away.

**Limits of the record that stand, each named and none cured.**

- A recorded miss whose last fill ahead of it stands under a session that two
  accepted opens name ends the cycle as no result, also where the count of
  rows beside the key would place that fill behind the later open. The rule
  reads the session and not the count.
- The look at the cycle's accepted opens, behind which a recorded miss fails,
  is made for the first start as well, whose session no earlier open can
  share. A read error there ends a proven miss as no result.
- Behind a record of the missed keys that is refused, a miss of another key
  that a warm start's own first read proves is listed under
  `missed_unattributed`, and the cycle is no result where the rule on a warm
  open would have failed it.
- The verdict of a return stands over a failure of rule 1 or of rule 2 where
  the record is refused at the judgment alone. The scan had no miss to
  refill, so the note was not asked and `check:5` took the place of the byte
  failure; the refusal at the judgment then ends the cycle as no result and
  not as that failure.
