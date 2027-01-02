# 2027-01-02. The hardware lane fences a host from ahead of a case's start until the end of the ending step lifts the fence, its kill point reads the files it made, a read that fails proves neither a stop nor an absence, and no case starts behind a hold

Four decisions on the hardware lane's stop of a case, under
`crates/kestrike-tools/src/`. Nothing of them was run on a device.

## One fence for the device, from ahead of the start

The file that the lane writes ahead of a case's start,
`starting-<pid>.json` under the process ID of the role that supervises
the case (`Lane::supervise` of `hardware_run/supervise.rs`), is the
host's fence for the case's device functions. It names no process
group, so a reading of the custody directory holds the host for it in
the boot it records until the file is removed, and a start whose write
of it fails starts no case. The lane removed it as soon as the group's
marker was written. It now stays, and the group's marker stands beside
it.

In the boot that the file records, the lane takes it away in the six
ways of this list and in no other.
Behind a started case one place does it: `settle`, the last act of the
ending step (`Lane::end`), for the first four. They are the lane's four
reasons to take the file away. None of the four proves that a device
stopped, and the lane takes each for a shown
stop: an acknowledgement is the controller's word, a sent kill hands
the hold on to its marker, which is read back, a clean close is the
case's own answer to the lane's signal, and the fourth is the leader's
own exit 0 with nothing left of its group. The last two are
removals outside `settle`, each as before, and show nothing of a
device.

- The controller acknowledged the case's containment, its answer
  `contained <case id>` with exit 0, whatever the ending step then
  returned. The lane reads the acknowledgement where it read it before,
  from `acknowledged` of the `containment` in the case's record, at the
  return of the containment (`contained` of `hardware_run/close.rs`);
  the case's handle keeps it from there, and `settle` reads the handle.
- A close read the case clean: the leader's exit 0 inside its grace,
  behind the close's SIGTERM, with no other member read in its group.
  No kill was withheld, by the watch or by the kill itself, the leader
  had not ended at the close's read ahead of its signal, and the case's
  output, which the close reads once behind the exit, holds no custody
  notice and gives its text. The ending step then passed, holds no row
  for the group and read no member of it at any of its reads; the start
  wrote the group's marker; and that marker holds nothing by the
  judgment that an admission gives it.
- The lane sent the case's kill at the role's kill point, and the kill
  marker `killed-<episode>.json` reads back, to the reader by which a
  sweep's admission judges a marker (`holds_with_no_group` of
  `hardware_host/custody.rs`), as one that holds the host in the running
  boot with no process group. The hold then passes to that marker,
  which nothing in the lane removes behind a sent kill, so at no moment
  does neither file hold. Where the kill marker is missing, does not
  read or records another boot, the fence stays with a row that says
  which.
- The case ended by itself: the watch read the leader's exit 0 with no
  other member left in its group, the entry holds no `stop`, and no
  close and no containment was attempted. The ending step then passed,
  holds no row for the group and read no member of it at any of its
  reads; the start wrote the group's marker; and that marker holds
  nothing by the judgment that an admission gives it.
- A start that made no process removes the file it wrote.
- A sweep that finds a role's process dead writes
  `supervisor-<pid>.json` and then removes the file, on the return of
  its own write and with no read back (`mark_dead_supervisor` of
  `hardware_host/marker.rs`).

Every other
road leaves the fence, with no act at that road: an error of a clock, a
census, a send, a wait or a proof; members that still run at the limit
of a stop proof; no controller, or one that did not acknowledge; a hold
that failed; a withheld kill; an exit with another status than 0, as a
case gives that fails its own assertion; a death by a signal; a core
that the kernel dumped; a watch that failed; a kill that the lane did
not send since the group had ended at its read, whatever the leader's
status; a stop of the watch behind which no close was claimed; a member
that the ending step read once behind the leader's end; a member that
the start recorded and that lives in another group; and a group's
marker that the start did not write. The lane then holds one row
under group 0, ahead of each row of the case's group, and the role ends
with exit 4 where its lines are written. The row reads
`unknown: the stop of the case's device functions is unproven: <cause>; <the port and the PCI functions of the entry's mappings>; the host is left for an operator`.
An ending step that unwinds does not reach `settle`: the file stands
as the start wrote it, and the lane holds no row for it. The sweep that
ran the role reads the file behind the role's end.

