# 2027-01-02. A call of the request driver at a due silence deadline makes further whole turns at the same time and judges the deadline behind the last

`Driver::turn` (`crates/kestrike/src/net/driver/mod.rs`) makes one turn.
Where that turn's last hand-off finds a silence deadline due at a
record that reads up, on which the session policy opens a session, the
call leaves that one decision unjudged (`Router::tick` in
`crates/kestrike/src/net/driver/router.rs`) and makes the turn again,
whole, from its receive to that hand-off and at the same time: the
receive, each endpoint's poll, the step, the match of the INVALIDATED
frames, the offers with their sends, and the hand-off. It makes such
further turns until one of three things ends the reading:

- a turn leaves no silence deadline due: the endpoint's poll accepted a
  datagram, which cleared the deadline, or another signal took the
  record from up;
- a turn's receive drew no frame from the transport;
- `k = max(1, ceil(R / B))` further turns are made, where `R` is the
  transport's receive ring (`Datagrams::rx_ring`, read at the driver's
  build) and `B` the hub's batch, the least batch of the clients.

Then, in that same call, each record whose deadline still stands due is
handed its passed time, in endpoint order, and the policy's decision
opens (`Router::judge`). The WHO HOLDS and the returned time follow
once, behind that judgment and from the call's last turn.

What a turn's receive drew is the rise of the transport's count of
drawn frames (`Datagrams::rx_drawn`) across the turn. It holds a frame
filed for another endpoint, dropped as a stranger's or refused inside
the receive. The count is read between two turns of such a call. The
first turn's draw is not read, so one further turn is made whatever
that receive drew.

Worked by hand: `k` is 64 at a ring of 512 and a batch of 8, and 1 at a
ring of 0 and a batch of 8.

## The invariant it keeps

Only the policy opens a session, and the passed time is weighed last,
behind everything the call read. The judgment is the policy's own
decision on the passed time, carried out where every other action of
the policy is carried out. The decision function, its table, its proof
and what counts as heard are unchanged. Only a datagram that the
endpoint's poll accepted clears a silence deadline. The driver sends no
probe, the transport's trait gains no member, and the poll's report
gains no field.

Each further turn is a turn to every rule of the driver, of its hub and
of its router: one receive of at most one batch, behind the finish of
the turn before; one poll of each client; one read of the INVALIDATED
frames the engine kept; one activation seen where a poll's state
changed; its own count of a failed poll. It is the first turn's code at
the one time. Each timer of an engine and of the policy that a turn
fires arms itself at a later time, so none fires in two turns of one
call, and a turn writes no terminal where one stands. A session that a
turn of the call opens for another endpoint has its HELLO offered in
the next turn's poll, as behind every opening.

## Why the judgment stays in the call at the deadline

Two records of the obligation catalog and the hosted client's guide
state that the turn at the later of a request's end and one silence
floor past its admission opens, and that the opening's HELLO leaves
from the next turn on. A service that turns at each returned time rests
its time back to a relaunched owner on those words. This form keeps
them: the call at the deadline is the one that opens, and the HELLO
leaves in the next call's poll.

## What one call can cost

`k` turns more, in the call at a due silence deadline that no accepted
datagram cleared: that call makes at most `k + 1` receives, polls, steps
and offers. Every other call makes one turn and reads nothing for the
reading: the count of drawn frames is read by no call whose turn left
no due deadline, and the test that finds a due deadline stands in the
arm of the decision that opens a session. While the longer call runs,
what its caller does between two calls waits: on the hosted runtime's
polling thread, the pickup of submits, cancels and a rekey, a stop's
word, the look at the port and the snapshot's write.

## The residuals that stay

The reading finds the owner's datagram where the transport hands
datagrams over in arrival order and keeps the owner's, where the frames
ahead of that datagram at the call's first receive, with that datagram,
are no more than the ring holds, and where each receive call draws the
lesser of the hub's batch and what stands ready. What is left is an
opening over an owner that answers: behind more frames than the call's
`k + 1` receives draw, which a ring that fills again while the call
reads can bring; behind a receive that drew none while the transport
holds frames, as one that failed or would block does; where the
transport hands the owner's datagram over out of order or loses it; and
where that datagram arrives behind the judgment.

Not shown: the driver's cases run over the simulated link and test
transports around it. No run on a device stands behind this decision,
and it claims no hardware credit.

## Turned down

- **The judgment put off to a later turn**, for a bounded count of
  turns while a turn's receive draws frames. It lets the turn at the
  deadline return with no opening where the words above order one, and
  it moves the opening's HELLO by as many turns. Keeping it would have
  taken sentences of the catalog and the guide that say less.
- **Further receive calls in the deadline's turn with no turn around
  them.** They break the rule that a turn reads the INVALIDATED frames
  its engine kept once behind its one receive, since the engine keeps 64
  between two reads and drops the next; they post a second batch
  against the receive pool's control reserve ahead of the hub's finish;
  and they change what one poll of the engine's client receives.
- **A word of the transport that it holds nothing more.** It is a new
  member of the trait at every implementer.
