# 2026-12-31. A hosted client's polling thread that unwinds takes the asking a refused start takes

The hosted runtime's polling thread catches an unwind of the bring-up's
call with the payload kept, asks its stages to show the network function
stopped at the statement a refusal and a stop reach, and resumes the same
panic only behind the answer. `polling`
(`crates/kestrike/src/native/hosted/runtime.rs`) wraps its one call of the
bring-up's `run` in `std::panic::catch_unwind`, and `in_reach` stays the
one copy of the rule. The ruling was made on 2026-12-24, in place of the
repository's owner.

- Where the function is shown stopped, or the start probed nothing, the
  thread resumes the payload on the caller of `start` or of
  `Runtime::stop`.
- Where the function is in reach, the thread tells the containment and
  parks, as behind a refusal: `start` returns `StartError::Contained` and
  `Runtime::stop` its contained report. For a start whose starter pays the
  hold, the thread arms that hold and then resumes the panic, and the
  starter parks.
- An unwind shows no release. So the thread asks also where a started
  port's own drop stopped the port, and where the unwind came out of the
  release's own asking.
- The asking writes the clear only to a function that a port of the
  start's own environment holds. Behind the port's close, and behind an
  environment's finish that returned `Ok`, the stages count the start as in
  control of no function: an unwind there is asked by one read of the
  command register, with nothing written. A finish that failed ends no
  control.
- An unwind behind which no stage of the bring-up completed is asked
  nothing. Every other unwind counts as entered, so an unwind between the
  arena's stage and the environment's is asked though it probed nothing, at
  the cost of the stop's reads with no write.
- `in_reach` runs the stages' stop under `crate::storage::contain`. A stop
  that unwinds there is a stop not shown, and its payload is dropped: the
  panic hook reported it where it was raised, and the thread then parks or
  arms the hold. It is the one panic of the polling thread that reaches no
  caller and no parked frame.

The catch is one mechanism with no setting. It holds in a build whose
panics unwind; a build whose panics abort ends where the panic is raised,
as the runtime's text states.

Reason: a panic inside the bring-up behind the environment's probe and
ahead of the port's start reached `start`'s caller with the function's bus
mastering enabled and nothing read, so the rule a service follows for a
start whose function is in reach, to stay alive, was skipped. A guard that
asks from its drop would need the stages while the bring-up borrows them,
and a panic of the asking inside a destructor aborts with the function
live.

It replaces the rule that `start` and `Runtime::stop` resume a panic of
the polling thread at once, whatever the function's state.

It also replaces two sentences of the service contract in the section on
panics of `Runtime::stop`, and the two sentences of the hosted client's
guide that said the same of `stop`. They spoke of a stop of the port that
panics at one of its two pauses where the port drops on a thread that
does not unwind:

> A service keeps its process alive behind such a panic until the host or
> the device is confirmed contained from outside. The panic names no such
> road, so a service that cannot rule it out keeps its process alive behind
> every panic this call resumes, until that confirmation.

That panic leaves the bring-up's call, so the polling thread now asks
behind it. `Runtime::stop` resumes it only where the function is shown
stopped, or behind the arming of the hold for a start whose starter pays
it, and returns its contained report where the function is not shown
stopped. The rule for a contained start or stop stands, and so does the C
interface's rule that a process stays alive behind the number of a caught
panic.