Where a controller is configured, a case that exits with another
status than 0 asks it for the containment through `contain_or_hold`,
as a case that exits with a member left does, and its acknowledgement
lifts the fence: the role then ends by its ordinary failure. A core
that the kernel dumped and a watch that failed ask nothing.

The cause is words and no part of the fence. A road that knows why the
stop is not shown leaves its cause with the case's handle, and the
first one left stands: the kill that the watch withheld, with what it
read; the grace that the case outlived; the grace whose wait ended with
an error, so that its outcome is not known; the end inside the grace
with no clean close; the containment that ended with an error, that
left members running, or that no controller acknowledged; an error of
the close ahead of those; the clean close that the ending step did not
confirm; the hold of the ending step that returned an error; and the
kill marker that did not read back. `settle` writes the row's text into
the fence as its `custody`, with the member `held`, by which a lane of
another process takes the file for a hold also while its writer lives.
Where the cause is the grace that a ready
case outlived and the start wrote the group's marker, the file carries the `release`
`the case's device functions are shown stopped or the host is contained`,
as the marker of that timeout carried it; with every other cause the
file names no `release`, and a reading of the custody directory gives
the condition of the start's file, `its case is contained`.
Where that write fails, the file still stands at its name and still
holds. Where the write failed ahead of the file's open, as where the
boot identity does not read, it stands as the start wrote it, with the
start's own words. Where it failed behind that open, the file can stand
empty or cut short, and a reading of the custody directory holds the
host for it as for a marker it cannot read. Either way the row carries,
behind its text, the instruction
`this cause could not be written into the case's fence, so take this host offline`,
the role fails for nothing more, and one line of the role's
error stream names the file. No second write and no retry is made.

What went out, since the fence makes it needless: each point at which
the close or the ending step wrote or removed a marker
`device-<episode>-<pgid>.json`, the write of that marker once more
behind a write that failed, and what only they used. `Lane::close`
writes no marker and removes none.

This replaces clauses of the entry of 2026-12-29 in `docs/DECISIONS.md`
that opens "Where a ready case of the hardware lane outlives its grace
behind SIGTERM"; that entry keeps its words where it stands. Of it this
change does not keep:

- that the marker and its row name the timeout, the grace that the
  case outlived: the file and the row name the first cause that a road
  of the lane left, a withheld kill among them;
- that the hold is a marker `device-<episode>-<pgid>.json` which
  `Lane::close` writes where it writes `device_stop`: the hold is the
  fence, written ahead of the start, and the close still writes
  `device_stop` into the entry;
- that the lane holds the marker's row on each return of `close`: the
  row is held from the end of the ending step;
- that a write that fails fails the role with
  `<case id>'s device marker could not be written under <directory>: <error>`:
  the one write that can fail behind a started case is that of the
  cause, and it fails nothing; the row keeps the instruction to take
  the host offline;
- that the marker and the silent controller's marker go through one
  writer, `mark_host` of `hardware_run/controller.rs`: `mark_host`
  writes the silent controller's marker alone;
- that a removal that fails behind the acknowledgement is passed over:
  the lane then holds a row under group 0 that names the fence, and the
  file holds the host at the next reading of the custody directory.

Reason: the lane marked the host at each point that found the stop of
a case's device functions unproven, so each road that no point stood
on freed the host once the case's group had gone, since the group's
marker goes with the group. Such roads were found one after another: a
case that exited by itself, left a member and was refused its stop
proof; an error of the clock behind SIGTERM with a reap that passed;
members that still ran at the limit of a stop proof, which is no error;
a close with no controller; and a writer of the marker that failed
throughout. With the fence the host is held unless an end of that list
takes the file away, and a road of the lane that nobody wrote a line
for leaves the file standing. The invariant it
keeps: no case and no role starts on a host while an earlier case of
this boot may still hold a real device, and only what shows a stop
lifts the hold. The section "No start behind a hold" below says where
that judgment is made and what it leaves open.

