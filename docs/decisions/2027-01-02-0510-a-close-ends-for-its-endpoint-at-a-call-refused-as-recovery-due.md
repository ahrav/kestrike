# 2027-01-02. A close ends, for its endpoint, at a send call that the transport refuses as recovery due, and its report keeps the failure

`Client::close` (`crates/kestrike/src/net/client.rs`) ends its passes at a
send call that the transport answers `DatagramError::RecoveryDue`. The call
is a failed one, as in a poll: the report holds the input-output error
number in `failed`, and each CANCEL that the call carried counts as gone
out and lost. That client makes no further call. Where CANCELs are left
that no call carried, the report sets `blocked` beside `failed`; where the
refused call held the last of them, it sets `failed` alone, as before. The
failure is never told by `blocked` alone.

"No further call" is said for each endpoint, and not for the driver's whole
close. `Driver::close` (`crates/kestrike/src/net/driver/mod.rs`) closes
each endpoint's client in endpoint order and folds their reports, as it
did: one client's pass ends alone, and the close of each endpoint behind it
is made. So a close over several endpoints makes at most one call so
refused for each endpoint.

Before this change the close's loop went on behind such a call wherever
the refused call had held the last frames of a pass: it staged the next
CANCELs and offered them, a pass at a time, to a transport that had
answered that it takes nothing until its recovery ran, and each call was
refused. No CANCEL was offered twice, and none left.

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

One text gains a sentence and keeps its own: under NO RECOVERY BEHIND A
CLOSED ADMISSION, the hosted runtime's "the burst answers each frame of
the close `RecoveryDue`" is followed by the statement that the first such
answer ends that endpoint's pass and that the frames behind it are not
offered. The doc of `Client::close` gains a sentence that says the same of
the report.

Reason: the answer says that the transport takes nothing until its
recovery ran, and a close runs no reclaim, so each further call of that
close meets the same answer.
[The decision on the last call of a pass](2027-01-02-0500-a-call-refused-as-recovery-due-is-the-last-of-its-pass.md)
states the same for the calls inside one pass.

Limits: a close consumes the client, so a CANCEL that stays unsent is not
offered again, and the owner ends such a request by its own wait. The
hosted stop closes its driver once and reads no report. The case
`close_ends_at_a_call_refused_as_recovery_due_and_its_report_keeps_the_failure`
of `crates/kestrike/src/net/client_tests.rs` holds four closes of one
client over the simulated link: a refused call with a CANCEL left behind
it, the history of the guide's sentence, a close that no call refuses, and
a call that the transport fails with `EIO`, behind which the close goes on.
No case closes a driver of several endpoints over a transport that answers
so, and none runs on a device.
