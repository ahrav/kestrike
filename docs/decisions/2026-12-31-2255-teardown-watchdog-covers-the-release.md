# 2026-12-31, amended 2027-01-02. A start of the bring-up reserves the worker of its teardown watchdog ahead of its first stage, and its release begins the one deadline where it begins, so the port's stop stands under it, and the release gets no second watch

One watchdog covers a release of the dataplane's bring-up
(`crates/kestrike/src/native/bringup.rs`) from its first stage through the
checkpoint of the environment's finish. What the code does now, in four
sentences. A start reserves the watchdog's worker ahead of its first stage,
so ahead of the mark of the boot, of the arena and of the environment's
probe, and the reservation returns once that worker stands in its first
wait. A reservation that is refused is an error of its own
(`StartError::Watchdog`) with nothing begun: no mark is laid, nothing is
mapped, no device is probed, and the start gives its reservation of the
environment back. The worker stands, idle, for the life of the dataplane.
Nothing in a release takes a watchdog: the release begins the deadline of
the reserved worker, by a stamp of the clock, ahead of the burst's
hand-back where the body handed its
transport back, ahead of the caller's stop where the body handed the port
back itself or a stage behind the caller's attach refused, and ahead of the
port's stop stage where no caller's stage attached. Before, the release
armed it ahead of the registration's undo, behind the burst's hand-back, the
caller's stop, the port's stop and the pools' release. The deadline is
`teardown` of the configuration, as given. This file stands beside the
entry of 2026-12-26 under "The hosted client" in
[Decisions](../DECISIONS.md) that opens "`kestrike-client` refuses a
`--teardown-ms` or `--recovery-ms` outside its range", and changes no
range. The older entries that it does change are named under "Older
entries that this decision changes" below.

**What follows from the begin.**

- A stage behind the begin is admitted only inside the deadline: `in_time`
  stands ahead of the caller's stop, the port's stop stage and each pool's
  release, as it stood ahead of the port's close and the caller's detach.
  The gate is a read of the clock ahead of a stage and no entry into the
  stage: it admits the stage or holds the release, it is not one step with
  the native call behind it, and a call it admitted runs to its return
  whatever the clock reads by then.
  The port's stop stage of a start that made no registration is gated in
  the same way (`halted`): where the deadline has passed by the release's
  begin, that release is held at the stage as `Expired` and its stop is
  not called. So three ends of that stop stand apart: proven; attempted
  and not proven, where the release is held at the stage as `Unproven`,
  or as `Unported`; and
  not admitted, where neither the stop of the allowed functions nor a
  claim's own stop is made and the function stands as the probe left it.
  The hold is `Unported` only where each of these holds: the start
  claimed nothing, holds no lease and keeps a directory of its own for
  its memory's files; its network function shows no port at its recorded
  address; no reading of the host's posture shows a guest IOMMU unit or
  VFIO in another mode than its no-IOMMU mode; and the environment's log
  shows the function's probe or is empty (`stop_allowed` of
  `native/dataplane.rs` and of `native/bringup.rs`). Where a reading
  shows either, as on a host with an IOMMU, a function with no port does
  not count as probed. A
  stop that fails under a claim is `Unproven` on every host.
  The entry of 2026-12-27 under "The hosted client"
  in [Decisions](../DECISIONS.md), which has a claimed function asked once
  a start whose bring-up returns, stands for a stop that the release
  admits: behind the third end the function is asked by nobody, the
  expired watchdog asks the supervisor, and a hosted start whose bring-up
  returns reads that hold as a function in reach.
  The burst's hand-back alone has no gate: it is made whatever
  the clock reads, behind an expiry as well, since it is the act that gives
  the release its port. Every stage behind it is admitted only inside the
  deadline, so a settling stop inside the hand-back that outlasts the
  deadline meets the caller's stop as expired.
  A hold behind an expired deadline starts no stage, and a port the release
  still holds is dropped there. Where that port still runs, as ahead of the
  caller's stop and of the port's stop stage, its drop attempts a stop with
  no watch, since the expired watchdog asks no second time. The steps of
  that stop are conditional: a clear of the function's bus mastering that
  fails runs neither the driver's stop nor the function's reset, and a
  driver's stop that fails runs no reset; a port that holds its lease and
  whose stop fails so asks the supervisor itself. The watchdog's latch of
  an expiry, by a gate, by the final checkpoint or by its worker, and its
  asking are two acts, the asking on the worker's thread behind the latch,
  so a port can drop ahead of the asking. The worker is not ordered behind
  the native call. Behind its stop the port drops with no act.
  A stop of the port that returns proven behind the deadline releases no
  pool: the release is held as `Expired` at the first pool that exists, and
  where the start made none, as behind a refused map, the undo is called
  and refuses with the watchdog's step as the registration's cause. The
  undo and the environment's finish have no gate of the coordinator ahead
  of them: each is entered whatever the clock reads, and its native call
  is admitted only inside the deadline, by a read inside its own dispatch.
  The finish refuses a registration that is still counted first, ahead of
  that read, and the release then reads the deadline at that refusal's
  return, outside the dispatch.
