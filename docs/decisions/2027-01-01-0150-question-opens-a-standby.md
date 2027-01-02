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

## Superseded

These are former sentences of the header and of the guides, each with its place.
The text that stands at that place now supersedes them. A figure that a run read
is left out, as [the decision on run figures](2026-12-31-0915-run-figures.md)
asks, and `[...]` marks its place.

### What a get that a cancel ends shows

- `crates/kestrike-c/include/kestrike.h`, the comment on `kestrike_cancel`: "A
  get that a cancel ends ahead of its wait enters that reading from one boundary
  on, the configuration's `silence_floor_us`: where a frame of the get was sent
  in a turn ahead of the one that takes the cancel, and the turn that takes the
  cancel comes at or past one floor behind the get's admission, it reads as a
  get its own wait ended at that instant."
- `docs/agents/c-interface.md`, the item on the cancel: "A get that a cancel ends
  ahead of its own wait shows the client silence of the owner from one boundary
  on, the configuration's `silence_floor_us`: where a frame of the get was sent
  in a turn ahead of the one that takes the cancel, the client accepted no
  datagram of the owner since the get's admission, and the turn that takes the
  cancel comes at or past one floor behind that admission, the get counts as one
  its own wait ended at that instant."
- `docs/agents/hosted-client.md`, under "Cancel": "Such a get shows the session
  policy silence where three conditions hold together: the transport took its
  first frame in a turn ahead of the one that carries the cancel to the engine,
  the client accepted no datagram of the owner since its admission, and the turn
  that carries the cancel to the engine comes at or past one floor behind the
  turn that admitted the get."
- The same guide, under "Silence does not name a successor": "A get that cancel
  decides at or past the floor, with its first frame taken in an earlier turn and
  no datagram accepted since its admission, counts as a get its wait ended
  there." This one still stands, and the sentence behind it now says that an
  earlier turn is one with an earlier time.

They are false of two turns that have one and the same time. `Operation::shown`
of `crates/kestrike/src/net/driver/operation.rs` compares the two times and
counts no turn: `if taken_us >= decided.decided_us { return None; }`. One case
shows it. Its first row takes the frame and the cancel in two turns of one time,
past the floor, and the get shows no silence. In its second row the cancel's turn
comes one microsecond later, and the get shows it:

- `net::driver_tests::sessions::a_get_whose_frame_and_cancel_meet_two_turns_of_one_time_shows_no_silence_and_a_microsecond_later_it_does`

What a caller loses against the former sentences: two turns of one time show no
silence. A get that a cancel ends so opens no session behind a restart of the
owner in place, and the client waits for a later request to show the silence.

### What a waiting purge meets at a takeover

All of them stood in `docs/agents/hosted-client.md`, under "A service that only
invalidates", in the paragraph on a successor on another host:

- "A purge whose deadline is still open at the READY ends `Failed` in that turn,
  and every other ends `Expired` at its deadline."
- "No purge submitted ahead of that READY was acknowledged, [...], and each key's
  first submit behind it was."
- "So no deadline of a purge rides out a takeover: [...]"

Three cases show them false, in this order. In the first, the former owner's
endpoint is polled ahead of the successor's, so the purge that waits there ends
one turn behind the READY, and a deadline or a cancel of that turn comes first.
In the second, a purge that waited unsent behind an equal one goes to the
successor in the READY's turn and is acknowledged there under the deadline that
it had ahead of the takeover. In the third, the successor serves and writes the
page of a key's first purge behind the purge's deadline, so that purge ends
`Expired`:

- `net::driver_tests::owners::a_purge_sent_to_the_former_owner_ends_in_the_turn_of_the_successors_ready_or_in_the_next`
- `net::driver_tests::owners::an_invalidate_behind_one_pending_at_the_former_owner_goes_to_the_endpoint_that_holds_the_route`
- `net::driver_tests::owners::a_keys_first_purge_behind_the_successors_ready_is_acknowledged_where_the_answer_meets_its_deadline`

What a service loses against the former sentences: the READY is no receipt. The
service cannot take the READY's turn as the end of each purge that it sent ahead
of it, a purge that it submitted ahead of it as one that no owner acknowledged,
or a first submit behind it as done. It reads each purge's own ending.
