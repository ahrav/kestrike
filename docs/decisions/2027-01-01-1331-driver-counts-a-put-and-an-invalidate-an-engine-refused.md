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
return to it. The C record maps none of the three.

## The four points decided

1. **A put's request pressure is one member, as the engine gives it.**
   `Client::put` returns one cause for each gate of its admission. Two are
   the arms of the share's gate: where the owner stated a share for the
   session's uploads, the live uploads hold that share, or the one request
   slot left is kept for a get while uploads hold half of the slots or
   more, because a get holds a slot or was refused for request pressure.
   The others are the session's slot cap, the request table and the wire
   generations. So the driver cannot tell them apart. Weighed against it:
   a member for the
   share's gate alone, which needs a further cause or a read from the
   engine's client, and this change takes nothing from that client.
2. **An invalidate has four counts.** The engine returns spent request
   numbers to the driver beside no session, no route and request pressure,
   and without a fourth member that refusal would stand behind no count.
   Weighed against it: the three counts of a put, with the spent numbers
   under request pressure, which would count under that cause a frame
   that no send was tried for.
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
   layout, and the change promises no offset.
   Weighed against it: a place beside `refusals`, among the standing
   members.

## One mark for each cause

The marks behind "once for a cause" are bits of one byte of the operation,
`refused` of `Operation` in `crates/kestrike/src/net/driver/operation.rs`:
one bit for each cause of the operation's kind, and one more for a put's
wait. An operation is of one kind for its life, so the three kinds share
the byte. The byte stood in the preallocated entry before this change, so
an entry keeps its size and no turn allocates.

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
A turn that does not offer an operation does not refuse it: behind a put
that an engine refused for its room, a turn offers that engine no later
put while the stop stands, so of two puts that wait the second counts
nothing while it stands; an invalidate that the engine takes in that turn
lifts the stop, and a second put offered behind it can be refused and
counted in that same turn;
an invalidate that waits behind a sent one of its key and interval, or
behind a frame that its endpoint's transport refused in that turn, counts
nothing. One invalidate can count under two causes: its send finds the
session's send sequence spent, which counts for request pressure and ends
the session, and its next offer finds no session. No member counts a put
or an invalidate by its outcome.

## How the counts reach the snapshot

The polling turn hands its report the three members only where the
driver's word, `Driver::refusals_changed`, says that the turn counted an
operation, and a report that is handed none keeps the three it holds, as
a report keeps the endpoints' rows. The word covers the gets that an
engine refused as well, so a turn that refused a get alone hands its
report the three as they stand. The one function that adds to a
count sets the word, so no count moves under a false word, and the three
are written under the one take of the lock that writes the turn's other
counters. A reader finds the values it would find if every turn wrote
them. Weighed against it: the three among the counters that every turn
writes, which is less code and makes the turn's report longer by eight
counts in every turn; the turn was measured slower with it.

## Where the counts stand

The gets that an engine refused stand in the driver, where they stood
before this change. The counts of the puts and the invalidates, the puts'
waits and the word of all four stand in a place of their own off the
driver's memory. The driver's build allocates that place once and adds
its size to the charge that `Driver::charge` states, so the driver's
charge is larger by that size, and `Driver::turn` reads and writes the
place only where it counts an operation. A put's wait is counted from the
put's own mark, behind the step or the offer whose supply the engine
refused, so the loop that steps the operations is handed no count.
Weighed against it: the counts as members of the driver, handed to each
operation's step, which is less code and leaves the build's charge as it
was; the hosted runtime's polling turn beside waiting requests was
measured slower with it.

## Not shown

The driver's cases run on a scripted clock over the simulated link. The
snapshot's cases run at the handle's shell with no polling thread, and
four run the polling body on the case's thread over the mock port.
No case ran on a device. `Prefix` is counted as `Slots` is, and no case
drives it: the driver supplies a put's fragments in order, and by the
engine's rule the fragment it supplies is the one that the last free slot
is kept for.