- Every exit behind the begin reads the deadline. `descend` and `halted`
  take the watchdog whose deadline has begun, run their stages and pass a
  refusal through `behind`. A
  started port that a refusal leaves running drops, and stops, ahead of
  that reading, so its drop's stop stands under the watchdog too. An unwind
  out of a watched stage reads it as well: each frame of the release holds
  the watchdog in a value (`Watch`) whose drop makes the final checkpoint,
  behind the port that the unwound stage still held. Where the clock has
  crossed by then and the worker has not yet published the expiry, the
  checkpoint latches it, and the watchdog asks the supervisor before the
  unwind leaves the frame. That asking does not show that a stop in flight
  finished.
- The port's own asking stays as it is. A port whose stop fails in the
  release asks the supervisor on the calling thread, and the watchdog asks
  on its own thread only at or behind its deadline, which runs from the
  release's begin. The count of askings is stated for that pair alone, the
  port and the teardown watchdog, and for a process that lives through
  both calls: a release in which the port's stop fails and the deadline
  passes then asks twice, as a recovery of the port in place can, whose
  watch stands over the port's stop in the same way. A supervisor whose
  process exits before the second entry, as the owner's can, is asked
  once. A port that reaches the release already lost asked at its loss and
  asks no second time there: where that asking returned and the release
  ends with time left, the release adds no asking, and where its deadline
  passes, the one asking it adds is the watchdog's. One further asker
  stands outside the pair: the recovery's watch that a hand-back arms,
  over a read of the port's count that is still out, asks at its own
  deadline, so that watch and the teardown watchdog can both expire inside
  a hand-back with no new failure of the port.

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
asking either: a port whose stop fails asks inside that stop under
whichever watch stands over it.

<!-- figures: bound -->
**The deadline.** The value now has to stand above what a right release
takes from its first stage on. The figures here are sums of the pauses that
the source's constants ask for on a named road. They are no readings of a
run and no bounds of a stop, since each road also makes calls that no clock
of this code bounds. A stop of the port asks for 8.19 s of pauses on the
road where the function's own reset is shown behind every pause of its
waits: 99 pauses of 10 ms for the function's pending requests behind the
clear of its bus mastering (`PENDING_READS` and `PENDING_PAUSE` of
`native/pci.rs`), two waits on the reset of 3.105 s each (`reset_awaited`
of `native/ena_reset.rs`, for the largest timeout the device can state),
and 99 pauses more at the reset's read-back. The longest road counted sums
to 30.17 s. It takes the same clear and the same two waits. The
read-back's wait for pending requests then runs out behind its 99 pauses,
so the function's own reset is not shown. A queue address then reads
nonzero behind the write of zero to the device's control register, so the
kernel's reset follows (`kernel_reset_behind`): behind it the clear waits
its 99 pauses once more, and 21 read-backs follow, each with a wait of 99
pauses, with 20 pauses of 10 ms between them. That is 24 waits of 0.99 s,
two of 3.105 s and 0.2 s. On that road the first read-back read every
queue address as zero and a later read found one standing; the road whose
reads agree, where the first read-back finds a queue address standing and
makes no wait, sums to 29.18 s. The driver's native calls and the kernel's
write of the reset come on top and have no clock of this code; a caller's
stop comes on top as well, under whatever bound its own stage holds. A
value below such a sum can have containment asked for a host whose stop was
right and slow. The tree holds two values. The client's unit of
`docs/client-host.md` gives 60 s. The owner's plan gives 60 s
(`host/plan.rs`), and on the owner's road a stop of the volume's controller
stands ahead of the port's under the same deadline: the owner's stage polls
for that stop's proof for 30 s (`PATIENCE` of
`kestrike-owner/run/stage.rs`), which bounds its polling and not the call
it stands in when that time is up. Those 30 s and the longest road of the
port's stop sum to 60.17 s, which is more than the plan's value: on that
road the watchdog asks for containment of an owner whose stops were each
right and slow. The plan's value is not changed here. The least value the
client's words take, one second, stands below both figures of the port's
stop. A deadline added to the stop's figures would hold them for every
value; it would also move the bound of the dataplane's release that the
runbooks state above the unit's stop time, so the value stays as given.

**What this does not give.**

- No run on a device stands behind it. The cases run over the scripted
  stages, a scripted clock and a file-backed function.
