# 2026-12-31. A case that leaves a started request unanswered bounds the end of its runtime

A case of the request words whose end can meet an entry of the table in
use ends its runtime through `dropped` of
`crates/kestrike/src/native/hosted/words_tests.rs`: the runtime is dropped
on a thread, and `stop_returned` waits for that thread's return inside its
bound. An entry can be in use there where the case left a request that a
turn had started without its owner's answer: the owner took no turn, or
the step's limit cut the request.

This adds to the entry of 2026-12-29 in [Decisions](../DECISIONS.md) that
opens "A case of the hosted runtime bounds its wait for a stop". That
entry bounds a stop that meets an entry of the table in use. Such a case
holds no completion at its end, and an entry can still be in use there:

- Where a wait ended the request at its limit behind the turn that
  started it, the table wrote the terminal, and the polling thread owes
  the terminal and the retirement until a turn behind the limit reports
  them. A request that expired in its entry, ahead of any turn that would
  start it, leaves the polling thread nothing to report.
- Where the driver ended the request, the retirement stands for a later
  turn while the engine keeps the request: a get until its CANCEL has
  left, and a put while the device holds one of its source slots. An
  engine that keeps nothing lets the turn that ended the request report
  the retirement with the terminal.

Reason: the drop joins the polling thread. On the case's own thread a
stop that met such an entry and did not return would hang the case, and
one hung case keeps the test program from the end at which the failed
cases' messages are printed.

The fact stands once, at `dropped`. Six cases of the request words end
through it or bound their stop for the same reason:
`a_put_that_published_unread_and_was_then_left_unanswered_replies_with_its_published_attempt`,
`a_put_refused_and_then_left_unanswered_names_the_status_of_its_latest_refusal`,
`a_request_no_owner_answered_passes_as_no_miss_and_no_put`,
`a_concurrent_step_makes_no_get_behind_its_deadline`,
`a_reply_that_passes_the_frame_is_answered_by_a_short_failed_line`, whose
puts a limit of one millisecond can cut behind their start, and
`a_put_the_owner_refuses_is_put_again_and_its_reply_names_the_last_status`,
which keeps its stop and that stop's outcome.

Limits: a case that fails an assertion still drops its runtime on its own
thread as it unwinds, with no bound. The plain call stays where no entry
can be in use at the end, as the entry of 2026-12-29 has it: each request
of the case has had its terminal taken and given back, each loan is
returned, and no request that a turn started is without its retirement.
An owner's answer alone is no such ground.
`a_serial_get_starts_no_read_behind_its_deadline` keeps its plain drop:
its gate stood shut from ahead of the get's submit until the step
returned, so no turn started the get, and the step gave back the
completion of the get its wait ended.

Five cases of the runtime's own module stop on a thread under the entry
of 2026-12-29 as it stands, each for an entry that is in use at its stop.
In three the entry is a request of the case's own:
`a_stop_that_closes_admission_inside_a_turn_whose_post_is_uncertain_begins_no_recovery`
and
`a_get_answered_in_a_recovering_turn_that_sends_behind_its_poll_s_ask_reads_its_hit_through_its_wait`
of `crates/kestrike/src/native/hosted/runtime_tests.rs`, and
`a_get_in_the_last_entry_of_a_table_of_waiting_puts_is_admitted_ahead_of_them`
of `crates/kestrike/src/native/hosted/runtime_tests/upload_share.rs`, whose
stop's thread keeps the get's completion until the stop has returned. Two
stop a runtime that a turn's unwind contained, whose get ended
`Contained` and stays counted in use behind a stop that discharges
nothing:
`a_turn_that_unwinds_contains_the_runtime_and_its_release_still_runs_to_its_end`
and `a_turn_that_unwinds_with_a_get_in_flight_closes_no_driver` of
`crates/kestrike/src/native/hosted/runtime_tests/contained.rs`, both
through `stop_returned`. Their runtime reaches the stop's thread inside a
`ManuallyDrop` and leaves it on that thread alone: the closure of a
thread the system refuses is dropped where the thread was asked for, and
a contained runtime dropped on the case's own thread parks it.
