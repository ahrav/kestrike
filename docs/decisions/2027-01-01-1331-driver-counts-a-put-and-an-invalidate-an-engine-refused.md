# 2027-01-01. The request driver counts a put and an invalidate that an engine refused, by cause, and a put's wait for a source slot, and the hosted snapshot carries the counts

The ruling was made in place of the repository's owner.

`Driver::counters` of `crates/kestrike/src/net/driver/mod.rs` gains three
members behind `stale`, and `Handle::counters` of
`crates/kestrike/src/native/hosted/handle.rs` carries each behind
`rekeys_decided`:

- `put_refusals`, the puts an engine refused at admission: `no_session`,
  `request_pressure`, `unrouted`;
- `invalidate_refusals`, the invalidates an engine refused at admission:
  `no_session`, `request_pressure`, `unrouted`, `request_numbers_spent`;
- `put_source_waits`, the puts whose supply an engine refused for want of a
  source slot.

Each count is a `u64` over the driver's life and over all its endpoints. It
counts an operation once for a cause, at the first refusal for that cause,
and no session, stop or read sets it back. Each sum saturates: a count
stands at the largest value a `u64` holds once it has reached it. In the
snapshot each member is
absent until a turn has finished and present from then on, where a zero is
a count of zero. The engine's client changes in no line: the driver counts
from what `Client::put`, `Client::invalidate_under` and `Client::supply`
return to it. The list of errors at `Client::put` names one arm of the
share's gate fewer than the engine has; this change leaves that comment
as it stands and names the arm in its own texts. The C record maps none
of the three.

**The rule of every count:** a put or an invalidate counts where an engine
was offered it and turned it down, once for each cause that an engine
gave, in the report of the turn that saw the refusal. Nothing else counts.
Each member names its cause by the engine's own answer, and by nothing
that did not happen.

## The four points decided

1. **A put's request pressure is one member, as the engine gives it.** The
   member counts a put that `Client::put` answered `RequestPressure`. The
   engine gives that one answer in each of these cases. The session's slot
   cap, the request table or the wire generations refuse the request. Or
   the owner stated a share for the active session's uploads, and the
   client's live uploads number that share or more. Or the owner stated a
   share, at most one of the request slots in effect is left and the
   client's live uploads number half of the slots in effect or more, while
   a get holds a slot or was refused for request pressure. The live
   uploads are the client's and not the session's: an upload of an ended
   session stays live while the device holds a source slot of it. The
   slots in effect are the least of the session's slot cap, the request
   table's slots and the table's cap on one peer's live requests, and half
   of them is rounded up. So the driver cannot tell the cases apart.
   Weighed against it: a member for the share's gate alone, which needs a
   further cause or a read from the engine's client, and this change takes
   nothing from that client.
2. **An invalidate has four counts, one for each answer that the engine
   gives the driver.** `invalidate_refusals.request_pressure` counts an
   invalidate that `Client::invalidate_under` answered `RequestPressure`:
   the session had no send sequence left, which ends the session and
   counts though no send call ran, or the transport did not report the
   frame taken, because the frame failed to encode or tag or the transport
   refused it or failed its send. The answer tells what the transport
   reported at that offer and nothing of delivery. A frame that the
   transport took counts nothing, the one that its device may hold among
   them, as the entry of 2026-12-26 on a send's returned count in
   `docs/DECISIONS.md` rules for every reader of that count. The engine
   answers spent request numbers with `RequestNumbersSpent`, ahead of the
   send sequence and with nothing taken from the session, as the entry of
   2026-12-25 there rules, and without a fourth member that answer would
   stand behind no count. Weighed against it: the three counts of a put,
   with the spent numbers under request pressure. Two answers of the
   engine would then share one member, and a reader could not tell a
   session that has to be replaced from a client whose numbers no session
   restores.
3. **The wait counts in the turn whose supply the engine refuses for want
   of a slot, `Slots` or `Prefix`, the supply at the put's admission among
   them, and a fragment that the engine refuses as not ready, `NotReady`,
   adds nothing.** A fragment that finds the last free slot
   kept for another fragment has no slot, also where its put sends ahead
   of the owner's READY. Weighed
   against it: a count of the refusals behind the owner's grant alone,
   which misses that put; and a count taken where the turn reads the wait
   that its step left, which misses a put that its admission found no slot
   for and that the next step supplied.
4. **The new members stand last in the order of declaration:** in the
   snapshot behind `rekeys_decided` and in the driver's counters behind
   `stale`, a put's three, an invalidate's four, then the waits. The order
   of declaration is all that this states: neither structure has a stated
   layout, and the change promises no offset and no size.
   Weighed against it: a place beside `refusals`, among the standing
   members.

## One mark for each cause