What it costs: a host is held, until an operator removes the file or
the host boots anew, behind ends that say nothing of a device: a case
that fails its own assertion or dies by a signal; a case
that a deadline or a lane signal stopped and that no controller
contains; and an error of the close or of the ending step that has
nothing to do with the device. A role whose case so ended exits 4 where
it exited by its failure alone. No lane of the tree configures a
controller: no file sets `KESTRIKE_HARDWARE_CONTROLLER`, and the FIS
lane passes no `--controller` to its roles. So on every lane of the
tree a case that fails its own assertion holds its host until an
operator removes `starting-<pid>.json` or the host boots anew, and the
sweep that ran it ends with 4 and starts no further role.

What an operator and a sweep see: the role prints the row on a custody
line and exits 4, also where a line of its output cannot be written. A
sweep reads the custody directory it was given and no other, so every
call has to name the same resolved directory: the next sweep that names
it refuses before any role with `custody held on this host` and names
the file, with the condition of its removal. The sweep that ran the
role reads the directory behind the role's end and behind each batch of
its roles, and a lane reads it ahead of each case's start.

Limits of the fence itself. An ending
step, a close, a containment or a kill that unwinds does not reach the
place that holds the row: the file stands, and the role does not exit 4
by it; the sweep that ran the role takes the role for held by the file.
A sweep or a role reads the custody directory its command names and
no other. The fence's name is the
supervising role's process ID, so the cases of one role share it, and
the lane starts no next case while it stands. A start never writes
over a file that stands at that name in the running boot: it judges
the file as an admission does, leaves one that holds and is refused,
and makes its own file exclusively; a file of an older boot there
holds nothing and goes, as an admission removes it. The sentence
`<case> was starting when its supervisor ended`, which the start writes
and a sweep's marker for a dead supervisor repeats, stands in the file
through the case as well: a supervisor that ends while its case runs
leaves it, and the case it names was then running.

## No start behind a hold

No case and no role starts on a host while an earlier case of this boot
may still hold a real device. The fence and the markers are the files
that say so, and the judgment of them is made where a case starts and
where a sweep goes on.

- **The start's own read.** Inside the lane, behind the write of the
  case's fence and straight ahead of the spawn, the lane reads the
  custody directory by the strict judgment of an admission and removes
  nothing (`holding_ahead` of `hardware_run/supervise.rs`, through
  `holding_custody` of `hardware_host/custody.rs`). A file that holds
  the host refuses the start: the lane takes its own fence away again,
  holds a row for the file, and the role ends with 4. A directory that
  cannot be read refuses as well. Two kinds of file do not refuse: the
  start's own fence, and the files of a live peer, which are a fence
  that carries no `held` and whose `supervisor` the process table shows
  alive under the start time that the fence records
  (`supervisor_started`), and the marker of a process group that names
  that supervisor. So a role that is run by hand, a role's next case,
  a role beside a held one, a role that a sweep signalled behind its
  last check, and a caller of the library are each refused by the file
  and not by a parent that read an exit. The kill marker of a role's
  own profile is no peer's file: in the committed manifest the one
  profile with a kill point, `host-pair-two-owners-sigkill`, declares
  one case a role, and none starts behind its kill.
- **An entry is taken fresh.** A start refuses an entry that holds a
  `containment`, as it refuses one that holds a readiness: an
  acknowledgement that stood in the entry ahead of the start answers no
  request of this case.
