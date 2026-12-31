# 2026-12-31. Each slot of the status cell has a lock and an occupancy flag of its own

A take that overlaps the publication of a final status gives the status that
waits in the first slot. A publication into the first slot that overlaps a take
of a waiting final status is accepted (`StatusCell` in
`crates/kestrike/src/host/link.rs`).

Reason: the cell held both slots under one lock that each side only tries, so
two calls on different slots refused each other. A take returned nothing for a
status that waited, and a successor's `Starting` status was refused where a
final status waited alone. One operation that settles both slots under one lock
cures neither: of two calls that overlap, the lock still refuses one.

Two rules read both slots, and the second slot's lock keeps them:

- **The order of the takes.** A take tries the second slot ahead of its look at
  the first and holds it to its end. It gives a final status only where it holds
  that slot and then finds the first empty. A take that looked at the first slot
  ahead of the hold could find it empty and then give a final status whose
  incarnation had published a status in between.
- **The discard.** A status published into the first slot leaves no final status
  of an earlier incarnation for a take behind it. The publication tries the
  second slot under the first slot's lock and discards there. Where a take holds
  the second slot, the publication is accepted all the same, and the take that
  gives the new status discards the earlier final one.

This replaces one sentence of the entry of 2026-12-20 in
[the decisions](../DECISIONS.md) that opens "A bring-up held on a warm load that
ended `Collided`": "A take that the final status's publication refuses returns
nothing, as a take refused by any publication, and the next take gives what
waits." A take that such a publication keeps out of the second slot gives the
first slot's status, and returns nothing where none waits there or that slot is
held.

It also replaces that entry's two statements on when a kept status turns the
health bit, with the rule that `Agent::healthy` of
`crates/kestrike/src/host/agent.rs` has. A kept row turns the bit where it reads
held, or once its silence, counted from the row's own anchor
(`Received::since`), is more than one restart grace old. A `Parked` or `Closing`
row is exempt from that silence while its receipt is at most `STALE_US` old. A
successor's first status turns the bit through the row it becomes, where that
row reads held.

The rest of that entry stands, and so does the entry of 2026-12-27 that opens
"The status cell holds the final status of a restart held in its lineage arm".

Each side still blocks on no lock. A take of an empty cell loads two flags, and
a take beside a waiting final status tries two locks. A publication of the first
slot loads the second slot's flag as well, and tries its lock where a final
status waits.

The basis is two cases that hold the second slot from another thread and one
sampled run of two threads, in `crates/kestrike/src/host/link_tests.rs`. They
explore no interleaving that they did not take.
