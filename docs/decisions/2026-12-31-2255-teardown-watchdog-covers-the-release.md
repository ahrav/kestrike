# 2026-12-31. A release of the bring-up asks for its teardown watchdog once, where it begins, so the port's stop stands under it, and the release gets no second watch

One watchdog covers a release of the dataplane's bring-up
(`crates/kestrike/src/native/bringup.rs`) from its first stage through the
environment's finish. The release asks for it once, where it begins: ahead
of the burst's hand-back where the body handed its transport back, ahead of
the caller's stop where the body handed the port back itself or a stage
behind the caller's attach refused, and ahead of the port's stop stage
where no caller's stage attached. Before, the release armed it ahead of the
registration's undo, behind the burst's hand-back, the caller's stop, the
port's stop and the pools' release. The deadline is `teardown` of the
configuration, as given. This file stands beside the entry of 2026-12-26
under "The hosted client" in [Decisions](../DECISIONS.md) that opens
"`kestrike-client` refuses a `--teardown-ms` or `--recovery-ms` outside
its range", and changes no range.

**What follows from the arming.**

- A stage behind the arming begins only inside the deadline: `in_time`
  stands ahead of the caller's stop, the port's stop stage and each pool's
  release, as it stood ahead of the port's close and the caller's detach. A
  stop of the port that returns proven behind the deadline releases no pool:
  the release is held at the first pool as `Expired`.
- Every exit behind the arming reads the deadline, at one place: `descend`
  asks for the watchdog, runs the stages and passes a refusal through
  `behind`. A started port that a refusal leaves running drops, and stops,
  ahead of that reading, so its drop's stop stands under the watchdog too.
- A watchdog whose thread cannot start leaves the release its road as it
  was: the release makes its stops with no watch and is held at the
  registration's undo, or at the environment's finish where the start made
  no registration, with the arm's refusal as its cause and the stages that
  ran. The arm is tried once in a release, and the undo does not try again.
- The port's own asking stays as it is. A port whose stop stays unproven
  asks the supervisor on the calling thread, and the watchdog asks on its
  own thread only at or behind its deadline, which runs from the release's
  arm. A release that meets both asks twice, as a recovery of the port in
  place can, whose watch stands over the port's stop in the same way.

Reason: the port's stop calls the native driver's stop and the function's
reset, which no clock of this code bounds. With the watchdog armed behind
it, a stop that did not return held the releasing thread with nothing
watching it: nothing asked for containment, and a hosted `start` or `stop`
that waited on that thread was told nothing. The stop of the allowed
functions, a claim's stop and a caller's stop stood ahead of the arming in
the same way. No run has shown such a stop.

**Why no second watch.** A second watch ahead of the teardown watchdog is a
second worker thread and a second deadline over one release. The calls
between the two, the pools' release and the proof's hand to the
registration, would stand under neither or under both. Each exit between
them would read two deadlines, a refused arm would have two places, and one
configuration value would size two deadlines. It would not spare the second
asking either: the port asks inside its stop under whichever watch stands
over it.

**The deadline.** The value now has to stand above what a right release
takes from its first stage on. By the sums of the source's constants,
which are no readings of a run, a stop of the port that ends proven has
waited at most 8.19 s where the function's own reset is shown: 99 pauses of
10 ms for the function's pending requests (`PENDING_READS` and
`PENDING_PAUSE` of `native/pci.rs`), two waits of at most 3.105 s on the
reset (`reset_awaited` of `native/ena_reset.rs`, for the largest timeout
the device can state), and 99 pauses more at the reset's read-back. It has
waited at most 29.18 s where the kernel's reset follows a reset of the
function's own that left a queue address standing: 21 read-backs stand
behind that reset (`kernel_reset_behind`). The driver's native calls come
on top and have no clock of this code; a caller's stop comes on top as
well, under whatever bound its own stage holds. A value below
those figures can have containment asked for a host whose stop was right
and slow. The values the tree holds stand above them: 60 s in the client's
unit of `docs/client-host.md`, and 60 s in the owner's plan, where a stop
of the volume's controller of at most 30 s can stand ahead of the port's,
so that the owner's longest road has waited 59.18 s by its counted waits
and leaves under a second for every call without a clock. The least value
the client's words take, one second, stands below both figures. A deadline
added to the stop's figures would hold both for every value; it would also
move the bound of the dataplane's release that the runbooks state above the
unit's stop time, so the value stays as given.

**What this does not give.**

- No run on a device stands behind it. The cases run over the scripted
  stages, a scripted clock and a file-backed function.
- A deadline that passes asks for containment and ends no call: a stop that
  stands in its driver stands there on.
- A stop that a body makes of a port it took back itself stands ahead of
  the release, under no watchdog: the stop by which the hosted client's
  body settles a quarantined chain, and the stop of an owner's tenure that
  takes its port.
- The stops of a release whose watchdog's thread cannot start stand under
  no watchdog, as they did.
- The release of a start of several owners (`bringup/several.rs`) and the
  stop of each owner's port (`bringup/owner_ports.rs`) are not changed: a
  refused start of several owners stops its functions ahead of its
  watchdog, and an owner's port stops under none.
