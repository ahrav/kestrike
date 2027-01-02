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
loop's clock, and the wait was the one part of a run whose length the
host decides and the service does not: the thread's sleep ends when the
host wakes the thread. A wake that came late moved every later status
of the run, so the case failed a service for what the host did. With
the sleep in the caller's hand, the case's child steps its clock by the
length asked, at the call that asks, and puts no thread to sleep: a
wait takes on that clock what the service asks for. Every other time
stays on the boot clock: the service's computing, a sleep or a blocked
call of its own, and a thread's wait for a processor.

Rejected:

- A clock that jumps to the deadline behind each status. The wait then
  asks for no sleep, so a wait that asks for too much passes.
- A clock of processor time. A tick that sleeps or blocks costs nothing
  on it.
- A second wait for tests, or a switch inside the wait: two mechanisms
  where the service needs one.

Limits. The cases of `crates/kestrike-reconciler/src/signal_tests.rs`
read the lengths the wait asks over a clock that the sleep steps; no
case reads the lengths that the binary's own run asks of the thread's
sleep. The stop flag is the process's, so no unit case sets it: the
service cases that send a signal hold the wait's answer to it.
