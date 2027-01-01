# 2027-01-01. The clock of the owners' test stage is the loop's time, and no `park` that begins behind an owner's leave steps it ahead of the loop's join

This entry replaces three conclusions of
[the entry of the same day on the stage's clock](2027-01-01-0140-owners-stage-clock-stands-to-the-join.md):
that the clock stands from an owner's leave to the loop's join, that `park` steps once every owner that
runs has read the clock, with no word on which value, and that an owner that was lent and got no body
reaches the bound of 120 s. The rest of that file stands.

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
The case of `Sim` for this rule goes on behind the clock's first step. There it fails a `park` that counts
a range as behind while it has read nothing since its lend or the value it read last is more than one step
behind the clock's, so that the clock runs one step ahead of a range at work. Over that `park` the case
fails at its first `park` behind the first step, and every case of `host::incarnation::tests::owner_body::`
passes as it stood before: three runs of each on one aarch64 host.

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

`Sim` of `crates/kestrike/src/host/incarnation_owner_body_tests.rs` keeps its clock by the rule of the
reads and of the join: `Sim::park` steps it by that rule and holds no bound by the wall clock, and the
function that runs the loop for its cases holds the bound of 240 s at each park.
Its bodies drop the receiver of `Start::proof` at their return, ahead of the loop's join, so the closure
that starts a body in `ran` keeps the loop's receiver, gives the body the receiver of a relay, and
`Sim::park` hands each proof on. The cases of `incarnation_range_tenure_tests.rs` start their bodies
through `several::bodies`, which gives the fixture no hand on that receiver: there an ended range leaves
the clock's count at its end, ahead of the join. Their scripts read turns, counts and renewal windows and
no value of the fixture's clock.

`Stage` logs a body's `Seated` and `Served` lines ahead of the pulse that shows each to the loop, with the
log held through the publication. Reason: the loop reads an owner's pulses while it walks the owners of a
turn and can act on a pulse in the turn that is under way, and it dates a status by the turn that first
reads it, so a line logged behind its pulse can stand out of its place in the log and
carry a later stamp than the loop's date. One order of events is enough for the place: the loop reads an
owner's seating pulse and starts the next owner, and that owner's thread logs ahead of the line. The
seating pulse is one of the three ways in which the loop passes an owner, beside an ended incarnation of
that owner and a wait of 120 s behind its turn to start, as `FIRST-IN-ORDER` of
`crates/kestrike/src/host/owners.rs` states. One order is enough for the stamp: a turn of the loop reads
the status, and the `park` behind that turn steps the clock ahead of the line.

`Sim` reads the clock ahead of `report.status` by the same rule. No plant showed `Sim`'s other order red:
`Sim::read` returns behind a step or at its own limit of `STALL`, and where it returns behind a step the
value its owner read is the one before that step, and the clock
stands while the owner publishes. One order of events is enough for that other order to time a status a
step later than the loop dates it: the owner's read gives up after its 5 ms with the clock unstepped, the
sibling has read the same value, ahead of the status or behind it, and the loop reads the status in a
turn and steps the clock in the `park` behind that turn, both ahead of the owner's reading of the clock.
