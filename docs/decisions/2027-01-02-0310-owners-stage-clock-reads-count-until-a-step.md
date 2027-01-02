# 2027-01-02. On the clock of the owners' test stage a read counts for the value it read until the clock steps, and one lock of each fixture holds the clock from a leave to the loop's join

This entry replaces one conclusion of
[the entry of 2027-01-01 on the stage's clock](2027-01-01-0140-owners-stage-clock-stands-to-the-join.md):
that `park` steps once every owner that runs has read the clock, with no word on which value. Every other
conclusion of that entry stands, and this entry says by what the two fixtures hold them.

An owner's read is kept as the value it read, and an owner that runs is behind while that value is not the
clock's. `park` spends no read: the reads of one value count until the clock steps, whatever parks stood
between them, and a step puts every owner that runs behind. Reason: a read that a `park` took without a
step was lost, so two owners that read on either side of such a `park` left the clock standing, and a right
loop's case failed by the wall clock. The clock case of each fixture goes on behind the clock's first step.
There it fails a `park` that counts an owner as behind only while it has read nothing since its lend or the
value it read last is more than one step behind the clock's, so that the clock runs one step ahead of an
owner at work.

No step stands between an owner's leave through `leave_to_join` and the loop's join of that owner's thread.
`Stage::park` of `crates/kestrike/src/host/owners_tests.rs` holds the lock of the stage's leaves from its
reading of the owners to its step, and `leave_to_join` publishes a leave under that lock, so a step lands
ahead of a leave or behind its join. Reason: a `park` that read the owners and stepped with no lock could
step behind the leave of an owner that its reading had found at work. A body logs its `Cleaned` line in the
call that leaves, under the same lock, so the line's stamp is the loop's time at the join. The case that
requires one backoff between that stamp and the owner's next start then fails a loop that starts the owner
one step early. Logged ahead of the leave, the line could stand one step ahead of the join, and such a loop
passed the case.

`Sim` of `crates/kestrike/src/host/incarnation_owner_body_tests.rs` keeps its clock by the same two rules.
`Sim::park` holds the lock of the ranges' running from its reading of the ranges to its step, and `Rig::ended`
ends a range's running under that lock. `Sim::park` holds no bound by the wall clock: the function that runs
the loop for its cases gives up where one run has taken 240 s, read at each park, and a range that was lent
and got no body reaches that bound.

The witness of the join in `Sim` is the end of the body's thread. `Rig::place`, the first call of a body,
gives the thread a value to own in a thread-local, and the thread's end drops it. A scoped thread's result
is released ahead of the drop of its thread-locals, so the turn of the loop behind that drop finds the
thread finished and joins it: the `park` that first reads the drop holds the clock once more, and the next
one may step. A case holds that order on the toolchain that builds it, for a body that returns and for one
that unwinds. The witness serves the bodies that `owners::run` starts and those that `several::bodies`
starts alike, so the cases of `incarnation_range_tenure_tests.rs` hold an ended range to the join as well.
A body keeps the loop's own receiver of `Start::proof`, and a proof that the loop sends in a turn that no
park follows reaches the body's teardown. Reason: a fixture that keeps that receiver as its witness has to
hand each proof on in `park`, and it has no hand on the receiver of a body that `several::bodies` starts.

The stage's witness is the one of the entry above, the lifetime of the sender of `Start::proof`: a body that
leaves through `leave_to_join` has done with the receiver there. The one body that leaves with no hold,
`refused`, has no witness, as that entry says. A proof that stands queued while its sender lives is no join.

The function that runs the loop for a case of the stage holds a bound of the harness, which reads nothing
of the loop's time: it gives up where one run has taken 240 s of the wall clock, read at each park and once
behind the loop's return. It does not see a loop that stands still inside one turn, since such a loop comes
back to no park and does not return.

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
