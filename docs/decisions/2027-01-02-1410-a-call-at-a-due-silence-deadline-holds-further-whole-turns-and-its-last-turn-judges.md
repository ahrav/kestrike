# 2027-01-02. A call of the request driver at a due silence deadline holds further whole turns, and its last turn judges the deadline

`Driver::turn` (`crates/kestrike/src/net/driver/mod.rs`) is one body.
Where its last hand-off of the passed time finds a silence deadline due
at a record that reads up, on which the session policy opens a session,
the hand-off leaves that one decision unjudged (`Router::signal` in
`crates/kestrike/src/net/driver/router.rs`, in its arm that opens), and
the turn asks `Driver::wait` whether it waits or judges.

A turn that waits is followed, in the same call, by a further turn:
the turn itself, whole, at the same `now_us`. It makes its one receive,
polls each client, steps, matches the INVALIDATED frames, offers and
hands over, as every turn does. The turn that does not wait judges:
each record whose silence deadline stands due is handed its passed
time, in endpoint order, and the policy's decision opens.

**The one sentence.** A call is a row of turns at one time, as a caller
makes it that calls twice at one time, which the driver's contract
allows ("at or after the time of every earlier call"), and in that row
the judgment of silence alone waits for the last turn. So each rule of
a turn holds in each turn of the call: one receive a turn, no lease
behind a turn, one read of the INVALIDATED frames a turn, the offers in
submit order, each timer once a turn, each count and the last failure.
Each road of the change is held against this sentence.

## When a turn waits

- The call's first turn waits whatever its receive returned, so one
  further turn is made at the least. A receive that returned none
  proves no empty ring: a transport can draw a batch and refuse each
  frame inside its receive, and the first turn does not read what its
  receive drew.
- A further turn waits where its own receive drew a frame from the
  transport, read as the rise of `Datagrams::rx_drawn` since the turn
  before it waited, and the frames the further turns drew have not
  reached the transport's receive ring (`Datagrams::rx_ring`, read in
  that call). A call so makes at most as many further turns as the ring
  holds frames, and one where the ring reads zero.
- No turn waits behind a recovery. Where a reclaim of the turn
  recovered the transport's device (`Datagrams::recovered`), the
  restarted device receives frames that are younger than the call's
  time, and a further turn would judge them at that time. Under the
  driver's hub one answer stands for a turn: behind a reclaim that
  recovered, no port behind the first makes the turn's reclaim, and the
  first endpoint's poll of the next turn makes the reclaim that those
  ports left out. Where the transport holds a recovery due
  (`Datagrams::recovery_due`), which the hosted loan's transport does
  from a poll that read a reset or set a frame aside until the body's
  recovery behind the call, a further turn's polls would send into a
  port that takes nothing, and the engine counts each such frame as
  sent and lost.
- A turn whose last hand-off finds no silence deadline due is an
  ordinary turn and ends the call: an accepted datagram cleared the
  deadline, or another signal took the record from up.

## The turn that waits

It runs nothing behind its hand-off and returns what the call's later
turns return, so the caller takes the last turn's time, as behind two
calls at one time. Nothing is lost or sent twice by that:

- the question: the next turn's step notes the requests that wait
  unheard again, and its own tail asks; an endpoint is asked once in a
  call, since a question starts its cooldown;
- the time at which the resting gets and puts are next read is the
  driver's state, and the last turn's tail sets it right;
- an interval that an unsent INVALIDATE or a starved put armed is armed
  again by the next turn's walk or step, which meets the same wait;
- a session that a waiting turn opened has its HELLO offered in the
  next turn's poll, in the same call.

## The last turn judges

It judges ahead of its own questions, where a turn that met no further
turn judges. It opens unless what the call's turns read or did took the
record from up or cleared the deadline: an accepted datagram, an
activating READY, an opening that the engine holds, a refusal for the
route, a sent invalidate that a withheld session ended, and what a
further turn's offers showed the policy. An endpoint that is not due is
handed its passed time once in each turn, as in each of two calls at
one time, and no deadline of it is judged by another endpoint's
waiting.

