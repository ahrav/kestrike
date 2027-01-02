# 2027-01-02. A send call that the transport refuses as recovery due is the last call of its pass

`send_staged` (`crates/kestrike/src/net/client.rs`) makes the send calls
for a poll's request frames, a group of datagrams to a call. It now ends
its calls at a call that the transport answers
`DatagramError::RecoveryDue`. The call counts as a failed one, as it did:
the poll records the input-output error number. Every datagram that the
call carried counts as sent and lost, and no call follows it in that pass.

Before this change the function read the answer as it reads any failed
call: it counted the call's leading datagram alone as lost and called again
for the datagrams behind it. Where the refused call carried more than one
datagram, that next call offered frames a second time inside one pass,
ahead of any recovery, to a transport that had answered that it takes
nothing until its recovery ran. The transport refused each such call in its
turn, so the datagrams were lost one call after another and none left. The
change takes those calls away. What a caller reads stays: the poll's
report, the failed turn that the request driver counts, the number that
`last_failure` holds, and the state in which the pass leaves each frame
that a call carried.

This replaces no entry. It keeps these standing sentences as they are, and
the code now holds their words on no second offer inside one pass as well:

- the entry of 2026-12-26 in [Decisions](../DECISIONS.md) that opens "A
  send's returned count holds every datagram the transport took from its
  caller": "The engine's client reads the answer as the input-output error
  the refusal gave before and offers no such frame again, so every number
  and counter a hosted caller reads stands."
- the contract of `DatagramError::RecoveryDue` in
  `crates/kestrike/src/net/datagram.rs`: "The engine's client offers none
  again: it records the answer as an input-output error and goes on."
- the hosted client's guide (`docs/agents/hosted-client.md`, under "What
  the last failure holds" and "What a service can and cannot tell"): the
  client records the answer as a failure with `EIO`, so that poll can count
  as a failed one, and "The engine's client offers no such frame again".

A request whose frame was lost so goes on by the protocol's own retry, as
before: a GET leaves again at its retry time, as a fresh frame under a
fresh sequence, and counts a retry; a PUT frame waits for its upload's
retry; a CANCEL is not sent again.

Limits. The change stands in `send_staged` alone. The one call that
`send_batch` makes itself, for a pass whose frames are one datagram of
fetch frames, had no call behind it. A HELLO or a CONFIRM leaves by a call
of its own ahead of the request frames: where the transport refuses it so,
the opening spends the attempt and drops the frame, as before, and the pass
still makes its call for the request frames, none of which was offered
before. Frames that the pass staged behind the refused call, and that no
call carried, stay due as behind a call that returns `Ok(0)`, and a later
poll offers them for the first time. That is custody and no promise of
delivery: an ended request, a session that was replaced or withheld, a
spent send sequence or a deadline can each stand before that offer.

The case
`a_call_refused_as_recovery_due_is_the_last_of_its_poll_and_its_frames_are_offered_no_second_time`
of `crates/kestrike/src/net/client_tests/packed.rs` holds the change for
GET frames over the simulated link, for a call refused whole and for a call
refused behind a prefix that the transport took. No case refuses a PUT
frame, an ACK or a CANCEL of a poll so, none leaves staged frames behind
the refused call, and none runs on a device.
