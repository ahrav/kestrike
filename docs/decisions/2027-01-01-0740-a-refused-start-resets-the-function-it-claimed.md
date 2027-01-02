# 2027-01-01. A refused start resets the network function its caller claimed ahead of everything its release gives back

A start whose caller claimed its network function, as a hosted start
does, and that is refused behind a live environment with no port
attached resets that function through the port of its environment that
holds it, and reads the reset back, where its release reaches the stage
`PortStop`. The reset stands at that stage, behind the claim's stop and
ahead of the registration's
undo, the caller's detach, the environment's finish and the arena's
release: `Start::stop_allowed` in `crates/kestrike/src/native/bringup.rs`
asks `Stages::reset_function` behind `Stages::stop_function`. Four
refusals can reach that stage: the registration's, the caller's attach, the
port's attach, and an environment that a refused page hold left live
and not ready.

The release judges two shapes (`Custody::reset`):

- A port of the start's environment holds the function. The function is
  reset through that port by `reset_behind` of
  `crates/kestrike/src/native/ena_reset.rs`, the reset that a start
  which claimed nothing makes of a function it controls. Where that
  reset is not shown, the release is held at `PortStop` as unproven.
- No port of the start's environment holds the function. Nothing resets
  it, so the release is held at `PortStop` as unproven, with nothing
  written. That holds where the function's bus mastering reads off with
  no request of its own pending, and whatever the environment's log
  shows of a probe: the release reads no log.

So under a claim no release goes on from that stage without a reset
read back. A release held at `PortStop` undoes, finishes and unmaps
nothing, arms no
teardown watchdog and asks nothing of the supervisor. The start's
caller reads the hold, as it reads a claim's stop that is not shown.

NOT KEPT, for the watchdog and for the asking, since the decision of
2026-12-31 in
[`2026-12-31-2255-teardown-watchdog-covers-the-release.md`](2026-12-31-2255-teardown-watchdog-covers-the-release.md):
the worker of the release's one teardown watchdog is reserved ahead of
the start's first stage, and its deadline runs from the release's begin,
so it runs at that hold. Kept, with the deadline not passed: the held
release undoes, finishes and unmaps nothing and asks nothing of the
supervisor (`native::bringup_tests::card::a_reset_that_is_not_shown_keeps_the_memory_and_names_the_next_act`).
Not kept where the deadline has passed: the watchdog asks the
supervisor once, and a release whose deadline had passed by the stage is
held there as expired with no stop and no reset attempted
(`native::bringup_tests::a_watchdog_due_at_its_arm_holds_the_release_at_its_first_gated_stage_with_no_stop_called`).

The invariant: no memory that a device can still write is given back.

Reason: an ENA function does not obey its bus-master enable. The
release gave memory back behind the claim's stop alone, and the cases'
card, which writes until its own reset, recorded the stages behind that
stop as given back while it could write. Bus mastering that reads off
does not show that the device writes no more. Its own reset, read back,
does. The claim stands on a function that the environment was allowed,
so a function with no port is more likely one whose probe failed than
one that no driver called, and a log that lacks the line of a probe
does not show that no driver called the function.

What it costs: a start whose claimed function has no port and reads bus
mastering off now ends held in every case, where before it could return
its refusal on a valid read of bus mastering off with no request
pending. A start whose function has a port and shows no reset
ends held as well. A hosted start whose release is held at `PortStop`
is contained, and its
thread parks for the life of the process; the words of its notice are
unchanged and name the clear and the pending request, not the reset. A
refused start that a port lets reset makes the reset's reads and its
two writes where it made the clear alone, and waits for the device to
show the reset begun and ended, with nothing given back while it waits.

This adds to the entry of 2026-12-27 in `docs/DECISIONS.md` that opens
"A start whose caller claimed its network function". The claim's stop
that the entry states stands, and the asks that a start's caller makes
at the ends the stage does not cover stay that stop alone.

Not shown: the cases run over scripted stages, a file-backed command
register and a scripted card that writes from its construction. The
native open of a port's registers and a device's own reset run on
hardware alone, and no start was run on a device for this decision.
Whether a driver called a function that has no port is not shown, and
the release does not ask it.

Rejected:

- A reset inside the claim's stop. The start's caller asks that stop at
  the ends this stage does not cover, some of them with no environment,
  and those asks stay as they are.
- No reset for a function of which the environment's log shows no
  probe. The log's silence is no proof: a driver can have called a
  function whose line the log lacks, and such a function would be
  released with no reset.
- The rule that the stop of a start which claimed nothing has for a
  host with an IOMMU, under which a probed function with no port is
  read, and not held where the read is valid and shows bus mastering off
  with no request pending. It gives memory back behind a card with no
  reset shown.