- The watchdog's reach ends at the checkpoint of the environment's finish.
  What follows it stands under no watchdog: the drain of the environment's
  log inside the finish, the view's drop, the caller's hook ahead of the
  arena's release, the start's own unpin of a range it pinned and the
  arena's release, each also behind a finish that succeeded. Neither
  does a start that made no environment: no watched release stage runs
  there, and what does run stands under no watch, which is the caller's
  hook where the environment's stage refused, the start's own unpin of a
  range it pinned and the release of the arena the start acquired, whose
  unmapping is attempted and not promised. Neither does a port that drops
  in an unwind of an acquisition stage behind the port's start, or of a
  body other than the hosted client's: the worker stands idle there, and
  the drop's stop has no deadline. What
  a runtime does behind the bring-up's return stands outside the release.
- A stop that an owner's tenure makes of a port it took back itself stands
  ahead of the release, under no watchdog.
- The start of the recovery watch's worker, behind the port's attach, asks
  for memory on its own thread at a time that no call of the start
  chooses; the strings that a port builds behind a clear or a reset that
  failed, ahead of its asking, and those of the stop of the allowed
  functions, ask for memory as well. Where the host refuses one of them,
  the process ends with the card live.
- The release of a start of several owners (`bringup/several.rs`) and the
  stop of each owner's port (`bringup/owner_ports.rs`) are not changed: a
  refused start of several owners stops its functions ahead of its
  watchdog, and an owner's port stops under none.

**Revised on 2027-01-01, behind a second read of the change.** The decision
stands; its statement changed in these places, each because the first form
said more than the code does.

- The port's stop stage of a start that made no registration now begins
  only inside the deadline. The first form armed the watchdog there and
  called the stop with no gate, so a watchdog already due at the arm still
  began that stage.
- The reach is stated through the checkpoint of the environment's finish,
  where the first form said through the finish, and what stands outside it
  is listed.
- "Every exit" reads "every exit that returns", and the unwind is named.
  (The revision of 2027-01-02 below takes that back.)
- The stage a release is held at is stated by the next stage that exists.
- Two askings in one release are tied to a stop of the port that fails in
  that release.
- A hold behind an expired deadline is stated by what it does with the
  port: it starts no stage, and the port that still runs stops in its drop
  with no watch.
- The figures are stated as sums of pauses on named roads. The first form
  called them what a stop waits at most, counted a road of 29.18 s as the
  longest and set the owner's road against its 60 s as room left; the
  longest road counted sums to 30.17 s, and with it the owner's road sums
  to more than its value.

**Revised again on 2027-01-01, behind a third read of the change.** The
decision and the code stand; the statement changed in these places, each
because the second form still said more than the code does.

- A stop that is not admitted is told from one that was attempted and is
  unproven and from one that is proven. The second form, and the texts
  beside it, said of every refused start what holds for a stop that was
  attempted: that its function is stopped, or asked once.
- A gate is stated as an admission: a read of the clock ahead of a stage
  and no entry into it. The second form said a stage "begins only inside
  the deadline", which reads as if the gate and the native call were one
  step; the burst's hand-back is made behind an expiry, and the worker is
  not ordered behind a native call.
- What a dropped port does is stated as an attempt at a stop whose steps
  are conditional, and the watchdog's latch is told from its asking. The
  second form said the drop asks the driver's stop and the reset, and that
  the watchdog "has asked" by then.
- The undo and the environment's finish are stated as entered, each with
  the read of the deadline that admits its native call inside its own
  dispatch; the finish's refusal of a registration that is still counted
  comes ahead of that read.
- A stop that refuses first is named on the road of a start that made no
  registration as on the other.
- The count of askings is stated for the port and the teardown watchdog
  alone and for a process that lives through both calls; a port lost
  ahead of the release adds none where the release ends with time left,
  and the recovery's watch of a hand-back is named as a further asker.
- A start that made no environment is stated as running no watched
  release stage, with what it does run under no watch. The second form
  said no release runs there, and the release of the arena it acquired is
  attempted.

**Revised a third time on 2027-01-01, behind the read of that third form.**
No line of code changed, and the sentences above are written anew where
they promised more than the code makes:

- A stop that was attempted and gave no proof holds the release as
  `Unproven`, or as `Unported`, which takes more than no claim, no lease
  and no port: a directory of the start's own for its memory's files, a
  posture of which no reading shows an IOMMU, and a log
  that shows the function's probe or is empty.
- The undo and the environment's finish are entered whatever the clock
  reads; the read of the deadline that admits their native calls stands
  inside their own dispatch, and the finish refuses a registration that is
  still counted ahead of that read.
- A supervisor whose process exits before the second entry is asked once.
- The caller's hook and the start's unpin stand outside the watch behind a
  finish that succeeded as well, and the arena's unmapping is attempted
  and not promised.