The marks behind "once for a cause" are bits of one byte of the operation,
`refused` of `Operation` in `crates/kestrike/src/net/driver/operation.rs`:
one bit for each cause of the operation's kind, and one more for a put's
wait. An operation is of one kind for its life, so the three kinds share
the byte. The byte was a member of the operation before this change, so
the change adds no member to the preallocated entry, and no turn
allocates. The marks start at zero with the operation and no session
clears one: a put that counted for a cause under one session counts
nothing for that cause under the next.

One operation can be refused for one cause at two endpoints of its slot,
and it still counts once, at the first endpoint that refuses it for that
cause. The router's walk in `Driver::turn` shows it, in the loop that opens
with `let Some(endpoint) = router.route(slot, place) else`: behind a
refusal for no session or for no route the arm
`Offered::Refused(shown) => Some(shown)` leaves the loop running, as does
the arm `Offered::NumbersSpent` for an invalidate whose client has spent
its request numbers, and `place = earlier.unwrap_or(place.max(saved) + 1)`
stands the operation at the slot's next endpoint in the same turn; a put
also stands once at an earlier endpoint that holds the route. Each
endpoint has an engine client of its own, which refuses the operation
anew. Weighed against it: marks for the engine's room and for the wait
alone, on the reading that a refusal for no session or for no route ends
its operation at that offer. That reading holds in a slot of one endpoint
and counts an operation twice in a slot of two.

## What a count does not tell

No member counts an offer, a pass of the driver's loop, a turn or a time.
An operation that no engine is offered is not refused and counts nothing:

- a request that the hosted table ends ahead of the first turn that would
  take it, at its deadline, by a cancel, by a stop or by a containment,
  which the driver never holds;
- an operation that the driver's step ends at its deadline or by its
  cancel, ahead of the turn's offers;
- an operation that a turn passes over for a fault of its endpoint, and
  one whose slot has no endpoint left;
- a put behind a put that an engine refused for its room, while the stop
  of that turn's pass stands: of two puts that wait the second counts
  nothing while it stands;
- an invalidate that waits behind a sent one of its key and interval, or
  behind a frame that its endpoint's transport refused in that turn.

A stop does not stand for the whole turn. An invalidate that an engine is
offered in that turn lifts it, as does a refusal that shows the session
policy a lost session or a withdrawn route, and a second put offered
behind the lift can be refused and counted in that same turn. One
invalidate can count under two causes: its send finds the
session's send sequence spent, which counts for request pressure and ends
the session, and its next offer finds no session. No member counts a put
or an invalidate by its outcome.

## How the counts reach the snapshot

The driver reads its counters in two parts. `Driver::common` reads every
member but the three, from the driver's own members, its clients and its
hub, with nothing of the place that holds the three. `Driver::turned_down`
reads the three. `Driver::counters`, the whole snapshot, is the first with
the second, so the list of the common members stands once.

The polling turn hands its report the common read in every turn, and the
three members only where the
driver's word, `Driver::refusals_changed`, says that the turn counted an
operation. A report that is handed none keeps the three it holds, as
a report keeps the endpoints' rows. The word covers the gets that an
engine refused as well, so a turn that refused a get alone hands its
report the three as they stand. The one function that adds to a
count sets the word, so no count moves under a false word, and the three
are written under the one take of the lock that writes the turn's other
counters. A reader finds the values it would find if every turn wrote
them. One driver reports into a shell for the shell's life, so the three
that a report keeps are that driver's. A pass of the polling thread that
finds admission closed turns the driver not at all and makes no report.
Weighed against it: the three among the counters that every turn
writes, which is less code and makes the turn's report longer by eight
counts in every turn; the turn was measured slower with it.

## Where the counts stand

The gets that an engine refused are a member of the driver, as they were
before this change. The counts of the puts and the invalidates, the puts'
waits and the word of all four stand in one block of their own, which the
driver's build allocates once. The build adds the block's size to the
charge that `Driver::charge` states, and `Driver::turn` reads and writes
the block only where it counts an operation. Outside a turn the asking of
the word takes the word from it, and the three are read from it only
behind a true word or for the whole snapshot. A put's wait is counted from
the put's own mark, behind the step or the offer whose supply the engine
refused, so the loop that steps the operations is handed no count.
Weighed against it: the counts as members of the driver, handed to each
operation's step, which is less code and leaves the build's charge as it
was; the hosted runtime's polling turn beside waiting requests was
measured slower with it. Also weighed against it: the word as a member of
the driver, beside the block; it was measured and read no lower.

This section states where the counts are allocated. It states no place in
memory, no offset and no size of any member of the driver, of an
operation or of either `Counters`.

## Four promises of this file's first form that are not kept

This file came with the change and was rewritten while the change was
reviewed. Four sentences of its first form promised more than the change
keeps. Each stands here as it was first written, whole, with what holds
in its place and who would notice.

