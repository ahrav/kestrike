# 2027-01-02. The walk of a replace reads the start record and each name of an owner's record for a start that it passes

This file replaces in part two entries of 2026-12-27 in [Decisions](../DECISIONS.md).
The entry that opens "A record that only an entered owner writes joins every
reader of such records in the change that adds it" says that three walks of
`cell/replace.rs`, `recorded`, `resumed` and `observed_by`, take a start's
tenure from its tenure record or from its open record alone and list no other
kind. The entry that opens "On a state directory that lost records, three
readers of the measurement cell refuse ahead of their act where they admitted
it" says that the three walks read a start's open record and tenure record
alone. Both sentences stay at their place as what those entries decided. For
the walk `recorded` this file holds. Paths are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`.

**The walk.** `recorded` gives the `check` of a cycle of the event `replace`
whether the start that it judges stands behind a recorded generation change.
From the judged start it walks down over each start that left neither an open
record nor a tenure record, and stops at the first start that left one of the
two: the start above that one made the change. For each start that it passes
it reads two things more than the entries say:

- the start record, which has to read as the start record of this run, cycle
  and ordinal (`started` of `cell/exercise.rs`);
- the cell's admission of an owner (`unentered` of `cell/commands.rs`), which
  refuses where an entry stands at the name of the start's tenure record or of
  a record of `OWNED` of `cell/exercise.rs`, whatever the entry holds, and
  where the look at one of those names fails for another cause than that no
  entry stands.

So a start whose tenure record and open record are gone, and of which another
record of its owner stands, is no start that the walk passes. The walk returns
the refusal, and `check` ends with exit 2 ahead of its ledger (`checked` of
`cell/commands.rs`), in the event arm and in the control arm. A start that
left its start record alone is passed as before, as a start refused at its
bind leaves it.

**Since when.** The walk reads so since the commit
`6408bf69e05682397e12c310b9bdc318d27bad4d` of 2026-12-27, "Judge a zone loop's
row by what its own surveys read", which added the two reads. The other two
walks that the entries name left `cell/replace.rs` in the commit
`5e39b6bf739cfa759d3bc53aaf3f840dafb2b0cd` of the same day, "Run the zone loop
as the caller of a disk's generation change in the cell": the file holds no
function of either name, and `recorded` is the one walk of the three that
stands.

Reason: the rule of the first of the two entries. An entry at the name of a
record that only an entered owner writes shows by its presence that an owner
entered the start's tenure, also where the tenure record is gone. A walk that
read the open and tenure records alone would pass such a start and name the
change of a start whose owner may have written the volume.

**What this does not give.**

- The walk takes its kinds from the admission's list, so a kind that joins
  `OWNED` joins the walk, and the walk holds no list of its own.
- A directory that lost every record of a start's owner shows nothing of that
  owner, and the walk passes the start, as before.
- This file changes no reader: it states what the walk reads at the commit
  that brings it. The guide of the gated exercises names the walk among the
  readers of the admission's list in the same change.

The case `a_second_check_of_one_start_of_a_replace_is_refused_and_a_start_with_no_owner_is_stepped_over`
of `cell/replace_tests.rs` holds the walk to both reads: a passed start with
no start record refuses it, as before, and it gains a row in which a passed
start left an owner's record and no tenure record, which refuses the walk in
both arms with `an owner of start 3 has run`. No cycle on hardware ran.
