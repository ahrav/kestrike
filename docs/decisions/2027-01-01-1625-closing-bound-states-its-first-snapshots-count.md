# 2027-01-01. A closing bound of the end-to-end program's adapter states the count of turns of its first snapshot and the longest turn of that count alone

`Adapter::bound` of `crates/kestrike/benches/end_to_end/adapter.rs`
answers a phase's closing bound with the count of the polling thread's
turns and with that thread's longest turn of the phase. This entry
decides which snapshot of a closing bound gives each. It stands beside
[the decision on the polling thread's two times](2026-12-31-1739-polling-thread-two-times.md),
which says what the handle gives and what the pair's reader takes, and
changes none of it.

**The count of turns is the count of the bound's first snapshot,
whatever a later snapshot of the same bound counts.** A closing bound
takes its first snapshot in every case. It starts a further one only
while less than `port_wait_us` has passed since it read the clock, and
then where the last snapshot's read of the port is stale or the bound
still waits for a turn. It waits for a turn where its first snapshot
counts above the phase's opening count and the runtime states no
longest turn, which a seam that gives no such member does not: the last
turn that the first snapshot counts has not published its length. A
turn that the opening snapshot counted and that has not published its
length starts no further snapshot. Reason: the bound reads the polling
thread's CPU time once, ahead of its first snapshot, and the phase ends
there. A turn that a later snapshot counts ran while the bound waited,
so it is a turn of no phase, and a count that held it would stand beside
a CPU time that does not.

**The longest turn is stated for that count alone.** The first snapshot
gives it where its last counted turn has published its length. Where
the bound waits for that turn, the first later snapshot that counts the
same turns and whose last counted turn has published gives it, and a
length once taken stays: a still later snapshot that counts a further
turn changes nothing of the answer. Where a later snapshot counts a
further turn ahead of that length, the bound waits for the turn no
longer, and the answer states the first snapshot's count and no longest
turn, as it does where `port_wait_us` ends first.
Reason: a snapshot states one maximum, over the turns of the open span
up to its own count. Once a further turn is counted, each later
snapshot's maximum holds that turn's length, and no call of the handle
gives the maximum of the first count. An answer that took the first
snapshot of the wait whose last counted turn had returned, whatever
that snapshot counted, could state for the phase the count and the
length of a turn that ran wholly inside the bound's own wait. An absent
reading states less and states nothing false, and a reading that is
missing is never 0.

**A run in which such a bound closed `load`, `steady` or `saturation`
gives no record.** The closing line of that phase states a CPU time, a
count of turns above its opening line's and no `poll_longest_us`.
`timed` of `crates/kestrike-tools/src/tools/measure_pair/driven.rs`
refuses a file at such a line of one of those three phases, and
`measure-pair lines` ends at exit 1 with no line and no record, as it
does for a run in which `port_wait_us` ended first at the closing bound
of one of them. A read-back's closing line that states a CPU
time, a count above its opening line's and no longest turn is taken,
and the record is written. Reason: the reader holds a file that states
the thread's times to completeness and is left as it is, and the
adapter states no longest turn that it did not read for the count it
states. The case
`a_file_that_lacks_one_of_the_polling_thread_s_times_is_refused_at_its_line`
of `crates/kestrike-tools/src/tools/measure_pair/bounds_tests.rs` holds
the reader's refusal. The reader is no part of the end-to-end program,
so the program's cases hold the answer's three readings and call no
reader.

The words that state the rule stand in the module text and at `bound`
of `adapter.rs`, under NO TURN AT A BOUND in
`crates/kestrike/benches/end_to_end/program.rs`, at
`Readings::longest_us` of
`crates/kestrike-tools/src/tools/measure_drive/client.rs`, which names
the further turn as a third place where a client answers no longest
turn, and in [the tools guide](../agents/tools.md).

Limits: the rule is held on the cases' double, whose snapshots three
cases of `crates/kestrike/benches/end_to_end/adapter_tests.rs` script
whole. No run on a host was made for it, and this entry states no
measured figure: how often a closing bound of a run meets a further
turn is not known. An opening bound, the one read of the CPU time and
the form of a driver's file are as they were. The rule of the port's
six counts is as it was: the last snapshot that the bound takes gives
them, where its read of the port reached the bound. A bound that waits
no longer for a turn behind a snapshot of a further count can take
fewer snapshots than it took before this entry, and its last snapshot
is then an earlier one.
