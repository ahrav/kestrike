# 2027-01-02. A call of the request driver at a due silence deadline reads on in passes that receive and do nothing else, and judges the deadline behind the last

`Driver::turn` (`crates/kestrike/src/net/driver/mod.rs`) is one body.
Where its last hand-off of the passed time finds a silence deadline due
at a record that reads up, on which the session policy opens a session,
the call leaves that one decision unjudged (`Router::tick` in
`crates/kestrike/src/net/driver/router.rs`) and reads on
(`Driver::read_on`), in passes. One pass is:

1. the hub's one receive of at most one batch;
2. for each endpoint, in order, the client's `Client::read_into`
   (`crates/kestrike/src/net/client.rs`), which takes what the hub
   filed for it, gives the upload core the owner's word where it
   accepted a datagram, and makes the shard-route check. It runs no
   other line of a poll: no expiry, no timer, no bootstrap resend, no
   send, no reclaim. The owner's word marks what the next poll sends
   for an ended upload that waited for it, as a poll's own timer pass
   marks it (`UploadCore::heard` in `crates/kestrike/src/net/upload.rs`);
3. behind each client, what a turn does with a poll's report: the
   count of the accepted datagrams, the signal `Heard` ahead of the
   signal of the engine's state, THE ROWS' WORD, whether the session
   became active and whether the client withheld it, and the READY
   check; and once for the pass, the count of a failed receive;
4. the hub's finish, which drops each lease that nobody took;
5. the match of the INVALIDATED frames, and behind it the ending of
   the invalidates that an activation or a withheld session of the
   pass leaves. The engine keeps 64 INVALIDATED frames between two
   reads, so each pass reads them.

No step, no supply, no offer, no question and no hand-off of the passed
time runs in a pass. What a pass took stands for the next call's step
as what that call's poll takes stands for it: the marks of the gets and
puts that a read touched stay in their client until that poll drains
them, and the engine expires no get whose outcome a pass's frame
decided. The returned time says "at once" wherever a pass received a
datagram.

The reading ends where no silence deadline stands due, where a pass's
receive drew no frame, and where the frames the passes drew have
reached the transport's receive ring (`Datagrams::rx_ring`, read in
that call). One pass is made at the least. Then, in the same call, each
record whose silence deadline still stands due is handed its passed
time, in endpoint order, and the policy's decision opens
(`Router::judge`). The WHO HOLDS follows once, behind that judgment,
for the operations that the body's step found unheard.

## The rules it keeps

- A datagram of the owner that stands in the transport's ring when a
  due silence deadline is met is read ahead of the judgment.
- The call at a due silence deadline is the one that judges it. It
  opens unless what the call read took the record from up or cleared
  the deadline. The signals of a pass that can do so: `Heard`, which an
  accepted datagram shows and which clears the deadline; `Activated`,
  which starts the next generation; `Reopened`, where the engine holds
  an opening that a late CHALLENGE began; `Unrouted`, which the READY
  check shows at an activation over a recovering slot and which a
  slot's recovery shows its other endpoints; and `Lost`, which a sent
  invalidate shows where a withheld session of the pass ended it, and
  which opens at once. A waiting INVALIDATE is offered to nobody in a
  pass, so it meets no refusal ahead of the judgment.
- A pass gives no frame to the transport, admits nothing and fires no
  timer. So no frame meets a port that owes a recovery, each timer of
  the policy and of an engine fires once a call, and an endpoint that
  is not due differs from a call that read on for nobody by what it
  read and by nothing else.
- No lease, no INVALIDATED and no activation is lost between two
  passes.

Only the policy opens a session. The decision function, its table, its
proof and what counts as heard are unchanged: only a datagram that a
client accepted clears a silence deadline. The transport's trait gains
no member and the poll's report gains no field.

## The bound, in passes

Each pass draws at least one frame or ends the reading, so a call makes
at most as many passes as the ring holds frames, and one at a ring of
zero. Where each receive draws a full batch the passes are
`max(1, ceil(R / B))`, `R` the ring and `B` the hub's batch: 64 at a
ring of 512 and a batch of 8, 1 at a ring of 0. A pass makes one
receive of the hub and one read of each endpoint's client. The bound
counts frames and not receive calls, so a port whose own batch is below
the hub's is read through as far as one whose batch is the hub's.

The count of drawn frames (`Datagrams::rx_drawn`) is read around each
pass's receive. Its rise is this driver's own draw only where no other
consumer draws from the transport's source between the two reads. The
driver owns its hub, and a transport that shares its source with
another receiver is outside what the reading reads rightly: nothing is
built for it.