- **A group's marker is its case's.** The write of a group's marker at
  the start makes the file. A file at the name that holds the host, as
  the marker of an earlier group of the same number whose recorded
  member lives, stays with its bytes, and the write fails as a marker
  that could not be written. A later write of the same case adds the
  members it finds to the ones that the start recorded and replaces
  none. The removal behind a passing end reads the file first and takes
  it away only where it names this supervisor, this episode and this
  case.
- **A sweep reads the directory behind each role and behind every
  batch.** Behind the end of a role, the sweep reads the custody
  directory by its admission's judgment and removes nothing. A file
  that holds the host and names the role's process as its `supervisor`
  makes the role count as held whatever its exit: the sweep sends
  SIGTERM to the roles beside it, starts nothing further and ends with
  4. The marker of the role's own kill is the hold that its profile
  declares and ends no role beside it. A file of a role that still runs
  names another process and is not judged there. Behind every batch,
  the last among them and one that failed, each role of the batch has
  ended, and every file that holds is then a hold of this host: the
  sweep starts no later batch and ends with 4. A directory that cannot
  be read counts as held at either read. The kill marker and the
  controller's marker name their writer as `supervisor`. A 4 that the
  sweep read once stays its result: no later line that cannot be
  written and no later batch turns it into another number. A sent kill
  holds this host until its file is released; a receipt that cannot be
  read holds nothing by itself.

What this leaves, each by its name.

- A case whose read passed in the moment in which a peer's end was
  still open started beside a running case, as the roles of one batch
  run.
- Another custody directory. A lane and a sweep read the directory
  that their command names. A custody directory belongs to one host: a
  marker names a boot and no host, so two hosts that share one
  directory judge each other's files by their own boot, and one of them
  removes the other's fence as a file of another boot. Open, as on
  `main`.
- A launcher that ends ahead of its roles. The FIS campaign waits for
  the command that it starts as its lane. Its default is the lane
  itself, which waits for its roles; another command behind `--lane`
  that ends while a role of it still prepares leaves that role to
  write its fence behind the campaign's read. Open.
- Another view of the process table. The judgment of a group's marker
  reads the recorded members in the reader's process table. A reader
  that sees another table than the marker's writer, or another offset
  of start times, can take a living member for gone. Open.
- A case that kills the holder of a device itself. The declaration of
  the warm cycle whose parent kills its device-owning child and then
  exits 0, `pk1-process-kill`, is pending and runs on no host, and so
  is `owner-supervised-sigkill`, whose case sends its kill itself. Such
  a case runs on no host before its exit 0 stops counting as the
  leader's own exit 0 of the list above. The lane's guide says so where
  it names the two declarations. Open.
- A member born between the listing of a group and the removal of its
  marker loses its marker, as on `main`; no second listing is made.
  Open.
- The channel's `contain-endpoint`. Its outcome is joined behind the
  end of the ending step, so an endpoint containment that failed does
  not keep the fence of a case that exited 0 with no member left. Open.
- No write of a marker is followed by a sync of the file system: a
  host that loses power keeps no more of the custody directory than its
  file system wrote, and a new boot judges a file of the old one that
  reads and is not marked durable as holding nothing.

## The kill point holds each stream it reads to the file the lane made

At a role's kill point the watch reads the case's two streams for a
custody notice and withholds the kill where it reads one, or where a
stream gives no text (`withheld` of `hardware_run/supervise.rs`). It
reads each stream through `read_made` of `hardware_host/facts.rs`,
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
that turn reads both streams by the files the lane holds. A close that
reads a case clean makes the same read once more, behind the leader's
exit, and a notice or an output that gives no text there makes the
close no clean one. The readiness
search, whose line dates the kill point, and the relay of observations
still read a stream by its name, and so does the channel's read of a
census (`transcript` of `hardware_run/lane.rs`): a file put at a
stream's name can hide or forge a readiness line, an observation or a
census line. The read behind the case holds each stream to the file the
lane made once more, behind the kill; it does not show that the
readiness line stood in that file when the search read it. A notice the
case writes behind the kill point's one read does not withhold the
kill, as before.

