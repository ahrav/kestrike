# 2027-01-02. A send call that the transport refuses as recovery due is the last call of its pass

`send_staged` (`crates/kestrike/src/net/client.rs`) makes the send calls
for a poll's request frames, a group of datagrams to a call. It now ends
its calls at a call that the transport answers
`DatagramError::RecoveryDue`. The call counts as a failed one, as it did:
the poll records the input-output error number. Every datagram that the
call carried counts as sent and lost, and no call follows it in that pass.
The rule holds for whichever call of a pass meets the answer. A HELLO or a
CONFIRM leaves by a call of its own ahead of the request frames: where the
transport refuses that call so, the opening spends the attempt and drops
the frame, as before, and the pass ends there, with no call for its
request frames, which it has not staged.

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

## The frames that no call carried

A pass stages its frames ahead of its calls, so a refused call can leave
staged frames behind it that no call carried. Nobody refused those. Two
histories of a poll are therefore two cases:

- The refused call carried every frame that was left of the pass. Each is
  lost, nothing of the pass is due, and the next poll makes no call for it.
  The case
  `a_call_refused_as_recovery_due_behind_a_taken_prefix_keeps_the_prefix_and_loses_what_it_carried`
  holds it for GET frames behind a prefix that the transport took.
- The refused call left staged frames behind it. The case
  `a_call_refused_as_recovery_due_is_the_last_of_its_poll_and_its_frames_are_offered_no_second_time`
  refuses a call of CANCELs and a GET and leaves two CANCELs that no call
  carried.

A frame that no call carried leaves its request as it stood ahead of the
pass's staging, and the answer arms no retry clock. `refused_retry_us` is
written where a call took nothing with no error, and, as before, where PUT
DATA frames of the pass failed to seal. So behind a pass that ended at this
answer a client with a due frame names an immediate wake
(`Client::next_deadline_us`), for every pass that sealed what it staged,
and the next poll offers those frames, each for the first time. The case
`a_get_admitted_behind_a_pass_that_ended_at_a_recovery_due_leaves_at_the_wake_the_client_names`
holds the wake against a GET whose wait ends ahead of one retry interval:
it leaves at the named wake and is not ended there.

By kind, in the three functions that put a frame back on both roads, this
answer and a call that took nothing:

- A GET, a CANCEL and an ACK are due again, and a GET counts as not handed
  over (`FetchCore::unsend`, as before). The CANCEL, the PUT CANCEL and the
  final ACK of a request that the client gave up or completed earlier go
  back on the record that the wire slot keeps, by their own wire request
  ID, whichever request stands in the table.
- A PUT's control frame is due again with its retry time and its count of
  sends as they stood (`UploadCore::handed`). The staging's one send goes
  back once, and only where the staging counted one: a BEGIN and its
  PREPARE that no call took give back one send between them, and a BEGIN
  that the pass's budget cut from its PREPARE gives back none. An upload
  that sends its PREPARE ahead of the owner's answer is led by its BEGIN
  again, whichever of its frames was not taken. A cancelled upload stages
  one PUT CANCEL each time it is due.
- A PUT DATA frame is due again, and its count of sends loses what the
  staging added, which is nothing at a full count (`UploadCore::unsent`).
  The count of fragments sent falls only where the send was the fragment's
  first.

A PREPARE never goes alone behind a BEGIN that its call lost: an owner
that no BEGIN reached drops a PREPARE that was sent ahead of its answer,
so the frame would spend one of the upload's sends and reach nothing.
Where a call refused so carried the BEGIN and no call carried
the PREPARE, the pair's one send stands and the two wait for the upload's
retry. A BEGIN that the pass's budget cut from its PREPARE and that its
call lost waits in the same way, with the lost BEGIN counted as the
staging's send; that holds behind a call that the transport failed with
another error as well, where the PREPARE went alone before
(`UploadCore::lost`). Behind a call that took nothing of the PREPARE, both
frames are due again, the BEGIN ahead of the PREPARE, as before.

That is custody and no promise of delivery. A frame that was put back can
still be overtaken by what ends or replaces its request: an ended request,
a session that was replaced or withheld, a spent send sequence, a
deadline, and, for a final ACK, the next request on its wire slot, whose
GET drops the kept record where it is handed over.

## Where the recovery runs

The next poll stands behind the recovery in each transport of the crate.
The port's burst recovers inside its reclaim, which each poll makes last.
The hosted loan makes the cleanup half at the poll's ask and the recovery
half behind the turn's publication, ahead of the next turn; behind a
closed admission it begins no recovery, and no poll follows: the driver's
close offers once and ends at the refusal. The hub's port makes the
transport's reclaim once a poll.

`Datagrams` promises the recovery at "a later `reclaim`", so a transport
may put it off over more than one poll. Such a transport is polled without
a wait until its recovery runs. Each such poll loses every frame that its
refused call carried, one at least, and a lost frame comes back only at its
request's own retry time, so as many polls follow each other without a
wait as frames are due, and no more. The case
`a_transport_that_defers_its_recovery_is_polled_at_once_until_it_runs_and_each_poll_loses_frames`
counts the polls and the wakes over a test transport that runs its
recovery at its third reclaim.

## Cases and limits

The cases of `crates/kestrike/src/net/client_tests/packed.rs` named above
run over the simulated link, with
`a_hello_refused_as_recovery_due_is_the_last_call_of_its_pass`,
`behind_recovery_due_a_prepare_waits_for_the_retry_with_the_begin_that_its_call_lost`,
`a_begin_cut_from_its_prepare_that_its_call_lost_waits_for_the_retry_and_counts_one_send`,
`a_control_frame_that_no_call_took_gives_back_the_one_send_its_staging_took_and_no_more`,
`a_put_data_frame_that_no_call_took_goes_again_under_the_count_of_its_earlier_sends`
and
`a_call_that_takes_nothing_arms_the_retry_clock_behind_a_failed_call_and_behind_a_refused_pass`.
The cases of `upload_ahead_tests.rs`, `upload_sent_prefix_tests.rs` and
`fetch_tests.rs` under `crates/kestrike/src/net/` hold the three
functions by themselves, and
`a_put_whose_begin_the_link_lost_behind_a_full_link_publishes_at_its_repeated_begin`
of `driver_tests/put_ahead_boots.rs` holds the repeated BEGIN against an
owner.

Limits. A failed call that loses a BEGIN whose PREPARE the same pass
staged is followed, as before, by a call that carries the PREPARE: the cut
of a pass stands at recovery due alone. An upload whose BEGIN left and
whose PREPARE the session's spent send sequence refused, or whose report a
turn's unwind cut off, still reads `NotStarted`. The cases of the hosted
runtime's threaded scene stage no pass of more datagrams than one call
carries, so the hosted order is held over the loan by
`the_frames_that_no_call_carried_leave_behind_the_loan_s_recovery_half_and_at_a_closed_admission_by_the_close`
of `crates/kestrike/src/net/client_tests/packed.rs`, with the recovery half
made behind each poll as the runtime's loop makes it behind a turn. No case
runs on a device.
