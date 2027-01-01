# 2026-12-31. A close ends at a CANCEL that the transport refuses as recovery due and reports it unsent

`Client::close` (`crates/kestrike/src/net/client.rs`) ends its pass at a
send call that the transport answers `DatagramError::RecoveryDue`, as at one
that returns `Ok(0)`. It makes no further call. The CANCELs of that call
and those behind it stay unsent, and the report reads `blocked`, with `sent`
counting the datagrams that earlier calls of the close took. The refusal
records no failure of its own: `failed` still holds what another call of
the close, or a frame that failed to encode or tag, recorded there. A
close of which the transport takes every frame reads unblocked, as before.

The close sends through the client's two sends of request frames, whose
reading of the answer
[the decision on request frames so refused](2026-12-31-2025-recovery-refusal-keeps-request-frames-due.md)
states. This entry states what a close's caller reads. The request
driver's close folds its clients' reports, so its `blocked` reads true
where a client's close met the refusal. Each client's pass ends alone, so
a close over several endpoints makes one refused call for each endpoint at
most.

Reason: `blocked` tells the caller that the transport refused a send of
the close, so that a frame the close held due stayed unsent: a CANCEL, a
PUT CANCEL or the final ACK of a completed GET. `dropped` and `failed` tell
of the frames that the close dropped unsent or that a failed call lost.
Read as a failed send, the refusal left `blocked` false and `failed` at
`EIO`, and the driver's close reads a failed CANCEL as one that went out
and was lost. The report so said that the transport had been handed every
CANCEL where it had taken none. The close also went on to offer each
further CANCEL to a transport that had answered that it takes nothing
until its recovery ran.

Limits: a close runs no reclaim and consumes the client, so a CANCEL that
stays unsent is not offered again, and the owner ends such a request by
its own wait. The hosted stop closes its driver once and reads no report.
The case
`close_stops_at_a_cancel_refused_as_recovery_due_and_reports_it_unsent` of
`crates/kestrike/src/net/client_tests.rs` holds the two reports for a close
of one live GET over the simulated link. No case refuses a later call of a
close that sends several CANCELs so, and none runs on a device.
