# 2027-01-02. The reconciler's wait for its next tick takes its sleep from its caller

`signal::wait_until` of `crates/kestrike-reconciler` takes the call it
sleeps through as it takes its clock: a third argument, called once
between two checks of the stop flag with what the clock leaves to the
deadline, 100 ms at most. `run::serve` hands it through to the loop's
wait, and the binary hands in `std::thread::sleep`. The service behaves
as before: it asks the same lengths of the same sleep in the same
order. There is one wait with one way to sleep in it and no switch: a
caller names its sleep as it names its clock.

Reason: the case that bounds a tick under a store that answers no read
(`crates/kestrike-reconciler/tests/service/listed_disks.rs`) reads the
loop's clock, and in the wait the host ends the thread's sleep, not the
service. A wake that came late moved every later status of the run, so
the case failed a service for what the host did. With the sleep in the
caller's hand, the case's child steps its clock by the length asked, at
the call that asks, and puts no thread to sleep: a wait takes on that
clock what the service asks for. Every other time stays on the boot
clock: the service's computing, a sleep or a blocked call of its own,
and a thread's wait for a processor, which the host decides as well and
which still counts against the case.

What the case no longer sees: a real sleep that wakes late stood inside
the time the case bounded while its child slept in earnest and stands
outside it for the first five waits of the run; the word row of the
store-degraded runbook
(`crates/kestrike-tools/tests/readiness_words/tables/runbooks.json`)
holds the binary to `std::thread::sleep` by the text of its call in
`main.rs`, and no case measures the real sleep of those five waits.

Rejected:

- A clock that jumps to the deadline behind each status. The wait then
  asks for no sleep, so a wait that asks for too much passes.
- A clock of processor time. The time a tick sleeps or stays blocked
  costs nothing on it.
- A second wait for tests, or a switch inside the wait: two mechanisms
  where the service needs one.

Limits. The cases of `crates/kestrike-reconciler/src/signal_tests.rs`
read the lengths the wait asks over a clock that the sleep steps; no
case reads the lengths that the binary's own run asks of the thread's
sleep. The stop flag is the process's and stays set, so one case runs
the wait in a process of its own and raises the stop inside the sleep
it hands in; the cases that send a signal to a running service do not
decide where in the run it lands. One run on a clock that only its
child steps holds the deadline of a wait to its tick's start plus the
tick period. The bounds of the case on the boot clock read the loop's
clock from the loop's own start to the sixth tick's reading of
`ended_us`, which stands ahead of that tick's publication, so they do
not read the time the sixth publication takes.
