# 2027-01-02. A signal case of `red-green` whose read no lease holds says `not run` and fails a run that asks for its body

Two cases of `crates/kestrike-tools/tests/red_green/signals.rs` send
SIGTERM during the read of a leg's evidence, behind its runner's exit:
`a_signal_waits_once_the_runner_has_exited` for the base leg, and
`a_signal_after_the_head_runner_exits_lets_the_run_finish` for a last
leg. A lessor holds that read by a write lease on the leg's standard
output. On a mount that grants no such lease each arm now calls
`not_run` of `crates/kestrike-tools/tests/red_green/support.rs`: it
writes `not run: the mount grants no write lease, so nothing holds the
read of the <leg>'s evidence` on standard error, and it fails where the
environment holds `KESTRIKE_REQUIRE_BODY`, the variable under which a
run asks for the body of each case. Where the lessor holds its lease,
each arm asserts what it asserted: the run's end, the marks `released`
and `freed`, the legs and the receipt.

Reason: on such a mount the arm ended with no signal sent and the case
passed, so a run there counted a case that had held nothing. A broken
lessor and a lessor that does not decide in time fail the case, as
before, and are no such mount.

The lessor takes the word `unleasable` behind its marker, under which it
acts as on a mount that grants no lease.
`red_green::signals::an_arm_that_no_lease_holds_is_not_run_and_fails_a_run_that_asks_for_its_body`
starts itself as a child for each arm with that word, with and without
the variable, and reads the `not run` line and the failure, so both
hold on a host whose mount grants the lease.

Limit: the read is not held without a lease. The reader opens a regular
file alone and waits at no FIFO
(`crates/kestrike-tools/src/red_green/evidence.rs`), and the kernel
holds an open or a read of a regular file only under a lease. Two holds
that need none are not built. A seccomp listener in the role's own
process reports the reader's open to a thread that can hold it, but its
filter passes to every process the run starts and cannot be taken off
again. A tracer of the run's one thread reaches that thread alone and
is taken off by its detach; it is left to a change of its own. So a
lane that needs the held read for credit runs these cases under
`KESTRIKE_REQUIRE_BODY` on a mount that grants a write lease.
