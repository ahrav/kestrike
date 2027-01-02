# 2027-01-02. At the end of a hosted start, a reading alone shows no stop of a claimed function that the start's probe may have programmed

A start whose caller claimed its network function, as a hosted start
does, takes one reading of that function's command register for its
stop nowhere. What shows a stop is what showed one before: the proven
stop of an attached port, and the claim's stop with the function's
reset read back, as the release's stage `PortStop` makes them.

The rule has one owner, the claim's stop, `Claimed::stop` in
`crates/kestrike/src/native/dataplane.rs`. Where no port of the start's
environment holds the function, it fails with "no port of the start's
environment holds the function, so a read shows no stop", reads nothing
and writes nothing. Where such a port holds the function it clears bus
mastering and reads the clear back, as it did. `in_reach` of
`crates/kestrike/src/native/hosted/runtime.rs` keeps its one ask of
that stop, and a stop that fails is a function in reach.

The ends it changes, each for a claimed function that no port of the
start's environment holds and whose command register reads bus
mastering off with no request pending. Each returned its refusal, or
resumed its panic, and now ends contained: the hold is armed or the
containment is told and the thread parks, the lock of the mappings'
directory stays with the process and the mark of the boot stands.

- A refusal of the environment's stage that `EnvError::probed` counts
  and that brought no environment back: the initialization's own
  (`Init`), the timers' (`Timers`), the core's (`Core`), and a page hold
  that the pin refused inside an initialization that failed (`Pin` at
  its step `Page`).
- A refused registration, caller's attach or port's attach whose
  release shows no `PortStop` among the stages that ran.
- A bring-up that unwound behind a completed stage with no port known:
  the unwind between the arena's stage and the environment's, which
  probed nothing, and the unwind behind an environment's finish that
  returned, among them.

A release that reaches its stage `PortStop` over such a function is held
there as unproven, as before: the claim's stop now fails where the
reset behind it failed.

The same rule for a start that claimed nothing, in `stop_allowed` of
`crates/kestrike/src/native/dataplane.rs`: a recorded function that
stands under another driver than `vfio-pci`, and one with no driver
whose entry has left the bus, count as stopped only where the start's
probe is not shown to have opened the function, by the `probed` the
stop is given. Where it is shown, the stop is unproven, and nothing is
read from the function or written to it.

The hardware runner's reading of a start's end (`stopped_or_held` of
`crates/kestrike/src/net/ena_hardware_tests.rs`) asks the same stop
through `in_reach`, so it holds at the same ends. It asks for every
unwind, so an unwind ahead of the environment's stage is held there as
well. No line of that file changes.

The invariant: no memory that a device can still write is given back.

Reason: bus mastering that reads off does not show that the device
writes no more, as the entry of 2027-01-01 in
[the refused start's reset](2027-01-01-0740-a-refused-start-resets-the-function-it-claimed.md)
states, and the cases' card writes until its own reset whatever the
register reads. Behind a refusal of the environment's stage no
environment came back, so no port is known, the release never reaches
its stage `PortStop`, and the start's one ask was a read: over a quiet
register the start told its refusal, lifted the mark and gave the lock
back with no reset asked.

What it costs: a hosted start that its environment's stage refuses at or
behind the initialization's call, with no environment back, ends
contained in every case and wants a reboot of the host by a platform
reset, where a read of bus mastering off returned its stage. An unwind
behind the arena's stage with no port known is contained as well, also
one that probed nothing. The words of the park's notice are unchanged.

This changes one sentence of that entry: the asks that a start's caller
makes at the ends the stage `PortStop` does not cover are the claim's
stop, which now refuses where no port holds the function. It changes
the same of the entry of 2026-12-27 in `docs/DECISIONS.md` that opens "A
start whose caller claimed its network function".

One record follows in the same change. The runbook
`docs/runbooks/failover/RB-bind-volume.md` says of a hosted start that is
not shown to control its function that its check read nothing of the
function, where it said that the check read the command register.

Left open, each a unit of its own:

- The claim's stop over a port that shows control clears bus mastering,
  reads the clear back and asks no reset, at the ends the stage
  `PortStop` does not cover.
- The proof that no probe ran is a line missing from the native log, in
  two places: the stop of a start that claimed nothing reads a function
  with no port where `probed` answers no, and `in_reach` asks nothing
  behind `EnvError::Unprobed`. That read opens the function's `config`
  by its recorded address again, so it reads whatever function stands
  at the address.
- Where the host's posture reads a guest IOMMU unit, or VFIO out of its
  no-IOMMU mode, the `probed` that the process's own stages give the
  stop of a start that claimed nothing answers no whatever the log
  shows. The two readings above, another driver and an entry that left
  the bus, still count as stopped there.

Not shown: the cases run over scripted stages, a file-backed command
register and a scripted card. No start was run on a device for this
decision.

Rejected:

- A read that stays where the log shows no probe of the function. The
  log's silence is no proof, as the entry of 2027-01-01 states.
- A second reading in `in_reach` beside the claim's stop. The rule would
  then have two owners, and the release's stage asks the same stop.