## Time

Every turn of a call works at the call's `now_us`. A turn judges its
deadlines at a time that is older than its receive by what the turn
ran before it; the further turns lengthen that by their own work, and
the ring's frames bound them. Behind a recovery, whose pause no budget
bounds, there is no further turn. While the longer call runs, what its
caller does between two calls waits: on the hosted runtime's polling
thread, the pickup of submits, cancels and a rekey, a stop's word, the
look at the port, the recovery and the snapshot's write.

## The ordinary call

A turn that leaves no silence deadline due differs from the turn as it
was in one place: behind its last hand-off stands one test of whether a
decision of the turn opened. The hand-off itself calls
`Router::signal` with the passed time, as it did, and no function
stands in that one's place. The test of the deadline stands inside
`signal`'s arm that opens: there the passed time's opening from a
record that reads up is left unjudged, unless the judgment is what
hands the time over, and the signal answers as for an opening, so the
turn reaches its own test behind that answer alone. What a call keeps
across its turns stands in one member at the driver's end, at byte
alignment, and in two flags at the router's end, which move no other
member, and `Driver::wait`, cold and out of line, reads the first. The
call's first turn runs the further turns from `wait`, one behind the
other, so a call stands two turns deep whatever their count.

## Counts

Each turn counts its own failed poll, so `failed_polls` counts turns,
as its text says. The hosted runtime's `poll_turns` counts the calls of
its polling thread. A call at a due silence deadline holds several
turns, so a span of calls can show more failed polls than
`poll_turns` rose by; the counter's text and the guide say so.

## Decisions it keeps

The entries of `docs/DECISIONS.md` of 2026-12-20 on the hub, of
2026-12-26 on the count of drawn frames and of 2026-12-27 on the
hosted configuration say that a turn makes one receive. Each stays
true of a turn. One line beside the first says that a call may hold
several turns where a silence deadline is due.

## Limits

- The reading is bounded. A call whose further turns drew the ring's
  count of frames judges with whatever stands behind them. A frame
  still queued behind a turn whose receive drew none, as one that
  failed or would block does, is judged over.
- A datagram of the owner that is read and not accepted clears no
  deadline: a HOLDER, a RESULT of a put that has ended, a frame of
  another session.
- Another consumer that draws from the transport's source between two
  turns is counted against the bound.
- An unwind inside a further turn leaves the driver's record of the
  reading standing. The hosted loop drops such a driver; a driver that
  unwound in a turn is turned no more.
- The cases run over store doubles and scripted transports. The
  hardware burst's answers to `recovered` and `recovery_due` are read
  from its source and played by a stand-in.

## Turned down

- **Passes that receive and do nothing else.** A pass does less than a
  turn, so each promise of a turn has to be put back by hand: the offer
  of an invalidate that a pass set free, the question for a request
  that a pass heard, the one count of a failed poll, the ending of a
  get whose reply a pass read. It also asks for copies of the turn's
  lines that a pass shares, marked to stand in line, and for two
  doubled rules in `net/client.rs` and `net/upload.rs`.
- **The turn's body out of line, called by the turn and by a loop.**
  The ordinary turn then runs three functions.
- **A sibling of `Router::signal` for the last hand-off.** A second
  function in that place is a second body on every turn's path, where
  the test in the arm that opens leaves the turn its one call.
- **The judgment behind the last turn's return.** The last turn's
  questions would stand ahead of it, and an endpoint that the judgment
  opens anew would be asked first.
- **A wait only where the turn's receive returned datagrams.** A
  receive that drew a batch and returned none would end the reading
  with the owner's datagram behind that batch.
- **The reading's record as an argument of the turn.** The turn's body
  would carry it through every call.
- **Further receive calls with nothing behind them, the judgment put
  off to a later call, and a word of the transport that it holds
  nothing more.** As before: the first leaves more INVALIDATED frames
  than an engine keeps and shows the policy no activation, the second
  returns from the deadline's call with no opening where the catalog
  and the guide order one, and the third is a new member of the trait
  at every implementer for what the count of drawn frames answers.
