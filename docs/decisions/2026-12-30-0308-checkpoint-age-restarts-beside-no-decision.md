# 2026-12-30. The age of the checkpoint an owner's record names restarts on each turn that finds the checkpoint current

The age of the checkpoint an owner's record names restarts on each turn
that finds the checkpoint current, whether the capture duty defers a
start there or reaches no decision (`CeilingNeedsChange`, `Duties::start`
and `Duties::checkpoint_current` in
`crates/kestrike/src/host/duties_capture.rs`, `Owner::checkpoint_current`
in `crates/kestrike/src/net/owner.rs`). On a turn that the policy's
triggers alone make due, with no pass planned and no publication due,
where every other condition of a start holds and the duty reaches no
decision because its last view did not read the tenure's record or
because a planned exit holds every elective start, the duty reads the
predicate of a deferral and restarts the owner's age where it holds. The
turn restarts the age alone: it leaves the capture policy, its ceiling
and every hold of a start as they stand, and one field of the capture
bounds it to one reading of the log a view period. This adds to the
entry of 2026-12-28 under "Checkpoint and recovery correctness" in
[Decisions](../DECISIONS.md) that opens "A capture policy's time ceiling
starts a pass only once a restart would replay more suffix blocks",
whose deferral stands. It replaces no decision.

Reason: a deferral is reached only by a duty that is ready for a start,
so an unchanged tenure's age counted on through a store outage and
through a requested exit, and past 900 s the alarm row `checkpoint-stale`
fired on a checkpoint that was current and spent the tenure's one firing.
No decision of the duties or the owner reads the age, so the arm changes
what a report carries and nothing else.

Rejected: restarting the policy's ceiling with the age, which needs no
state and moves the next elective start by up to one ceiling behind an
outage; and holding the reading behind the look of `StartBehindView`,
which bounds nothing where the checkpoint is current.

Limits: under a roll that is due at the tenure's bound the start ends at
its reading of the log ahead, ahead of this turn, so the age counts on
and the row can fire, as
[the handoff runbook](../runbooks/failover/RB-handoff.md#what-the-code-does)
states; the age of an unchanged tenure also counts on between two
ceilings, with no capture policy, while the open has not reached
`Opened`, while the duties hold no read of the record behind a store call
of theirs that failed, while a settling write waits, while the tenure
owes a publication, and once the tenure refuses every later start, so a
store outage still fires the row on a tenure that wrote to its log in it
and on a tenure that owes a publication, which the start's reading of
the log ahead (`publish_ahead`) can make due from the log's pace while
the checkpoint is current.
