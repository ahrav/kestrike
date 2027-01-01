# 2027-01-01. The stopper's case of four deliveries reads the stopper's sends and feeds its deliveries

The case
`each_delivery_sends_one_sigterm_and_the_last_signal_is_the_runs_as_in_the_script`
of `crates/kestrike-tools/src/chaos_harness/stopper_tests.rs` reads each
`pidfd_send_signal` of the stopper's thread through a listener, `hearing`
of the tools' process support, and makes each delivery behind the command's
own itself: at the report of the first, the second and the third SIGTERM
the listener sends the process the next stop signal and answers once the
handlers have counted and stored it. Ahead of its first send it waits
until the command's own signal stands stored. The stopper does not change,
and no other case of the file changes.

Reason: the case counted the lines that the command's trap wrote and let
the command pause between its signals. Two SIGTERMs that stand pending
together are one run of the trap, SIGKILL can cut the last line, and the
pauses raced the stop wait on a loaded host. A right stopper so read three
lines where the case required four.

What the case holds: the exit, the run's signal, its reason and no fired
deadline; four deliveries, four SIGTERMs and, behind them, SIGKILL alone;
at each SIGTERM's report one delivery for each SIGTERM so far; the result
of each wait and each send of the listener; a line of the command's trap at
the second report; and the stop wait by three orderings of instants, with
no bound on a duration.

What it gives up, and which case holds that:

- The count of four lines at the command. No case holds it: the count is
  the listener's record of the stopper's sends.
- An upper bound on how late SIGKILL goes.
  `each_stop_signal_sends_sigterm_and_sigkill_follows_the_first_one_by_the_stop_wait`
  holds one.
- Several deliveries found by one look. No look of this case finds more
  than one. The instant of SIGKILL that a later SIGTERM keeps is held as
  well by
  `the_first_sigterm_sets_sigkill_one_stop_wait_ahead_and_a_later_sigterm_keeps_that_instant`.
  No case of the file holds one SIGTERM for each of several deliveries
  found in one look.

Four budgets bound the case, and a host that overruns one fails it under a
right stopper: each poll of the listener ends after 20 seconds; the
listener answers for 30 seconds; the process that runs the case alone has
its limit; and the case's own stop wait is 4 seconds. The case fails a
right stopper whose host holds the feed of the deliveries longer than that
wait, since a look that begins at or behind the instant SIGKILL is due
sends SIGKILL ahead of the SIGTERM for the delivery fed inside that look.
The case asserts that the third SIGTERM's report stands ahead of that
instant: behind it, the record of signals does not tell a right stopper
from one that sends a SIGTERM for a delivery that none of its looks found.
The last ordering reads SIGKILL at the listener's report, so it passes a
SIGKILL that goes early by less than the listener's delay.
