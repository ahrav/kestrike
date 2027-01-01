# 2027-01-01. The request driver keeps a due silence deadline's judgment back, for a bounded count of turns, while the hub's one receive draws frames

At its last hand-off a turn of the request driver
(`Driver::turn` in `crates/kestrike/src/net/driver/mod.rs`, through
`Router::tick` in `crates/kestrike/src/net/driver/router.rs`) keeps the
passed time from one endpoint's session policy where three things hold
together: that endpoint's record reads up with its silence deadline
due, that endpoint's poll accepted no datagram, and the hub's one
receive of that turn drew at least one frame from the transport. What
the receive drew is the rise of the transport's count of drawn frames
(`Datagrams::rx_drawn`) across that call, whichever endpoint the frame
was filed for and whether it was filed, dropped as a stranger's or
refused inside the receive. Any draw counts, a short one too.

The time is kept back in at most `k = max(1, ceil(R / B))` turns of one
due silence, the deadline's own turn the first of them, so the judgment
moves by at most `k` turns. `R` is the transport's receive ring
(`Datagrams::rx_ring`, read at the driver's build) and `B` the hub's
batch, the least batch of the clients. The count of such turns is the
endpoint's own. It starts anew only at a last hand-off that finds no
silence deadline due at a record of the endpoint that reads up, so a
silence that stays due is granted the turns once, and no endpoint's
count moves another's. Worked by hand: `k` is 64 at a ring of 512 and a
batch of 8, and 1 at a ring of 0 and a batch of 8.

A panel of three judges ruled this form in place of the repository's
owner. It is the reading that the entry of 2026-12-26 in
[Decisions](../DECISIONS.md) that opens "The transport's trait
`Datagrams` gives the frames drawn so far" names as the member's one
reader.

The invariant: only the policy opens a session, one at a time, and only
a datagram that the endpoint's poll accepted clears a silence deadline.
The read-through gives the policy no signal and clears no deadline. It
keeps one signal, the passed time, from a record that reads up with a
due silence deadline, and from no other: a record that reads down or
holds an opening is handed the passed time in every turn, so a down
record's next opening and the abandonment of an opening come as they
did. The decision function, its table, its proof and what counts as
heard are unchanged. The turn makes no second receive and sends no
probe, the transport's trait gains no member, and the poll's report
gains no field.

Reason: a turn makes one receive call of at most one batch. A datagram
of the owner that stood in the transport behind the frames of that call
was not weighed when the silence deadline came due, so the driver
opened a session over an owner that answers, and that opening's READY
ended the gets in flight `Failed` and the puts `Unknown`. A count the
receive returned does not show it: a transport that refuses frames
inside its receive returns fewer than it drew, or none, and on a
transport of one queue a batch filed for another endpoint leaves the
due endpoint's poll with nothing.

What it rests on, as premises of the read-through and none of its
bound: no receive but the hub's one call draws from the transport's
source between the turn's two reads of the count, so the rise is that
call's draw; the transport hands datagrams over in arrival order and
keeps the owner's for this hub; the frames ahead of the owner's
datagram at the deadline's turn, with that datagram, are no more than
the ring holds; and each receive call draws the lesser of the hub's
batch and what stands ready, which takes a transport whose own batch is
at least the hub's. Under them `k + 1` receive calls have room for more
frames than the ring holds. They need not draw that many: they draw
what stands ready, the owner's datagram among it. The driver reads no
batch of its transport and refuses none: the program `kestrike-client`
sets each client's batch no higher than the dataplane's
(`Start::hosted` in `crates/kestrike/src/native/hosted.rs`), and the
load of a hosted configuration compares the two nowhere.

What it costs: an opening behind frames that no poll accepts, and a
relaunch's HELLO under them, come up to `k` turns later. Each such turn
returns a time at or before its own, so a caller that turns at each
returned time makes it at once. A WHO HOLDS that is due is attempted in
a turn that keeps the time back, where the turn would have opened
before, since the record still reads up. Each turn reads the
transport's count twice, around its one receive, and tests each
endpoint's record once at its last hand-off.

Four residuals stand, each an opening over an owner that answers: a
backlog past the bound; a receive that drew none while the transport
holds frames, as one that failed or would block does; a datagram of the
owner that the transport hands over out of order or loses; and one that
arrives behind the turn that judges the deadline.

Not shown: the driver's cases run over the simulated link and a test
transport around it. No run on a device stands behind this decision,
and it claims no hardware credit.

Rejected:

- A deferral that reads the poll's received and accepted counts. It
  misses a receive that the transport cut short by its own refusals,
  and a batch filed for another endpoint.
- Further receive calls in the deadline's turn. They change the
  client's poll and the rule that a turn reads the engine's kept
  INVALIDATED frames once.
- A word of the transport that it holds nothing more. It is a new
  member of the trait at every implementer.
