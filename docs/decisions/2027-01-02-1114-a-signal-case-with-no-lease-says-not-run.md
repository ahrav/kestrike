# 2027-01-02. A signal case of `red-green` holds its read by a lease or by a trace, and an arm that nothing holds says `not run` and fails a run that asks for its body

Four cases of `crates/kestrike-tools/tests/red_green/signals.rs` send
SIGTERM during the read of a leg's evidence, behind its runner's exit.

- `a_signal_waits_once_the_runner_has_exited`, for the base leg, and
  `a_signal_after_the_head_runner_exits_lets_the_run_finish`, for a last
  leg, hold that read by a lessor's write lease on the leg's standard
  output, as before.
- `a_signal_waits_once_the_runner_has_exited_where_no_lease_holds_the_read`
  and
  `a_signal_after_the_last_runner_exits_lets_the_run_finish_where_no_lease_holds_the_read`
  hold it with no lease. The lessor takes none, as on a mount that
  grants none, and the case traces the one thread of the role that runs
  the tool (`crates/kestrike-tools/tests/red_green/tracer.rs`): it lets
  that thread run from one stop to the next until it enters the open of
  the leg's `attempt-1.stdout`, which it knows by the path the call
  gives, sends the signal while the thread stands there, and detaches
  ahead of its assertions on the run.

Each arm that runs asserts what the lease's arm asserted: the run's end,
the marks `released` and `freed`, the legs and the receipt.

An arm that nothing holds calls `not_run` of
`crates/kestrike-tools/tests/red_green/support.rs`: it writes `not run:`
with its reason on standard error, and it fails where the environment
holds `KESTRIKE_REQUIRE_BODY`, the variable under which a run asks for
the body of each case. That is the lease's arm on a mount that grants no
write lease, and the trace's arm on a host that lets no process trace
its child.
`red_green::signals::an_arm_that_nothing_holds_is_not_run_and_fails_a_run_that_asks_for_its_body`
starts itself as a child for each of the two, with and without the
variable, and reads the line and the failure.

Reason: on a mount that grants no lease the lease's arm ended with no
signal sent and the case passed, so a run there counted a case that had
held nothing. The reader opens a regular file alone and waits at no FIFO
(`crates/kestrike-tools/src/red_green/evidence.rs`), and the kernel
holds an open or a read of a regular file only under a lease, so a hold
that needs none has to stop the reading thread itself. A broken lessor
and a lessor that does not decide in time fail the case, as before, and
are no such mount.

What the trace reaches: the seize asks no option that follows a fork, a
clone or an exec, so the trace stands on that one thread. The role names
the thread and starts the run only behind the case's word on the seize,
so the trace stands ahead of each leg's start, and the case reads from
the kernel that no process the thread started on its way is traced. The
detach takes the trace off, and so does the end of the tracing thread.
A seccomp listener in the role's own process was not taken for the
hold: its filter passes to every process the run starts and cannot be
taken off again.

The lessor takes the word `unleasable` behind its marker, under which it
acts as on a mount that grants no lease. No file of the tool changes.