A port whose reset was read hands a receive no frame, so the reading
ends there and the call judges, as a call that made one receive does.
That gives up no datagram: the recovery behind the call empties the
ring. A reset that nobody has read yet is read by the next call's
service; a pass only receives.

## What one call can cost

The passes, in the call at a due silence deadline that no accepted
datagram cleared. Every other call runs the body and one test of what
its hand-offs left. While the longer call runs, what its caller does
between two calls waits: on the hosted runtime's polling thread, the
pickup of submits, cancels and a rekey, a stop's word, the look at the
port, the recovery and the snapshot's write.

## One copy, and where two stand

What a turn does with a client's report, the count of a failed receive,
the match of the INVALIDATED frames and the ending of the invalidates
behind it each stand in one copy that the body and a pass share
(`Driver::told`, `count_failed`, `acknowledge`, `outlived`), marked to
stand in line, so the body holds them as it held its own lines.

The compiler holds a function in line in the body where the body is its
one caller, and takes it out of line in every call once a pass calls it
too. So the functions that a pass shares with the body are marked to
stand in line in both: the hub's receive and finish, the port's
receive, the filing's three, the burst's and the loan's receive, and
the two functions of the client's namespace that give the owner's word.
The port's hand-over is a type of its own in place of a closure. The
client's receive is built once for each sink type, so the pass's read
has a sink type of its own and with it an instance of that receive of
its own, which leaves the body's instance its one caller.

Two copies stand in two places. `Client::read_into` makes the
shard-route check in a copy of `Client::withhold_unrouted`, statement
for statement: a call of that function from the pass takes it out of
line in every poll, and a mark at it to stand in line changes how the
compiler builds the turn, where the copy leaves the turn as it is built
without the pass's read. `UploadCore::heard` holds the two lines of the
upload core's timer pass that give the owner's word, so that pass holds
no call for them. A change of one of two such copies is a change of
both.

## Decisions it leaves not kept, and those it keeps

Two entries of `docs/DECISIONS.md` say that a turn makes one receive:
the one of 2026-12-20 on the hub and the one of 2026-12-26 on
`Datagrams::rx_drawn`. Each is not kept at the call that meets a due
silence deadline, which makes further receives; a line at each names
this file. Each holds for every other call, and inside the reading one
live batch stands at a time, behind the finish of the one before.

Kept: the entry of 2026-12-26 on a get's first hand-over, since a get
that a call admits is handed to the transport by no pass of that call,
which `net::driver_tests::owners::an_endpoint_that_is_not_due_sends_and_offers_as_beside_a_call_that_read_on_for_nobody`
holds; and the entry of 2026-12-22 on a reset's recovery, since no pass
sends or offers behind a reset that the call's poll read, which
`net::driver_tests::sessions::a_get_admitted_behind_a_reset_that_the_deadlines_poll_read_leaves_once_behind_the_recovery`
holds over a transport that answers as the burst does between that
reading and the recovery.

## Limits

What is left is an opening over an owner that answers:

- where as many frames stand ahead of its datagram as the call draws;
- where a pass's receive drew none while the transport holds frames, as
  one that failed or would block does;
- where the transport hands that datagram over out of order, loses it,
  or receives it behind the judgment;
- where the client reads it and does not accept it: a HOLDER, and the
  RESULT of a put that the call's own step ended `Unknown` and retired
  ahead of it.

A reset of the port that no service has read stands unread through the
passes of a call, which receive on the port's first reading of that
call. The cases run over the simulated link and test transports around
it; no run on a device stands behind this decision.

## Turned down

- **Further whole turns at the deadline's time.** Each is a sending,
  offering and timer pass as well. A get that the first turn admitted
  loses its first send into a port whose reset that turn's poll read;
  an endpoint that is not due sends and offers more than in a call that
  read on for nobody; and a repeated offer can take the record down
  ahead of the judgment. A pass adds to a receive only what reads it,
  and so has none of the three.
- **Further receive calls with nothing behind them.** They leave more
  INVALIDATED frames than an engine keeps between two reads, hold a
  second batch against the receive pool ahead of the hub's finish, and
  show the policy no activation and no withheld session. A pass adds
  the client's read, the handling of its report, the hub's finish and
  the match with its ending.
- **The judgment put off to a later call.** It lets the call at the
  deadline return with no opening where the catalog and the guide
  order one.
- **A word of the transport that it holds nothing more.** It is a new
  member of the trait at every implementer.
