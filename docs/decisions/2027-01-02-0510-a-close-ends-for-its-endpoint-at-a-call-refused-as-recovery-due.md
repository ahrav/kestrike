# 2027-01-02. A close ends, for its endpoint, at a send call that the transport refuses as recovery due, and its report keeps the failure

`Client::close` (`crates/kestrike/src/net/client.rs`) ends its passes at a
send call that the transport answers `DatagramError::RecoveryDue`. The call
is a failed one, as in a poll: the report holds the input-output error
number in `failed`, and each frame that the call carried counts as gone
out and lost. That client makes no further call. Where a CANCEL or a PUT
CANCEL is left that no call carried, the report sets `blocked` beside
`failed`; where the refused call held the last of them, it sets `failed`
alone, as before. The failure is never told by `blocked` alone.

`blocked` keeps its meaning, that CANCELs stayed unsent. A close's pass
offers what the engine holds due: the CANCEL of each request that the
close or an earlier call ended, the CANCEL or PUT CANCEL of a request that
the client gave up earlier while its owner may still hold it, and the
final ACK of each completed request whose ACK still waited. A final ACK
that is left behind a call refused so sets `blocked` nowhere: it is no
CANCEL. `FetchCore::cancel_due` reads the question over the records that
the close's loop reads, and tells a CANCEL and a PUT CANCEL from a final
ACK, also where a left PUT CANCEL shares its wire slot with a final ACK.
Behind a send that took nothing with no error, `blocked` is set as before,
whatever is left.

Of each frame of a close one of three things holds: the transport took
it, which counts in `sent`; a call carried it and lost it, where the
transport failed the call or refused it so, which shows in `failed`, and
it is not sent again; or no call took it, and it stays unsent.

A close reads its own passes alone. It starts with no note of an earlier
poll, so a poll that was refused so and whose reclaim ran the recovery
leaves the close free to send.

"No further call" is said for each endpoint, and not for the driver's whole
close. `Driver::close` (`crates/kestrike/src/net/driver/mod.rs`) closes
each endpoint's client in endpoint order and folds their reports, as it
did: one client's pass ends alone, and the close of each endpoint behind it
is made. So a close over several endpoints makes at most one call so
refused for each endpoint.

Before this change a close read the answer as it reads any failed call, and
went on in two ways:

- Inside the pass. A refused call of several CANCELs lost its leading
  CANCEL alone, and the pass called again for the CANCELs behind it. The
  transport refused that call in its turn. So each CANCEL of the call but
  the first was offered again, once for each CANCEL ahead of it, and all
  of them were lost.
- Behind the pass. The loop staged the next CANCELs and made the next
  call, a pass at a time, into a transport that had answered that it takes
  nothing until its recovery ran. Each such call was refused.

No CANCEL left on either way.

This replaces no standing sentence. It keeps each of these as it is, and
the first three are the ones that the loop went past:

- the doc of `Client::close`: the close "sends the CANCELs in turns of at
  most `batch` until every one went out or the transport refuses a send",
  and "`blocked` means CANCELs stayed unsent". A call refused as recovery
  due is such a refusal.
- the doc of `Driver::close`: "A send the transport refuses ends that
  client's pass alone, so the whole close makes at most one refused send
  call for each endpoint and waits for nothing."
- the hosted runtime's invariant THE STOP CLOSES THE DRIVER ONCE, AHEAD OF
  THE PORT'S STOP (`crates/kestrike/src/native/hosted/runtime.rs`): the
  pass "ends, for that endpoint alone, where the transport refuses a send".
- the doc of `Driver::close`: "A CANCEL whose send the transport failed
  counts as gone out and lost: it shows in `failed` and not in `blocked`."
  That holds for each CANCEL of the refused call.
- the hosted client's guide (`docs/agents/hosted-client.md`, under "What a
  service can and cannot tell"): "a close that sends two CANCELs, of which
  the transport takes the first with its post uncertain and refuses the
  second so, records the input-output error for the second and goes on."
  In that history the refused call holds the last CANCEL: the report
  counts one datagram sent and holds the input-output error number, with
  `blocked` unset, and the close returns to the driver, which closes the
  next endpoint.

Three texts gain sentences and keep their own. Under NO RECOVERY BEHIND A
CLOSED ADMISSION, the hosted runtime's "the burst answers each frame of
the close `RecoveryDue`" is followed by the statement that the burst
answers each call that it is offered so, that the first such answer ends
that endpoint's pass, that the frames which the call carried are lost and
that the frames behind it are not offered. The docs of `Client::close` and
of `Driver::close` gain what a pass offers, the three things that hold of
a frame, and what `blocked` says behind a call refused so.

Reason: the answer says that the transport takes nothing until its
recovery ran, and a close runs no reclaim, so each further call of that
close meets the same answer.
[The decision on the last call of a pass](2027-01-02-0500-a-call-refused-as-recovery-due-is-the-last-of-its-pass.md)
states the same for the calls inside one pass.

Limits: a close consumes the client, so a frame that stays unsent is not
offered again, and the owner ends such a request by its own wait. The
hosted stop closes its driver once and reads no report. Two cases of
`crates/kestrike/src/net/client_tests.rs` hold closes of one client over
the simulated link.
`close_ends_at_a_call_refused_as_recovery_due_and_its_report_keeps_the_failure`
holds a refused call with a CANCEL left behind it, the history of the
guide's sentence, a close that no call refuses, and a call that the
transport fails with `EIO`, behind which the close goes on.
`close_says_by_blocked_that_a_cancel_no_call_carried_stayed_unsent_and_not_a_final_ack`
holds a batch of one whose first CANCEL is refused, a close behind a poll
that was refused so and whose reclaim ran, final ACKs alone behind a call
refused so, and the same final ACKs behind a call that took nothing.
`cancel_due_reads_a_left_put_cancel_beside_the_final_ack_on_its_wire_slot`
of `crates/kestrike/src/net/fetch_tests.rs` holds the question itself. No
case closes a driver of several endpoints over a transport that answers
so, and none runs on a device.
