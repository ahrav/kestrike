# 2027-01-01. The hardware lane's kill point reads the files it made, a close that leaves a device stop unproven marks the host on two roads more, and a failed read is no proof of a stop

Three decisions on the hardware lane's stop of a case, under
`crates/kestrike-tools/src/`. Nothing of them was run on a device.

## The kill point holds each stream it reads to the file the lane made

At a role's kill point the watch reads the case's two streams for a
custody notice and withholds the kill where it reads one, or where a
stream gives no text (`withheld` of `hardware_run/supervise.rs`). It
now reads each stream through `read_made` of `hardware_host/facts.rs`,
against the handle the lane keeps of the file it made for that stream,
as the read behind the case does (`after_case` of
`hardware_run/case.rs`). A stream whose name holds another file than
the one the lane made gives no text, and the kill is withheld under
`kill withheld: the case's output cannot be read`.

Reason: the watch opened each stream by its name. A file put at a
stream's name between the readiness read and the kill point hid a
notice that the case wrote to the file it was given: both reads
succeeded, neither held the notice, and the kill went out to an owner
that had parked with its memory in a device's reach. Nothing in the
tree replaces such a file; a rotation of the run's directory by another
hand does. No second way to hold a file against the one that was made
is built.

Limits. The readiness search and the relay of observations still read a
stream by its name, and so does the channel's read of a census
(`transcript` of `hardware_run/lane.rs`): a file put at a stream's name
can hide or forge a readiness line, an observation or a census line.
The read behind the case fails such a role, since it holds the same
files. A notice the case writes behind the kill point's one read does
not withhold the kill, as before.

## The device marker on two roads more, and who lifts it

This adds to the entry of 2026-12-29 in `docs/DECISIONS.md` that opens
"Where a ready case of the hardware lane outlives its grace behind
SIGTERM", and replaces no word of it: what that entry says of a leader
that exits behind its grace, that its exit releases nothing, holds on
the two further roads below for a leader that exits inside it.

`Lane::close` of `hardware_run/close.rs` writes the marker
`device-<episode>-<pgid>.json` on three roads, through the one writer
(`mark_device` over `mark_host`): a null `pgid`, the episode, the
profile, the role, the case, the custody text
`unknown: the stop of the case's device functions is unproven: <why>; <the port and the PCI functions of the entry's mappings>; the host is left for an operator`
and the release text
`the case's device functions are shown stopped or the host is contained`.

- A ready case that outlives its grace behind SIGTERM, ahead of the
  group's SIGSTOP, as before. `<why>` is
  `the ready case outlived its grace behind SIGTERM`, and the entry
  holds `device_stop`, as before.
- A case whose kill the watch withheld at the role's kill point for
  what it read of the case's output, at the start of the close, ahead
  of SIGTERM and whatever the case declares of its close. `<why>` is
  `the case's kill was withheld at its kill point: the case's output holds a custody notice`
  or the same words with `the case's output cannot be read`. Both
  sentences of the watch take the marker: a stream that cannot be read
  may hide a notice, and the lane withholds that kill for the same
  reason. A kill that `Lane::kill` withholds for its own marker's write
  or for a lane signal is no reading of the case's output and takes no
  marker from this road. A clean exit inside the grace, exit 0 with an
  empty group, leaves the marker standing with its row: the close asks
  no containment behind a clean exit, and an exit status shows nothing
  of a device.
- A ready case that ends inside its grace behind SIGTERM with no clean
  close, ahead of the group's SIGSTOP: its leader ended with another
  status than 0, or exit 0 left a member of its group, or the census of
  the group behind exit 0 failed, so that a clean close is not shown.
  `<why>` is
  `the ready case ended inside its grace behind SIGTERM with no clean close`.

A marker that stands from the close's start keeps its words where a
later road of the same close applies. The two new roads write no
`device_stop` and no other member into the case's entry, no event into
the observer's log and no `killed` marker.

One place lifts the marker: the branch of `Lane::close` that reads
`acknowledged: true` in the entry's `containment`, the controller's
answer `contained <case id>` with exit 0. The lane then removes the
file and holds no row for it. On every other return of `close` behind
the marker's write, an error among them, the lane holds one row under
group 0 with the custody text, so the role exits 4. The end of the
case's process group, the ending step's reap and every other answer of
a controller leave the marker; an operator's removal of the file, and a
reboot, are the only other releases.

Reason: the close wrote the marker only where the leader was alive
behind its grace. A case whose custody notice withheld its kill and
whose group then died inside the grace, and a ready case that ended
abnormally at the last reading of its grace, ended with the stop of
their device functions unproven and no marker: a missing controller, or
an answer that is no acknowledgement, contains nothing, the ending step
reaped the leader and removed the group's marker, and the host was free
for the next run. The invariant the marker keeps: no start with another
binding in one boot behind an end that is not proven.

What an operator and the sweep see: a role that ended so exits 4 where
it exited by its failure alone, and prints the marker's custody line;
the next sweep on the host refuses before any role with
`custody held on this host`, and names the marker and its release text,
until the file is removed or the host boots again.

Limits, beside those of the entry of 2026-12-29. The lane cannot tell a
ready case that a signal from outside ended while it drained cleanly
from one whose device functions still run, so the host of either is
held until a controller acknowledges the containment or an operator
removes the file. A ready case that exits by itself, with no stop of
the lane, and leaves a member of its group takes no marker: the lane
holds that group by its own marker while a recorded member lives, and
this decision leaves that road as it was.

## A read that fails is no proof of a stop

`stopped` of `hardware_host/stop.rs` walks the members of a case's
group until none runs or its limit passes, and walks once more at the
limit. A walk (`group_running`) now reads a member's record and each
task's record through `present_fields` of `hardware_host/custody.rs`,
which takes `ENOENT` and `ESRCH` as a process that is gone and returns
every other failure, and it takes a task list as absent on those two
errors alone. Each other failed read is the walk's error,
`CustodyError::Processes`, at the first walk that meets it. The proof
then gives no list: the close returns the error, records neither
`stopped` nor `containment`, and asks no controller; the ending step's
hold, which runs the same proof, keeps the group's marker where it
fails as well. No retry and no wait is added, and the walk at the limit
stands as it was.

Reason: a walk read each member through a reader that gives nothing
where a record cannot be read for any reason, and took a task list that
cannot be listed for no task. A read that failed for another cause than
the process's absence, as at the lane's own limit of open files, read
as a group with no running member: the close recorded every member
stopped and asked the controller, whose acknowledgement sends the group
its SIGKILL.

Limits. The census of a group's marker (`group_census`), the reading of
a marker's members by `held_custody`, the readings of a group behind
its SIGKILL and the list of members whose core the kernel dumps still
take a record they cannot read as a process gone. An entry of the
process table under a PID's name that is no directory fails the walk
with `ENOTDIR`; the kernel's own table holds no such entry.
