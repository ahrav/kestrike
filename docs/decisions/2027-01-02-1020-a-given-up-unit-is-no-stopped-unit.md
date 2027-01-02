# 2027-01-02. A unit that the service manager gave up is no stopped unit

The measuring cell's census, `census` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/units.rs`,
reads each unit once more that the units' listing shows in an ended
state. One `systemctl show` gives the unit's `ActiveState`, `SubState`,
`ControlGroup` and `Job`, so the four are of one moment. Ended, with no
control group and no job, the unit is gone. Ended, with a control group
and no job, the service manager gave the unit's stop up, and the unit
is listed as one that may run (`Live::gave_up`). With a job, or in
another state, it is listed with what was read. A `show` that fails, or
that states one of the four in no one line, fails the census and the
command that asked for it, and never reads as a unit that is gone.

Three pieces rest on that census.

1. Every command that lists the cycle's units takes a given-up unit
   for one that may run. `start` is turned away with the unit's name,
   and its wait and its unwind release nothing while the unit is
   listed. The gated commands refuse or wait as beside any listed
   unit, and the crash exercise's `kill` sends such a unit its signal
   as it does any listed unit (`Units::kills`).
2. `stop` reads a given-up unit's launch once, as it reads every
   listed unit's, ahead of any word on the unit, and sends it no
   request. A unit whose launch names the held state directory is
   named with one new sentence: the service manager lists it as ended
   and still shows its control group. A unit whose launch is refused
   (another state directory, no such entry, more than one, an
   environment that did not read) is named with that reason, in the
   sentence of a unit that stays running. Either ends the stop at
   exit 1. Its other sentences and their order stand, and its release
   runs behind the wait as
   behind each wait that failed.
3. `start` asks the service manager's version as its first call to the
   manager, ahead of its first listing and of the lifecycle lock, and
   again under that lock (`idle` of `cell/commands.rs`). Below systemd
   250 it exits 2. Where the version does not read or opens with no
   number it exits 1. Each reason names the version that `start` needs
   and what it read.

The invariant: no command of the cell takes a unit for gone while the
service manager still shows a control group for it.

Reason: `live_units` left out every row in an ended state and read no
control group. A unit whose stop the manager gave up reads as ended in
the listing, and its control group can still hold a process. Behind
such a unit a `start` bound the device again, and a `stop` exited by
the records alone.

A given-up unit counts as one that may run because the control group
is the manager's own account of the unit's processes, and the cell
reads no process of a unit by itself. While the group stands the cell
cannot tell the unit from one with a process left.

The version is asked first because a service manager below systemd 250
lists no given-up unit, so the census could not see one there. A
refusal behind the first listing would not be reached where that
listing fails or shows a unit.

The entry of 2026-12-11 in [Decisions](../DECISIONS.md) that opens
"From an unproven driver stop until its stop mark stands" stands
unchanged, with its sentence "Under the extension an owner that sends
no ask is ended at its stop timeout as before." This decision changes
no word of the unit's launch and nothing of what the service manager
does at a unit's stop timeout.

The entry of 2026-12-15 there that opens "A stop ends only units, and
releases only bindings, that it can prove belong to its own state
directory, kind and cycle" stands as written too. `ended` reads each
listed unit's environment once while consecutive listings show it, a
given-up unit's among them, and a stop request goes only to a unit
whose environment names the held directory.

Limits: no case runs a service manager, so no case shows a real
manager that gives a unit up. The cases script the manager's answers at
the seam the census reads through. Not established by a run: that
systemd keeps such a unit listed, with its control group, from version
250 on; what a `show` of such a unit prints; and that a unit launched
with `--collect` stays listed so.
