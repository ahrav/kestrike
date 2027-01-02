# 2027-01-01. Each bound case of the pooled fixture writers ends at a bound of its own, and the run's limit is read at the pool's own calls

The cases of `crates/kestrike-tools/src/fixtures/pooled_tests.rs` that wait on the pool themselves, the
standbys writer's case of `crates/kestrike-tools/tests/fixture_writers_standbys.rs` and the case on a
passed cutoff of `crates/kestrike-tools/src/process_tests.rs` are test code. Five forms were chosen for
them. No line of a tool changes, so each form stays inside what test code can see.

<!-- figures: bound -->
**A case's own cutoff rests on no limit it tests.** A case that waits on `led` or `led_by` under the limit
it tests runs in a role that `rerun` starts and ends at its budget of 300 seconds, and takes `rescued` as
its signal record: no signal for `RESCUE`, sixty seconds, and SIGTERM from then on. The held start of the
run case waits `RESCUE` for its release and fails its thread there, and that case's record holds a signal
once `STARTED`, 240 seconds, has passed behind the case's first reading. The standbys writer runs under
`bounded` with `WITHIN`, 180 seconds; the runner counts that cutoff from a reading ahead of the writer's
spawn and acts on it once the spawn has returned, so a spawn that does not return is held to nothing.
Reason: a wait that lost the limit under test never returned, since the job's leader waits for a member
that waits at the case's gate. The record bounds a wait that keeps reading it, and names a signal as the
cause of the stop it brings, so the case fails on the cause and credits that stop to nothing. The role's
budget bounds a wait that reads no record, as a read of the leader that blocks: the role ends, and the
case that started it fails. The run case runs in no role: its record alone bounds its run's wait, and a
wait that reads that record no more has no bound of the case's. A right run ends within seconds of its
limit, so no cutoff adds a wait to it.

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
for every right pool. It counts from the cut's last reading and not from the start's return, which the
case does not read, so a job that had less than its limit by no more than the start took behind that
reading passes. The upper bound gives a right pool three quarters of the limit, a second and a half, to
decide behind the limit's end, and a wait of twice the limit fails it unless its first look comes a
quarter of the limit behind its start. What the bound tells apart is therefore the limit against twice
the limit, on a host that runs the deciding thread in time; a wait that overruns the limit by less than
three quarters of it passes. A clock for the run's wait in `limited_with` would let a case step to the
limit exactly; it is a change to `crates/kestrike-tools/src/fixtures/quint.rs`, which the chaos contract
freezes.

**The leader of the standbys writer's job ends by itself one and a half limits behind its start.** Reason:
a writer that waits for twice the limit it was asked for, or for any span past those thirty seconds, then
meets a leader that has ended, stops no group and leaves the pinned descendant alive at the case's look,
whatever sentence it writes. A writer that overruns the limit by less than half of it is not told apart.
The same end bounds what a writer that failed can leave behind: the leader is gone thirty seconds behind
its start, and the drop of the gate's writer and of the pin end the descendant.

**The case on a passed cutoff takes its counted call once as a warm-up, whose spans it does not read, and
then up to 32 further times.** It holds the first of those further calls whose two spans outside the read
show no voluntary switch of the thread, or the last of them. The spans alone are taken again: every call,
the warm-up among them, is held to its one read, to the state it returns and to the unconsulted predicate.
Reason: the thread gives up its processor at more than a pause of the wait, as at a page the kernel brings
in, and the count cannot tell the two apart in one call. A pause of the wait comes with every call and the
other does not. A counted pause in `crates/kestrike-tools/src/process.rs` would tell them apart in one
call; that file is frozen by the chaos contract as well.
