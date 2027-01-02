# 2027-01-02. A view of the shard reads each of its two records once, in two calls in order

An owner looks at its records once in each view period. The view reads the
volume record, and behind that answer the shard record, each once and in a
request of its own (`Job::View` in `crates/kestrike/src/host/lane.rs`). A
volume answer that withdraws the store client, such as a version below one
that the client has read, ends the view there with no shard read. A client
that was withdrawn before sends neither read. The fleet's check of the
untouched shards holds an owner to that count again (`untouched` in
`crates/kestrike/src/net/takeover_history_tests/fleet/oracles.rs`): as many
shard-record reads as volume-record reads, whatever version either returned,
and no joint call (`read_all`) that the count below holds.

This takes the place of two entries of 2026-12-27 in `docs/DECISIONS.md`. The
one that opens "A view of the shard sends its two reads in one store call"
sent both reads at once and read the shard record again behind a volume
record that had moved. The one that opens "A view whose second shard read is
unavailable" said what that second read returned when it failed.

**Why.** Three reviewers of three makers held that change against the rule
before it. None found a right run that the older rule fails. The second
shard read repaired an order that the joint call itself had lost.

**What has to hold together.** A view makes at most one read of each record
and no read of another one. A check uses a shard read taken at or behind a
point at which the volume record held the value that the check judges
(READ-ORDER of `failover::poll`). An owner learns of the end of its
attachment, of a new owner and of a raised epoch no later than with two calls
in order.

**The forms that were held against it, by reading.**

- One call, with the volume value that the client held before it judged
  beside the new shard read. Four judgments need both records of one view:
  the volume's state under the shard record, the standby's enrollment and
  limits, the pairs to drop, and the poll's verdict. Each of them would learn
  of a moved volume record one view later.
- One request that gives both records at one point, which the store's class
  could do with `TransactGetItems`. The service rejects such a read while a
  write of one of its items is under way, so a view could lose both reads in
  the moment in which a record changes. It also counts two read units for
  each item where a strongly consistent `GetItem` counts one.
- Both send their shard read at the view's start. With two calls it goes out
  behind the first answer, so a new owner that commits in between is seen in
  this view and not in the next one.

**What it gives up.** A view over records that stand still takes two round
trips to the store where the joint call took one. A tenure's first view and
the view behind a failed one took two before as well, and a view behind a
moved volume record could. A suffix step that falls due behind a view waits
for both, so a writer can wait longer, and under enough pressure a write can
be refused that the joint call would have let through. The refused writes in
the first entry of 2026-12-27 were counted on the code of that day and say
nothing of today's. The reviewers held that a gain in served writes does not
show the older count to be wrong.

**What stays.** The count of a deposed tenure's reads (`DeposedViews`) is a
question of its own and is not turned here. Its check admits one shard read
more for each counted joint call. A `read_all` of a host counts one where its
answers leave a version of a volume record standing that is new to that host.
So a call that finds two such versions counts one, and a call whose shard
record the fleet serves from an earlier version counts none. The count looks
at no other key of the call. No owner makes such a call.
