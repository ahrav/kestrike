# 2027-01-01. The clock of the owners' test stage is the loop's time, and no `park` that begins behind an owner's leave steps it ahead of the loop's join

`Stage` of `crates/kestrike/src/host/owners_tests.rs` makes the clock that `host::owners::run` reads in
its cases and in those of `net/owners_ports_tests.rs` and `net/owners_loop_tests.rs`. `Stage::park`
steps it once every owner that runs has read its present value, and steps it for no owner that left
through `leave_to_join` until the loop has joined that owner's thread. Reason: to the loop a thread
that has yet to return is an owner that runs, and a clock that stepped beside such a thread let the
host's scheduler decide a case's verdict.

An owner's read is kept as the value it read, and an owner is behind while that value is not the
clock's. `park` spends no read: the reads of one value count until the clock steps, whatever parks
stood between them. Reason: a read that a `park` took without a step was lost, so two owners that read
on either side of such a `park` left the clock standing, and a right loop's case failed by the wall clock.

`park` reads the owners and steps behind that reading. A step whose reading stood ahead of an owner's
leave can land behind that leave: one step, since the next `park` reads the leave. The hold is that no
`park` which begins behind the leave steps ahead of the join, and not that the clock stands from the leave.

The witness of the join is the lifetime of the sender of `Start::proof`. The loop drops that sender
where it joins the thread, and the stage reads a disconnected channel behind every proof that stands
queued, so the loop gets no seam for its cases. A proof that stands queued while its sender lives is no join.

Two bounds by the wall clock make a stage that stands still fail. `park` fails 60 s behind an owner's
leave with no join, which a loop that never joins a thread reaches. It fails where an owner that runs
has not read the clock for 120 s, which an owner reaches whose seat is out and whose thread reads the
clock no more. An owner whose seat was lent and dropped with no body reaches neither: the loop drops the
seat of a start whose thread it could not spawn, that drop takes the owner out of the clock's count, and
the loop's backoff comes due. Only a seat for which no body logged its begin does that: a body drops its
seat ahead of its clean-up and stays in the count until it leaves.

The function that runs the loop for a case holds a third bound, which is the harness's and reads nothing
of the loop's time: it gives up where one run has taken 240 s of the wall clock, read at each park and
once behind the loop's return. It does not see a loop that stands still inside one turn, since such a
loop comes back to no park and does not return.

One body leaves with no hold, `refused`: it publishes no served status, and the loop's rule on silence
reads served owners alone. The body that unwinds past its frame has published one and leaves with the hold.

`Sim` of `crates/kestrike/src/host/incarnation_owner_body_tests.rs` keeps its clock by the same rules.
Its bodies drop the receiver of `Start::proof` at their return, ahead of the loop's join, so the closure
that starts a body in `ran` keeps the loop's receiver, gives the body the receiver of a relay, and
`Sim::park` hands each proof on. The cases of `incarnation_range_tenure_tests.rs` start their bodies
through `several::bodies`, which gives the fixture no hand on that receiver: there an ended range leaves
the clock's count at its end, ahead of the join. Their scripts read turns, counts and renewal windows and
no value of the fixture's clock.

`Stage` logs a body's `Seated` and `Served` lines ahead of the pulse that shows each to the loop, with
the log held through the publication. Reason: the loop starts the next owner on the pulse alone and dates
a status by the turn that first reads it, so a line logged behind its pulse could stand behind a line of
the thread that the pulse started, and its stamp could read a step later than the loop's date. `Sim`
reads the clock ahead of `report.status` by the same rule. No plant showed `Sim`'s other order red:
`Sim::read` returns behind a step, so the value its owner read is the one before that step, and the clock
stands while the owner publishes. That order would need a read that gave up after its 5 ms with the clock
unstepped, and the sibling's read of the same value between the status and the reading of the clock.

This text replaces three statements of the entry as it was first written on the same day: that the clock
stands from an owner's leave, that `park` steps once every running owner has read the clock, with no word
on which value, and that an owner that was lent and got no body reaches the bound of 120 s.
