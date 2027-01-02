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
the one the lane made gives no text. Where the other stream holds no
notice, the kill is then withheld under
`kill withheld: the case's output cannot be read`.

Reason: the watch opened each stream by its name. A file put at a
stream's name between the readiness read and the kill point hid a
notice that the case wrote to the file it was given: both reads
succeeded, neither held the notice, and the kill went out to an owner
that had parked with its memory in a device's reach. Nothing in the
tree replaces such a file; a rotation of the run's directory by another
hand does. No second way to hold a file against the one that was made
is built.

Limits. What this holds is the one read on the turn the kill falls due:
that turn reads both streams by the files the lane holds. The readiness
search, whose line dates the kill point, and the relay of observations
still read a stream by its name, and so does the channel's read of a
census (`transcript` of `hardware_run/lane.rs`): a file put at a
stream's name can hide or forge a readiness line, an observation or a
census line. The read behind the case holds each stream to the file the
lane made once more, behind the kill; it does not show that the
readiness line stood in that file when the search read it. A notice the
case writes behind the kill point's one read does not withhold the
kill, as before.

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
later road of the same close applies. A marker whose write at the
close's start failed, as where the boot identity cannot be read then,
is written once more where the close reaches the first or the third
road, with the cause of the withheld kill: at the reading that finds
the grace spent, and at the end inside the grace with no clean close.
The lane holds one row for the marker, the row of the later write;
where that write fails as well, the row carries the instruction to take
the host offline, and no write of the marker has passed. A close that reaches neither
point, as one behind a clean exit, makes no second write and leaves it
to the ending step, below. The two new roads write no `device_stop` and
no other member into the case's entry, no event into the observer's log
and no `killed` marker.

The close writes the marker on one road more, at its own refused stop
proof (`closed` of `hardware_run/close.rs`), through the same writer.
Where the stop proof of the close's containment returns an error, the
close writes the marker ahead of that error's return, whatever the case
declares of its close and whether or not it reported ready. `<why>` is
`the close did not prove the stop of the case's process group: <error>`;
a marker that stands written takes no second write, and behind a marker
whose earlier write failed the write names that marker's first cause.
Reason: where a case does not close on SIGTERM, or had not reported
ready, neither marking point above runs, and the refused proof returned
with no marker and no controller asked. An ending step whose hold then
passed left the group's marker alone, which goes with the group. Cases
hold it: the role ends with exit 4 and the marker beside the group's,
and behind the group's end a sweep of another episode that names the
same custody directory ends with exit 4 and names the marker. The
containment of a case that exited by itself with a member left
(`Lane::contain_or_hold`) takes no marker from this road.

The ending step (`Lane::end` of `hardware_run/supervise.rs`) writes the
marker on a fourth road, through the same writer (`Lane::unconfirmed`
of `hardware_run/close.rs`). A marker counts as written only where its
write passed. A close that read clean, the leader's exit 0 inside its
grace with no other member read in its group, and that attempted no
marker is final only where the ending step passes and holds no row for
the group, the condition under which the role's end lifts the group's
marker. On every other end the ending step writes the marker and holds
its row under group 0 ahead of its return: where it holds the group for
a member its census reads, where its probe of the kernel behind the
leader's reap finds a member, and on each other error of the step, a
clock that does not read, a leader that another waiter reaped and a
probe that the kernel denies among them. `<why>` is
`the close read the ready case's exit 0 inside its grace behind SIGTERM and no other member of its group, and the ending step failed or held the group`.
One cause stands ahead of it. Where the step's hold of the group
returns an error, the hold's marking point comes first and writes the
marker with the hold's error in its cause (the next section); this
road then writes no second marker, and one row of the marker stands
last.
This road writes no member
into the case's entry either. Cases hold three of those ends: a member
the step holds, a member its probe finds and a reading of the clock
that fails. Reason: the close's census, two passes over the process
table, can miss a member that a fork hands on, and the group's marker
goes once the group has gone, with nothing asked of the device. What it
costs: an error of the ending step that has nothing to do with the
device now holds the host until the marker's file is removed, which its
release text allows once the case's device functions are shown stopped
or the host is contained, or until a sweep reads it as the marker of an
earlier boot. A removal of the file releases this hold alone.

A marker whose write failed at the close is outstanding, whatever the
close read. The ending step writes it once more at its end
(`Lane::outstanding` of `hardware_run/close.rs`), on each of its ends,
also where it passes and holds no row for the group, for the marker's
first cause, and the row of that write takes the place of the earlier
one among the lane's rows. That is the one retry of the step: its other
marking points, the clean close it does not confirm and the hold that
returns an error, write a marker only where the case has none. Reason:
with a write that passes, the same marker stands through the same end,
so a write that failed must not free the host; behind a step that
passed, the role ended with the row of the write that failed and no
marker, and the next sweep of the boot was admitted. Where that write
fails as well, the row with its instruction stands and nothing more is
built for it. Cases hold it behind a close that read clean, with a step
whose clock fails and with one that passes, and behind a close that did
not, with a hold that is refused and with a step that passes.

