# 2026-12-31. Each slot of the status cell has a lock and an occupancy flag of its own

A take that overlaps the publication of a final status gives the status that
waits in the first slot. A publication into the first slot that overlaps a take
of a lone waiting final status is accepted, where that take read the first
slot's flag false (`StatusCell` in `crates/kestrike/src/host/link.rs`).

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
  try of the second slot, and a call that looks at that slot under its lock drops
  a final status below it. So the discard is owed to the publication and to no
  take: it holds where a take has the second slot at the publication, and where a
  park takes its own status back ahead of the agent. A take that reads the first
  slot's flag cleared by such a park has to read the raise as well, so a take
  clears that flag with `Release` and loads it with `Acquire`. A publication of a
  final status clears `superseded`, so a final status that comes behind a later
  incarnation's status waits for its take as it did, and the agent drops it where
  it has received a status of a later incarnation.

A take that reads the first slot's flag false holds no lock of that slot: a
`Starting` publication beside it would be refused by that lock. One that read the
flag true can find the slot emptied by a park's own take. It then refuses a
publication for the length of its look, as one lock did in that moment, and a try
that finds the slot free is accepted. One state that both sides claim would
remove that refusal; it is a new mechanism for a moment that a retry covers.

This replaces one sentence of the entry of 2026-12-20 in
[the decisions](../DECISIONS.md) that opens "A bring-up held on a warm load that
ended `Collided`": "A take that the final status's publication refuses returns
nothing, as a take refused by any publication, and the next take gives what
waits." A take that such a publication keeps out of the second slot gives the
first slot's status, and returns nothing where none waits there or another call
holds that slot. With it goes that entry's statement that both statuses reach the
agent in one turn: they do on the terms that the comment of `StatusCell::take`
states.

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

One more sentence of that entry stands whole: "The entry reaches a report where
a seal falls due while its latch stands and the report's entry cap leaves it a
place; where the agent takes the successor's first status ahead of that seal, no
report holds it, as for an unloadable hold." Its first half leaves out three
terms beside the cap: the entry has to encode, no final or last status that the
agent keeps of that volume for a later report may take its place (`Agent::seal`
of `crates/kestrike/src/host/agent.rs`), and the report has to be sealed while
the latch stands. A report that has room can still be refused: where the decoder
refuses a value of the host itself, such as a recovery gauge that reads more
used than its limit, or where the report's sequence has no successor or its next
due time does not fit (`Writer::seal` of `crates/kestrike/src/failover/report.rs`).
It then stays due, and a later turn seals it with the entry only if the latch
still stands. The second half of that sentence has one exception: a `Starting`
status of the successor that carries the exit label `held`, no entry and no
tenure. That status leaves the latch of either hold in place, and it starts the
latch's restart grace only where no grace runs yet (`Agent::latch` and
`Agent::carry`), so a report that seals while the latch stands can hold the
entry. Behind every other first status of the successor no report holds it. The
order of a start, STARTING-ORDER of `crates/kestrike/src/host/mod.rs`, had that
exception already, by the label alone: the latch "clears on that `Starting`
status when the exit label is absent or differs from `held`", and behind one
labelled `held` it persists until the grace expires or an event that the rule
names clears it, "so a report can carry the earlier latch past the new
incarnation's bump".

The rest of that entry stands, and so does the entry of 2026-12-27 that opens
"The status cell holds the final status of a restart held in its lineage arm".

Each side still blocks on no lock. A take of an empty cell loads two flags. A
take beside a waiting final status tries the second slot's lock, tries the first
slot's lock where that slot's flag reads true, and loads `superseded` where it
holds the second slot and was refused no first one. A
publication into the first slot loads the second slot's flag, and beside a
waiting final status it raises `superseded` and tries the second lock. A take
beside a publication into the first slot can return nothing, and a later take can
give what waits.

A take and a publication that nothing orders can stand in either order. A take can
then give a final status that the publication superseded, or give it ahead of a
status that the publication added behind it, as one lock gives them where the
take goes first.

The basis is two sets of cases. Those of `crates/kestrike/src/host/link_tests.rs`
plant whole calls inside another call on one thread, at five places: three in a
take and two in a publication into the first slot. They build in the test target
`failover_unit`, which each run of the workspace's suite holds, and show no load
that reads an older value than the last store and no two calls that each wait
partway. Those of `crates/kestrike/src/host/link_model.rs` run the same
`publish` and `take` on two threads under Loom, in the Loom lane's module
`link_model` and within the bounds that the file states. Both hold what the calls
give to one small model of the cell of one lock.
The Loom cases fail where either half of the `Release` and `Acquire` pair is
relaxed.
