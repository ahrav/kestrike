# 2027-01-01. Each bound case of the pooled fixture writers ends at a bound of its own, and the run's limit is read at the pool's own calls

The cases of `crates/kestrike-tools/src/fixtures/pooled_tests.rs` that wait on the pool themselves, the
standbys writer's case of `crates/kestrike-tools/tests/fixture_writers_standbys.rs` and the case on a
passed cutoff of `crates/kestrike-tools/src/process_tests.rs` are test code. Five forms were chosen for
them. No line of a tool changes, so each form stays inside what test code can see.

**A case's own cutoff rests on no limit it tests.** A case that waits on `led` or `led_by` under the limit
it tests takes `rescued` as its signal record: no signal for `RESCUE`, sixty seconds, and SIGTERM from then
on. The held start of the run case waits `RESCUE` for its release and fails its thread there, and that
case's record holds a signal once `STARTED`, 240 seconds, has passed behind the case's first reading. The
standbys writer runs under `bounded` with `WITHIN`, 180 seconds. Reason: a wait that lost the limit under
test never returned, since the job's leader waits for a member that waits at the case's gate. A right run
ends within seconds of its limit, so no cutoff adds a wait to it. A stop that a cutoff brought names a
signal as its cause, or fails the case at the runner's panic, so the case fails and credits that stop to
nothing.

**A member takes its gate by `GATE_TAKEN` of `crates/kestrike-tools/tests/process_support/mod.rs`.** The
words open the FIFO for reading and writing, open it again for reading and close the first descriptor.
Reason: a read-only open of a FIFO waits for a writer, and a member that made it behind the close of the
gate's last writer waited for good. A shell has no open that does not block, and an open for reading and
writing returns at once on Linux, where these cases run. The member publishes its marker behind the words.

**The run case reads the run's interval at the pool's calls of its two closures.** The cut's last reading
of its clock stands at or ahead of the start's return; the signal record's first reading behind it is the
first look of the run's wait; its last reading is the decision of the stop, ahead of the stop's first
signal. The decision stands no sooner than the limit behind the first of these, and sooner than twice the
limit, less a quarter of it, behind the second. Reason: the run's wait reads the host's clock and takes
none from its caller, so test code cannot step it to the limit and just short of it. The lower bound holds
for every right pool. The upper bound gives a right pool three quarters of the limit, a second and a half,
to decide behind the limit's end, and a wait of twice the limit fails it unless its first look comes a
quarter of the limit behind its start. A clock for the run's wait in `limited_with` would let a case step
to the limit exactly; it is a change to `crates/kestrike-tools/src/fixtures/quint.rs`, which the chaos
contract freezes.

**The leader of the standbys writer's job ends by itself one and a half limits behind its start.** Reason:
a writer that waits up to twice the limit it was asked for then meets a leader that has ended, stops no
group and leaves the pinned descendant alive at the case's look, whatever sentence it writes. The same
end bounds what a writer that failed can leave behind: the leader is gone thirty seconds behind its start,
and the drop of the gate's writer and of the pin end the descendant.

**The case on a passed cutoff takes its counted call up to 32 times.** It holds the first call whose two
spans outside the read show no voluntary switch of the thread, or the last. Reason: the thread gives up its
processor at more than a pause of the wait, as at a page the kernel brings in, and the count cannot tell
the two apart in one call. A pause of the wait comes with every call and the other does not. A counted
pause in `crates/kestrike-tools/src/process.rs` would tell them apart in one call; that file is frozen by
the chaos contract as well.