One place lifts the marker: the branch of `Lane::close` that reads
`acknowledged: true` in the entry's `containment`, the controller's
answer `contained <case id>` with exit 0. The lane then attempts the
file's removal and, where that leaves no file, holds no row for it.
Where the removal fails, the file stands and holds the host at the
next reading of the custody directory, and the lane keeps the marker's
row, so the role says so on a custody line. On every other return of `close`
behind the marker's write, an error among them, the lane holds one row
under group 0 with the custody text. A role that holds a row exits 4
where its lines are written, and 1 where its verdict line or a custody
line cannot be written. The end of the case's process group, the ending
step's reap and every other answer of a controller leave the marker. An
operator's removal of the file releases this hold alone. A reboot releases it
where the next reading of the directory reads the marker, the boot
identity it records and the present one: a marker or a boot identity
that cannot be read still holds the host.

Reason: the close wrote the marker only where the leader was alive
behind its grace. A case whose custody notice withheld its kill and
whose group then died inside the grace, and a ready case that ended
abnormally at the last reading of its grace, ended with the stop of
their device functions unproven and no marker: a missing controller, or
an answer that is no acknowledgement, contains nothing, the ending step
reaped the leader and removed the group's marker, and the host was free
for the next run. The invariant the marker keeps: no start with another
binding in one boot behind an end that is not proven.

What an operator and the sweep see: a role that ended so prints the
marker's custody line and exits 4 where it exited by its failure alone,
or 1 where a line of its output cannot be written. A sweep reads the
custody directory it was given and no other, so every call has to name
the same resolved directory: the next sweep that names it refuses
before any role with `custody held on this host`, and names the marker,
with its release text where the marker reads and with its path alone
where it does not, while the marker is judged held. On the
fourth road an exit status changes: a role whose close read clean and
whose ending step then returned an error with no row for the group, as
where its probe finds a member behind the leader's reap, exited 2 and
now exits 4 by the marker's row. It is the second exit status that
changes from 2 to 4; the first is that of a hold that returned an
error, in the next section.

Limits, beside those of the entry of 2026-12-29. The lane cannot tell a
ready case that a signal from outside ended while it drained cleanly
from one whose device functions still run, so the host of either is
held until a controller acknowledges the containment, behind which the
lane attempts the file's removal, or an operator removes the file. A
ready case that exits by itself, with no stop of the lane, and leaves a
member of its group takes no marker where the lane's hold of that group
passes: the lane holds the group by its own marker while a recorded
member lives, and this decision leaves that road as it was.

## A read that fails is no proof of a stop

`stopped` of `hardware_host/stop.rs` walks the members of a case's
group until none runs or its limit passes, and walks once more at the
limit. A walk (`group_running`) now reads a member's record and each
task's record through `present_fields` of `hardware_host/custody.rs`,
which takes `ENOENT` and `ESRCH` as a process that is gone and returns
every other failure, and it takes a task list as absent on those two
errors alone. Each other failed read of a record or of a task list is
the walk's error, `CustodyError::Processes`, at the first walk that
meets it. Two reads inside the walk are outside that rule, both in
`dumping`. The walk reads a member's `status` for the flag
`CoreDumping`, and a status that cannot be read counts as an empty one,
that of a member whose core the kernel does not dump. Behind that flag
it reads the member's `stat` record once more for the number of the
signal, and a record that cannot be read there gives the number 0 and
no error. Where a walk returns an error, the
proof gives no list: the close returns the error, records neither
`stopped` nor `containment`, and asks no controller.

The ending step's hold runs the same proof. Where that hold returns an
error, custody of the group is not established: the proof returned the
error, or the proof passed and recorded the stop, and a later read of
the group failed, the census of the group's marker among them. What the
group holds is then not
known: the ending step (`hold` of `hardware_run/supervise.rs`) holds a
row for the group,
`unknown: the stop of process group <pgid> is not proven: <error>; the group is left for an operator`,
with the entry's `device_stop` behind it where the entry holds one, and
returns the error; the group's marker stands. That marker goes with the
group, so the step also writes the device marker where the case has
none, on a further road of that marker and through the
same writer (`Lane::unheld` of `hardware_run/close.rs`), and holds its
row under group 0. `<why>` is
`the ending step did not prove the stop of the case's process group: <error>`;
a marker whose earlier write failed is written once more at the step's
end, for its first cause, as above. Reason: the group's row stands in the role's
memory alone, and a reading of the custody directory drops the group's
marker once the group has ended, so a sweep of another episode was
admitted to the boot with the stop of the case's device functions never
shown. A case holds it: behind the group's end, a sweep of another
episode that names the same custody directory ends with exit 4 and
names the marker. Where the close returns an error, the role takes it
as its failure where it has no earlier one, ahead of the failure of a
device marker's write, and its verdict line prints the role's first
failure; the failed write stands on the marker's custody line, with its
instruction. A case holds it. Where the close passed and the hold
returns an error, a failed write of the device marker at that hold is
recorded ahead of the hold's error. The role exits 4 where it exited
2, where its lines are written. One error of a hold takes no row and no
device marker: the one of the group marker's write for an entry that
lacks a member or holds a `custody` that is no text. `Custody::hold`
itself pushes no row on an error, as before. No retry and no wait is
added, and the walk at the limit stands as it was.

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
