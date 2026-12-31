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

Two rules read both slots:

- **The order of the takes.** A take tries the second slot ahead of its look at
  the first and holds it to its end. It gives a final status only where it holds
  that slot and then finds the first empty. A take that looked at the first slot
  ahead of the hold could find it empty and then give a final status whose
  incarnation had published a status in between.
- **The superseded final status.** A status published into the first slot
  supersedes a waiting final status of an earlier incarnation, as it replaced it
  under one lock. The publication raises the incarnation `superseded` ahead of its
  try of the second slot, and whoever holds that slot drops a final status below
  it. So the discard is owed to the publication and to no take: it holds where a
  take has the second slot at the publication, and where a park takes its own
  status back ahead of the agent. A publication of a final status clears
  `superseded`, so a final status that comes behind a later incarnation's status
  waits for its take as it did, and the agent drops it by its order of
  incarnations.

A take of a lone waiting final status holds no lock of the first slot: a
`Starting` publication beside it would be refused by that lock.

This replaces one sentence of the entry of 2026-12-20 in
[the decisions](../DECISIONS.md) that opens "A bring-up held on a warm load that
ended `Collided`": "A take that the final status's publication refuses returns
nothing, as a take refused by any publication, and the next take gives what
waits." A take that such a publication keeps out of the second slot gives the
first slot's status, and returns nothing where none waits there or that slot is
held.

It also replaces that entry's two statements on when a kept status turns the
health bit, with the rule that `Agent::healthy` of
`crates/kestrike/src/host/agent.rs` has. A kept row counts only for a role that
the last sync names with this host as owner and a standby on another host, and
not for one that this host took over and that has yet to serve. Such a row turns
the bit where it reads held, or once its silence, counted from the row's own
anchor (`Received::since`), is more than one restart grace old. A `Parked` or
`Closing` row is exempt from that silence while its receipt is at most `STALE_US`
old. A successor's first status turns the bit through the row it becomes, by the
same rule.

The rest of that entry stands, and so does the entry of 2026-12-27 that opens
"The status cell holds the final status of a restart held in its lineage arm".

Each side still blocks on no lock. A take of an empty cell loads two flags. A
take beside a waiting final status tries the second slot's lock, loads
`superseded`, and tries the first slot's lock only where a status waits there. A
publication into the first slot loads the second slot's flag, and beside a
waiting final status it raises `superseded` and tries the second lock. A take
beside a publication into the first slot can return nothing, and the next take
gives what waits.

The basis is the cases of `crates/kestrike/src/host/link_tests.rs`, which run
overlapping calls on one thread, at each place between two acts of a call, and
hold what they give to a small model of the cell of one lock. Such a run shows no
load that reads an older value than the last store. The loads are relaxed by the
argument at the field `superseded`, and no case claims it. A scratch run of Loom,
which stays outside the repository, found no fault in seven programs of two
threads.