## A read that fails proves neither a stop nor an absence

The lane reads the kernel's process table to prove that a case's group
stopped and to judge whether a group's marker still holds the host. A
record or a task list that could not be read, for whatever cause, was
taken for a process or a task that had gone. Such a read now counts as
an absence on `ENOENT` and `ESRCH` alone (`present_fields` of
`hardware_host/custody.rs`). Every other failure decides nothing, and
what reads it says which read failed.

- The stop proof (`stopped` of `hardware_host/stop.rs`). A walk of the
  proof reads a member's record and each task's record through
  `present_fields`, and takes a task list as absent on those two errors
  alone. Each other failed read is the walk's error,
  `CustodyError::Unread` with the path of the read. The proof then
  gives no list: the close returns the error, records neither `stopped`
  nor `containment` and asks no controller. The ending step's hold runs
  the same proof. Where that hold returns an error, the ending step
  (`hold` of `hardware_run/supervise.rs`) holds a row for the group,
  `unknown: the stop of process group <pgid> is not proven: <error>; the group is left for an operator`,
  and returns the error. The group's marker goes with the group, and
  the fence holds the host behind it.
- The judgment of a group's marker, by a sweep's admission and by the
  FIS controller (`held_custody`, through `still_held`, `shown_alive`
  and `holds_memory` of `hardware_host/custody.rs`). A `stat` record or
  a `task` list that is absent is a process or a task that has ended.
  One that fails with another error leaves its process possibly alive
  and possibly a member of the group. Unless a recorded member is shown
  alive, which holds the marker by the group's own line, the marker
  stays, and its line reads
  `process group <pgid> of <place>; the census could not decide whether the group is gone, so <marker> is judged held: <path> cannot be read: <error>`,
  with the path of the first such read among the recorded members. A
  task that is shown alive holds the marker on either side of a task
  record that cannot be read. The census of a case's start, of its stop
  and of its kill (`group_census`) meets the same reads and ends with
  the same error in place of a list that leaves a process out.
- The grace of a close. Where the wait of the grace behind SIGTERM ends
  with an error, of the clock, of the sleep or of the read of the
  leader's status, the close does not know the outcome of the grace. It
  writes no `grace`, writes a `device_stop` that says so and gives the
  error, asks no controller and returns that error, the first it met.
  The fence stays, with that sentence as its cause.

An operator who reads the line of a census that could not decide shows
that no process of the group is left and that no process lives, in
whatever group, under a recorded pid with its recorded start time, and
then removes the marker, or boots the host anew. Where either is not
shown, the marker stays. `docs/agents/ci.md` holds that instruction.

Reason: a walk of the stop proof read each member through a reader that
gives nothing where a record cannot be read for any reason. A read that
failed for another cause than the process's absence, as at the lane's
own limit of open files, read as a group with no running member: the
close recorded every member stopped and asked the controller, whose
acknowledgement sends the group its SIGKILL. The judgment of a marker
read the same way, so a sweep's admission removed the marker of a group
whose member it could not read, and the next role started on the host.
A close that met an error between its SIGTERM and the end of the grace
returned it with nothing said of the device.

Limits. The reader that gives nothing for every failed read,
`stat_fields`, keeps two callers: the two reads of the silent controller's
marker in `hardware_run/controller.rs`, of the controller group's own
record and of the holders of its pipes, which can leave a process out of that
marker's list; the marker names no process group and holds the host
whatever it lists. `dumping` of `hardware_host/stop.rs`
reads a member's `status` for the flag `CoreDumping`: a status
that fails to read with an error that is no absence is an error of the
read, so the watch fails and sends no kill, and the stop proof is
refused. Behind the flag it reads the
member's `stat` record for the number of the signal, where a record
that cannot be read gives the number 0; the member itself is listed by
the strict read ahead of both. A record of any process of the table that cannot be
read refuses every stop proof and keeps every group's marker, until the
record reads or is gone. A marker can still be taken away though a
successor of its group was born behind the listing.
