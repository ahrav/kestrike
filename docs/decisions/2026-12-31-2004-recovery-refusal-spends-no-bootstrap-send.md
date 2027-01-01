# 2026-12-31. A HELLO or a CONFIRM that the transport refuses as recovery due stays pending and spends no bootstrap send

The engine's client (`crates/kestrike/src/net/client.rs`) reads
`DatagramError::RecoveryDue` on the send of a HELLO or a CONFIRM as a call
of which the transport took nothing, as it reads `Ok(0)`. The poll reports
`blocked` and no failure. The frame stays pending, the opening's count of
bootstrap sends stays as it stood, and the next sending poll offers the
frame again; the client's deadline names that poll one bootstrap retry
interval out at the latest. `transmit`, the client's send of one frame,
holds the reading.

A send that the transport fails, `DatagramError::Failed`, reads as before:
the poll reports its error number, and the frame counts as sent and lost, so
a failing transport still spends the opening's resends.

This replaces, for a HELLO and a CONFIRM, one sentence of the entry of
2026-12-26 in [Decisions](../DECISIONS.md) that opens "A send's returned
count holds every datagram the transport took from its caller". The
sentence reads "The engine's client reads the answer as the input-output
error the refusal gave before and offers no such frame again, so every
number and counter a hosted caller reads stands." The rest of that entry
stands.

Reason: the answer says that the transport took nothing of the call and
that the caller keeps what it offered. Read as a failed send, it spent one
of the opening's `bootstrap_attempts` on a frame that never left, and the
frame was dropped: the opening's next frame came one retry interval later,
as a resend. An opening whose every offer met a recovery due ended `Failed`
with no frame sent.

What a caller reads: for such a poll `PollReport::blocked` is set and
`PollReport::failed` is not, where `failed` held `EIO`. The request
driver counts a failed poll by `failed`, so its `failed_polls` and
`last_failure` no longer move for a HELLO or a CONFIRM so refused.

Limits: `Client::invalidate` and `Client::who_holds` send through
`transmit` as well, and both answer as before. An INVALIDATE that the
transport refuses or fails is refused as `RequestPressure` with its request
field taken, and a WHO HOLDS that the transport did not take returns
`false`. The frame that a later poll offers is the pending one, under the
bootstrap sequence it took, and that offer is no promise that it leaves: a
new opening, an abandonment, a CHALLENGE or a READY that the client
accepts, a rekey or a close can replace or drop it first. The case
`a_hello_refused_as_recovery_due_stays_pending_and_spends_no_bootstrap_send`
of `crates/kestrike/src/net/client_tests.rs` holds the reading for a HELLO
over the simulated link; no case refuses a CONFIRM so, and none runs it on
a device.