1. **The places of the standing members.** First written: "**The new
   members stand at the end:** in the snapshot behind `rekeys_decided` and
   in the driver's counters behind `stale`, a put's three, an invalidate's
   four, then the waits. No standing member moves, so a reader of the
   standing members reads them where they were. Weighed against it: a
   place beside `refusals`, which moves every member behind it." Not
   kept: that no standing member moves. Neither `Counters` states a
   representation, so the compiler places the members of each as it
   chooses, and nothing in the build holds an offset or a size of
   either. In its place: the order of declaration, and each standing
   member under its own name with its own meaning. Who would notice: a
   program that reads either structure by offset or by size, as a copy of
   its bytes or a mirror written by hand. The tree holds none: the C
   record is a structure of its own, which the boundary fills member by
   member and which maps none of the three.
2. **The build's charge.** First written: "The byte stood in the
   preallocated entry before this change, so an entry keeps its size, the
   build's charge stands and no turn allocates." Not kept: that the
   build's charge stands, and that an entry keeps its size is no longer
   stated. The driver's build allocates one block more, the place of the
   counts, and `Driver::charge` is larger by the size of that block; the
   sum of `Config::engine_bytes_needed` of the hosted client is larger
   with it. In its place: no turn allocates; the block is allocated once,
   at the build, and debited ahead of every allocation of the build; the
   marks add no member to an entry. Who would notice: a service whose
   `dataplane.engine_bytes` was set to the exact sum of a build without
   the counts. Its start is refused at load, as
   `docs/agents/hosted-client.md` states under "Sizing the budget". A
   service that takes the limit from the sizing call of the build it
   links notices nothing.
3. **The moment at which the wait counts.** First written: "**The wait
   counts at the supply that the engine refuses for want of a slot,
   `Slots` or `Prefix`, in whichever call makes that supply, and adds
   nothing for `NotReady`.** A fragment that finds the last free slot kept
   for another fragment has no slot, also where its put sends ahead of
   the owner's READY, and `NotReady` is the grant's own answer." Not
   kept: that the count is written at the supply. The supply leaves the
   put waiting, and the driver counts the put behind the call that made
   the supply, the turn's step or the admission's offer, from the put's
   own mark, ahead of the next call that moves the put. In its place:
   point 3 above. The put counts once, in the turn whose supply the
   engine refused, whichever of the two calls made it. Who would notice:
   no reader of the counters, since a turn holds the driver for its whole
   call and a snapshot is read between two turns; a reader of the
   driver's code, and a caller that a later change puts between the
   supply and the count.
4. **The one put offered behind a stop in a turn.** First written: "A turn
   that does not offer an operation does not refuse it: behind a put
   that an engine refused for its room, a turn offers that engine no later
   put, so of two puts that wait the second counts once the first has
   gone;". Not kept: that a turn offers that engine no later put, and that
   the second counts only once the first has gone. A stop stands until
   something in the pass lifts it, as "What a count does not tell" states,
   and a second put offered behind the lift can be refused and counted in
   the turn that refused the first, while the first still waits. Why the
   pass lifts a stop there: an offered INVALIDATE ran the engine's send,
   which may have returned room to the engine or ended its session, and
   a refusal that the session policy is shown may have opened or ended a
   session, so what the engine refused the first put for may no longer
   stand. In its place: a put that no engine is offered counts nothing,
   and while the stop stands the later put is not offered. Who would
   notice: a service
   that reads `put_refusals.request_pressure` as at most one new put a
   turn for each engine, or as the order in which puts wait. With an
   invalidate between two waiting puts, both count in one turn's report.

## Performance

Measured, record held by the campaign. The bar that this change set
itself on the hosted runtime's polling turn beside waiting requests is
**not met** at the head of this change. No reading of the head's program
meets it: the last reading of this change against its base did not meet
the bar, and no commit behind the one that was read has been read. The
message of an earlier commit of this change states that a candidate met
that bar. That reading is of the candidate's program alone, and it is
carried to no later commit and not to the head. The two weighings above
that read "measured slower" are each of one form against the form beside
it and say nothing of the head against its base. The split of the
driver's read into `Driver::common` and `Driver::turned_down` claims no
speed.

## Not shown

The driver's cases run on a scripted clock over the simulated link. The
snapshot's cases run at the handle's shell with no polling thread. Six
run the polling body on the case's thread over the mock port, at scripted
instants of the runtime's clock, and one runs a polling thread over the
simulated link, where a put waits for a source slot.
No case ran on a device. `Prefix` is counted as `Slots` is, and no case
drives it: the driver supplies a put's fragments in order, and by the
engine's rule the fragment it supplies is the one that the last free slot
is kept for. No case of the driver drives an upload of an ended session
against the next session's share: the engine's own case of one such
upload holds the gate's premise, and the driver counts the engine's
answer. No case of a put holds the stop's lift behind a refusal that the
session policy is shown; the case of the lift drives an INVALIDATE that
the transport took.
