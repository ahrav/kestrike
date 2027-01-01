# 2027-01-01. A purge's question opens the slot's standby

Where an invalidate that waits unheard makes a WHO HOLDS due at an
endpoint whose record reads up, and that endpoint holds the slot's route
when it is read behind the attempt to send the question, the request
driver shows each endpoint of the slot that then reads as not holding the
route an unrouted refusal. One whose record reads up goes down, and its
next opening falls due one opening time behind the showing at the latest.
Any other record stays as it is. `Router::show_standbys` of
`crates/kestrike/src/net/driver/router.rs` holds the rule. It asks the
router's own test for the route, shows the signal that exists, and adds no
timer, no schedule and no configuration field.

Reason: a client process that sent only invalidates could stay at an
owner that was gone until the process restarted, changed its key or sent
a get or a put. Its shard had moved from one listed host to another while
it had no request out, so it still counted on its session with the first,
which the route had left, and no opening of that endpoint fell due. The
second host was then lost and the first took the shard over again. Each
later purge was admitted at the standing session of the lost owner, asked
that owner alone and ended `Expired`, and an invalidate's ending shows
the session policy no silence. No receipt was wrong, but none of the
client's purges reached the owner that served.

For a caller:

- With punctual turns, and where a service's purges follow one another
  without a gap at a route holder that reads up, each unheard until it ends
  more than the question's first wait behind its admission, the opening of
  the successor's endpoint, where its record reads up, falls due within one
  question interval, one question's wait and one opening time of the first
  of them: 24, 9 and 25 ms under the program's values. The handshake comes
  on top. The bound holds where no get and no put makes a question due
  beside the purges: such a question shows nothing while the purge that
  waits is younger than the first wait, and it starts the 24 ms anew.
- The successor's READY settles no earlier purge by itself. A purge that was
  sent and still waits ends `Failed` once its own endpoint's poll withholds
  the session, which can be one turn behind the READY, where its deadline, a
  cancel or a matching acknowledgement does not come first. A fresh purge
  can go to the successor.
- The question itself changes nothing of the session that asks. The
  questions' schedule, and what a get, a put and a cancel show the policy,
  stay as they were. The purge is sent once and ends `Acknowledged` on the
  owner's INVALIDATED alone.
- A client with no purge out, and with no opening left by one, sends
  nothing more than it did.

The price stands beside a live owner whose page write takes longer than
the question's first wait. Where such questions fall due 24 ms apart, both
opening ticks run on time and the READY of a standby that answers at a lower
tenure leaves it up at the second question behind the one that opened it,
every second question opens it: its openings start 48 ms apart under the
program's values, and a handshake follows each. Questions further apart can
each open it. An opening that stands scheduled goes on behind the last
purge. A standby that answers none is tried again inside the policy's
backoff from there on, which waits at most 100 ms from a failed opening to
the next under the program's values, as any listed address with no owner
process is, also while the client is idle.

Two other roads were not taken:

- **An expired invalidate counted as silence.** A purge at a live owner
  waits for the write of its coverage page and can expire ahead of it. An
  expiry that showed silence would open a session beside the good one, and
  that session's READY ends the gets and the puts in flight.
- **An opening at every session that the route withholds.** It opens
  sessions for a client that has nothing waiting, and a standby that
  answers at a lower tenure is withheld again at each READY, so its
  openings would not end.

This adds to the entry of 2026-12-27 in [Decisions](../DECISIONS.md) that
opens "A sent invalidate that waits with no datagram of its endpoint
accepted since its admission asks WHO HOLDS". That entry and its three
limits stand: a purge that makes no question due, for its short deadline
or for a datagram it drew, schedules no opening by its wait.