**Revised a fourth time on 2027-01-02, behind a read of the whole change
by a reader of another maker.** The code changed, and the statement
follows it.

- The worker is reserved ahead of the probe. The first forms had the
  release ask for its watchdog where it began, so the thread, its name and
  the state it shares were allocated inside the release, while a device
  could write, and a refused thread held the release with no watch. A
  start now reserves the worker ahead of its first stage
  (`Stages::watchdog`, `Watchdog::reserve`), and the reservation returns
  once the worker stands in its first wait, so that the new thread's own
  start, which asks for memory on that thread, lies ahead of the probe as
  well. A refused reservation is `StartError::Watchdog`, with nothing
  begun, and a later start runs. No release of a start of one owner is
  held for a watchdog that cannot start; `Cause::Watchdog` stays the hold
  of a start of several owners, which reserves no worker.
- One value begins the one deadline, once, by whoever comes first, the
  body or the release (`Teardown` of `native/bringup.rs`). Its reason: the
  hosted client's body alone stops its port ahead of the release, where
  its burst hands the port back and settles a frame set aside, and that
  stop stood outside the deadline. The body begins the deadline ahead of
  that hand-back, and where an unwind passes its frame, ahead of the drop
  of the burst. There is no second watch and no new stage, and the lists
  of stages in a release's report stay as they were.
- An unwind out of a watched stage reads the deadline, as stated above.
- The list of the stages that ran has its room ahead of the probe, so a
  release that notes a stage asks for no memory between its entrance and
  the port's stop.
- A start that unwound shows no reset. Where the start took its
  reservation of the environment, so that it may have entered its native
  initialization, the reading of its end (`in_reach` of
  `native/hosted/runtime.rs`) counts its function as in reach whatever a
  stop of that function answers: the polling thread arms its starter's
  hold, or tells the containment and parks, and a stop of the runtime then
  returns contained where it resumed the thread's panic before. The same
  reading counts a release held at the caller's stop behind an attached
  port as in reach, whatever held it there.
- An owner on a listed host makes a lost store cycle known in the act
  that first reads it, so a stop that is held behind that reading, and an
  unwind that is caught behind it, end the run with status 9 and the
  instruction of the reset, where they ended with status 13 before. A
  hold ahead of any reading of the cycle still ends with 13.

**Older entries that this decision changes.** Each keeps its words where
it stands; lines 6 to 18 of [Decisions](../DECISIONS.md) ask that existing
entries stay in place and that no line be added there for a new file, so
the change is stated here.

- The entry of 2026-12-27 under "The hosted client" that opens "A start
  whose caller claimed its network function". Old requirement: such a
  function is shown stopped inside the release at `PortStop`, and is
  still asked once where a start's bring-up returns. Now: that holds for
  a stop that the release admits. A release held as expired at the
  caller's stop or at the port's stop asks no stop of the function, and
  the start counts as in reach; so does a start whose bring-up unwound
  behind its reservation's taking, whatever the one asking answers.
  Somebody who relied on "asked once" gets a hold in those cases: the
  process keeps its memory and its lock. Why: a stop that the deadline
  did not admit, and a clear of bus mastering behind an unwind, show no
  reset of a function whose queues may be programmed.
- The entry of 2026-12-29 that opens "An ENA function that a start put to
  work counts as stopped only behind its own reset". It is not changed:
  this decision applies it to two ends that took a clear for the proof, a
  start that unwound and a release that returned held at the caller's
  stop behind an attached port.
- The entry of 2026-12-26 that opens "A start through the dataplane's
  bring-up whose recovery watch holds no watchdog worker". Old
  requirement, in its sentence on the teardown watchdog: where that
  watchdog's thread cannot start either, the release is held at the
  registration's undo behind the port's proven stop. Now: such a start is
  refused at its reservation, ahead of its first stage, and reaches
  neither its burst stage nor a recovery worker. Somebody who relied on
  the hold at the undo gets a refused start with nothing acquired, which
  may be tried again. Why: the worker's thread is allocated while no
  device can write. The entry's rule for a recovery watch with no worker
  stands, with the teardown's deadline not passed.
- The entry of 2026-12-26, amended 2026-12-29, that opens "A stop of a
  network function counts as shown only where". It is not changed; its
  rule for a function that a port holds is the one this decision applies.

**What stays open behind this revision.** An unwind of an acquisition
stage behind the port's start, or of a body other than the hosted
client's, drops a started port under no deadline. A start of several
owners reserves no worker and takes its watchdog behind its stops. The
recovery watch's worker starts behind the port's attach. One configured
deadline can contain an owner whose stops were each right and slow, as
"The deadline" above states; no value changes here.
