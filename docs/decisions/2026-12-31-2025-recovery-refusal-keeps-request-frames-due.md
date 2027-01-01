# 2026-12-31. A send of request frames that the transport refuses as recovery due keeps its frames due and ends the turn's sends

The engine's client (`crates/kestrike/src/net/client.rs`) reads
`DatagramError::RecoveryDue` on a send of request frames as a call of which
the transport took nothing, as it reads `Ok(0)`. Both of its sends of
request frames hold the reading: the one call that `send_batch` makes for a
turn whose frames are one datagram of fetch frames, and each call of
`send_staged`.

The refusal ends the turn's sends. The datagrams that earlier calls of the
turn took count as sent, and no datagram of the refused call counts as
lost. The refusal sets `blocked` and records no failure of its own:
`failed` still holds what else the same poll recorded there, a failure of
its receive, of another of its calls, or of a frame that failed to encode
or tag. Each frame from the
refused call's first on stays due: a GET, an ACK and a CANCEL are put back,
the fragment of a PUT DATA frame is due again, and a PUT control frame that
the call carried is handed and due again, each as behind `Ok(0)`. One frame
is not put back: the final ACK that the client kept for a completed GET,
where the same poll staged the first GET of a later request on that GET's
wire slot or one of its calls carried such a request's BEGIN. That request
drops the kept receipt, and its arrival ends the earlier GET at the owner.
A later poll that sends offers each frame that stays due, within its batch
and from its cursor, under a new send sequence. Of the
prefix that the transport took such a poll offers no frame but the BEGIN of
an upload whose PREPARE stood behind that prefix: until an AUTHORITY or a
READY answers that upload, its BEGIN goes again ahead of its PREPARE, since
the last datagram of a prefix can be one that the device did not send. The
client's deadline names the next poll one retry interval out at the latest.

A call that the transport fails, by `DatagramError::Failed` or
`DatagramError::Closed`, reads as before: it loses its leading datagram,
which counts as sent and lost, the poll reports the failure, and the next
call offers the datagrams behind it.

This replaces, for the frames of a request, the sentence of the entry of
2026-12-26 in [Decisions](../DECISIONS.md) that opens "A send's returned
count holds every datagram the transport took from its caller" which
[the decision on a HELLO or a CONFIRM so refused](2026-12-31-2004-recovery-refusal-spends-no-bootstrap-send.md)
replaced for those two frames: "The engine's client reads the answer as
the input-output error the refusal gave before and offers no such frame
again, so every number and counter a hosted caller reads stands." With
both decisions the sentence holds for no frame of the client. The rest of
that entry stands.

Reason: the answer says that the transport took nothing of the call and
takes nothing until its recovery ran. Read as a failed call, it cost the
call's leading datagram, and the client called again for the datagrams
behind it, which the transport refused in their turn. So a turn consumed
every datagram behind the prefix that the transport had taken, with none
of them sent. A GET so consumed waited for its retry time and counted a
retry of a frame that never left, a PUT frame waited for its upload's, and
a CANCEL was not offered again.

What a caller reads: the refusal sets `PollReport::blocked` and writes
nothing to `PollReport::failed`, where it wrote `EIO`, and
`PollReport::sent` counts the prefix alone, as before. The request driver
counts a failed poll by `failed`, so the refusal alone no longer moves its
`failed_polls` and `last_failure`, which a hosted service reads through
its counters; a failure that the same turn recorded beside the refusal
still moves both. The refusal and the next offer count no retry of their
own; a GET whose retry had fallen due ahead of the refusal keeps that one
counted.

Limits: the refusal gives no send sequence back. A frame that is put back
takes a new sequence when it is staged again, as behind `Ok(0)`, so the
session's sequence moves on by the frames the turn staged. The next offer
is no promise that a frame leaves: an ended request, a session that was
replaced or withheld, a spent send sequence or a deadline can each stand
before it. `Client::close` sends through the same two sends, so its pass
reads the answer in the same way. `Client::invalidate` stays a send of one
frame that its caller repeats. The cases
`a_lone_get_refused_as_recovery_due_stays_due_for_the_next_poll` of
`crates/kestrike/src/net/client_tests.rs` and
`a_call_refused_as_recovery_due_puts_back_exactly_its_frames` of
`crates/kestrike/src/net/client_tests/packed.rs` hold the reading for GET
frames over the simulated link. No case refuses an ACK, a CANCEL of a
poll or a PUT frame so, and none runs on a device.
