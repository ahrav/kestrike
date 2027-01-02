# 2027-01-02. A lab build writes the loss fence's mark in the replacement receipt, and no other build does

<!-- figures: bound -->
In a build under the lab cfg `kestrike_lab`, `RECEIPT_WRITE_MAX` of
`crates/kestrike/src/failover/loss.rs` stands at format 2,
`RECEIPT_FENCE_VERSION`, and `marks_written` returns true. In every
other build the ceiling stands at format 1 and `marks_written` returns
false outside tests, as before. `RECEIPT_JUDGED_WRITE_MAX` and
`RECEIPT_CAUSE_WRITE_MAX` stand at format 1 in every build.

This is the second build of the entry of 2026-12-26 in
[the decisions page](../DECISIONS.md) that opens "Format 2 of the
replacement receipt comes in two builds": the writer. It is the raise
that the entry of 2026-12-29 on the fence mark's confirmation there puts
ahead of the change that gives the reconciler service a report source.
It lets no service act: the service installs `NoReports` as before, no
gate opens, and no shipped build changes what it writes.

<!-- figures: bound -->
The format set states what each build writes. The receipt's row of
`FormatSet::current` (`crates/kestrike/src/failover/rollout/formats.rs`)
ends its write range at the highest of the three ceilings, so a lab
build declares writes of receipt formats 1 to 2 and every other build
writes of format 1, with reads of formats 1 to 4 in both. The deploy gate
admits a lab build beside a shipped build of this tree in both
directions, since each reads receipt formats 1 to 4 and so every format
the other writes; it refuses a lab build beside a build that reads
format 1 alone, as `PresentReads(Receipt)` or `TargetReads(Receipt)`.

<!-- figures: bound -->
The way back for a zone of the lab. By the rule of the entry of
2026-12-26, a rollback behind a written mark goes only to a build that
reads format 2, and only in a zone whose reconciler and each reconciler
executable its deployment can start read it too. The oldest commit whose
build reads format 2 is `7216f1ad18570c5c280e849ca0da48b61ca3e4ba`; its
parent reads format 1 alone. The encoder and the decoder of format 2 at
that commit and at this one agree on the bytes: the receipt of format 1,
then the mark's volume field, its run of four bytes and its origin of
eight, each big-endian. The read for a rollback is
`git merge-base --is-ancestor 7216f1ad18 REVISION`, which exits 0, and a
`family=Receipt` line of `kestrike-inspect format-set` whose read range
ends at 2 or above.

A zone that holds a disk which one host reaches goes on without the
writer (MARK-WRITER, `ZoneView::marks_written` in
`crates/kestrike/src/failover/zone_loop/observe.rs`). Step 2 of
`docs/runbooks/failover/RB-activation.md` puts a person's check of seven
premises ahead of the first raise of this ceiling in such a zone, and a
lab zone can be one: its directory file may list a disk, and its store
may hold a shard record of the reach `instance` or `attached`. So the
loop asks the tick's view at the two places that ask for the writer, the
fence's write (`ZoneLoop::fence_mark`) and the fence's lapse
(`ZoneLoop::lapse`). The view holds the mark back for the first of three
causes:

- the directory lists a disk;
- a shard's record states a reach other than shared;
- a shard's records did not read, since an unread record shows no reach.

There the loop of a lab build does what the loop of a build that writes
no mark does: its fence's write carries no mark, its fence has no lapse,
and behind its own detach it waits under `Alarm(Fence)` until a person
acts. A mark that a receipt already holds stays. Once the cause has
gone, the next tick's view admits the mark.

The service says so. The reconciler service of a build that writes the
mark prints one line on the tick that first holds a cause, and again
when the cause changes: `this build writes the loss fence's mark and
this zone's loop writes none:`, then the disk's volume or the shard
(`MarkHolds` in the same file, `docs/agents/reconciler.md`). An operator
who reads the fence alarm in a lab build reads there that the build can
write a mark and that this zone may not have one. A build without the
lab cfg prints no such line.

Reason: the entry of 2026-12-29 holds the raise back from every build
while no build of the tree is the one that is to act. The lab build is
to act by a later change, and a loop that sends a detach in a build that
writes no mark waits under the fence alarm until a person acts. A raise
in every build would declare writes of format 2 in each shipped build's
format set for a mark that no shipped loop can write.

Not taken: a refusal at the service's start. The service reads the
directory at its start and a shard record only at a survey, so a start
check would still need the view's check for the store's records.

Limits. The view reads the shards that the directory lists, so a shard
record of such a reach that the directory omits is not seen and holds
nothing back. The seven premises of step 2 stay a person's read, in
full: the check takes the place of none of them. The store client and
`Reconciler::bar_marked` ask the build's ceiling alone, since neither
holds a view and the loop's fence is the one caller that hands them a
mark. The deploy gate compares version numbers and no layout.

What holds it. CI holds the lab build by the owner binary's lab step
alone: the lab case
`lab_tests::a_lab_build_declares_writes_of_the_fence_mark_s_receipt_format_and_of_no_higher_one`
of `LAB_CASES` holds the lab build's receipt row, and with it the three
ceilings, and the gate's comparison beside a shipped build and beside a
reader of format 1 alone. No lane compiles the kernel crate's test
targets under the lab cfg. Compiled there by hand, the cases of
`failover_unit` that stand for a build that writes no mark fail, each
for that one reason: it holds the writer to the build's own ceiling, or
it pins the receipt row of a build without the lab cfg. In every other
build those cases hold the ceiling at format 1, and the record
`a-zone-that-holds-a-disk-of-one-host-s-reach-has-no-writer-of-the-fence-mark`
of `verification/obligations.json` states MARK-WRITER with its cases.

The landed sentences keep their words. Three of them say of every build
what now holds of each build but a lab build: "both at format 1 outside
the tests" in the record
`volume-loss-provisions-only-on-isolated-permanent-loss`, the clause
FENCE-MARK of the record `zone-loop-volume-replacement-actuation`, and
"no build outside the tests writes one" in
`docs/runbooks/failover/RB-correlated-hold.md` and
`docs/runbooks/failover/RB-retirement.md`. This change alters none of
them. What the lab build does stands beside them: in the new record, in
this file, and in a paragraph of its own in each of the two runbooks. A
panel reads each sentence with the text beside it as one, and a sentence
changes only by that panel's word.
