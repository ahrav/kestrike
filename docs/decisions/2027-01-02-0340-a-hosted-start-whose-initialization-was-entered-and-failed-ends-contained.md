# 2027-01-02. A hosted start whose native initialization was entered and failed ends contained, whatever its network function reads

A hosted start claims its network function ahead of its environment. Where
its environment's stage refuses at or behind the entry of the native
initialization's call and hands back no environment, the start ends
contained: the Rust `start` returns `StartError::Contained`, and the C
`kestrike_start` returns `KESTRIKE_START_CONTAINED` with the stages the
start had completed and no token. For those two the polling thread tells
the containment ahead of its park, and the call returns on that notice and
joins nothing. The client program has a starter of its own: the polling
thread arms the starter's half of the hold and tells the stage's refusal,
and the starter joins it, attempts its `end` record, unless it unwinds
ahead of the attempt, and parks. This build keeps the mark of the boot and
the lock of the mappings' directory at this end, also behind a release
that ran to its end.

That holds whatever the function's command register reads. At this end
this library's stop check writes nothing to the function. It attempts one
read of the command register and, if that read shows bus mastering off,
waits for Transactions Pending to read clear: the claim's stop
(`Claimed::stop` and `shown_stopped` in
`crates/kestrike/src/native/dataplane.rs`) is not changed by a line.
Whatever that check answers, the start is held. The check is made for one
refusal more than before: a refusal whose captured log lacked the line of
a probe (`EnvError::Unprobed`) returned with nothing asked of the
function.

The rule has one place, `failed_at_its_initialization` in
`crates/kestrike/src/native/hosted/runtime.rs`, which the polling thread
alone asks. It asks one question of the environment's refusal,
`EnvError::entered` in `crates/kestrike/src/native/env.rs`: whether the
refusal came at or behind the entry of the initialization's call, whatever
the captured log shows of a probe. `in_reach` is not changed, so a caller
of it that runs no hosted start keeps its answer.

An unwind that leaves the environment's stage is held as that stage's
returned failure is. It names no refusal and shows no release, so the
polling thread reads what its frame holds: the stages' times, which end at
the arena's where the arena's stage completed and the environment's did
not. The comment at that reading says how far it reaches.

The bring-up asks the same question where it decides whether to end the
ring of the pins (`run` in `crates/kestrike/src/native/bringup.rs`). That
changes one case, for each caller of that function, the owner program's
start among them: behind a refusal whose log lacked a probe line, where
the start made a ring and no finish ran, the ring is not ended and the
library's pages stay pinned. Behind a refusal of the timers, of the core,
of the initialization and of a page of the library the ring was kept
already. A ring that is not ended is not an arena that is kept, and the
value the bring-up returns is the same. The owner's other readings of a
failed start go on asking `EnvError::probed`, and this decision claims
nothing for them: it is of the hosted start's return alone.

A start through the C interface attempts the echo of the log that its
environment's stage kept, ahead of the containment's notice, as it
attempted it ahead of a stage's number. The echo is an attempt: the stage
keeps the log of the initialization's call, which holds no line of a
timer's refusal or of a wrong core; an empty log is not echoed; and the
error stream can drop a line. The header and the C interface's guide say
that a start replays the captured log only where it returns the
environment stage's number. That is not kept for this return, and a notice
stands beside both places.

From the return of the failed initialization's call to the hold, the
polling thread's park or, for the client program, the arming of the hold
that its starter pays, the start asks the host for no memory in a way that
can end the process, and the client program's polling thread asks for none
behind that arming either, where it tells its refusal: the release's list
of stages takes its room ahead of the stages, and the native log's queue
refuses and counts a line whose copy gets no memory. Two things are outside
it and stay open below: the memory
that the environment's stage takes behind its failed call, for its
captured log and the reading of it, and the record that the client
program's starter builds behind its armed half.

The invariant: no memory that a device can still write is given back.

Reason: the initialization's probe programs the function. Where the stage
then fails, no environment comes back, so no port is shown to the start:
nothing of the start can clear the function or reset it and read that
back, and its release never reaches the stage `PortStop`, where a reset
stands behind a stop that is shown. That says nothing of what the native
libraries hold, nor of a reset inside the probe. Before this decision the
start could return its stage's refusal on a command register that read bus
mastering off and then no request pending, or with no reading at all where
its log lacked a probe line. Behind a release that ran to its end it then
gave the lock back and attempted to lift the mark, and on a host with no
IOMMU the process's end hands back the memory whose addresses the probe
gave to the card. A register that reads quiet does not show that the
device writes no more. Its reset, read back, does, and at this end none
can be read back. A log that lacks the line of a probe is a diagnosis and
no proof that no probe ran, so a refusal whose log shows no probe is held
the same way.

What the caller loses:

- The stage's number and its diagnosis. The Rust refusal's cause, its
  release and its stages' times do not come back, and the C number no
  longer names the environment's stage. `Contained` carries the stages
  that the start had completed, which is no list of what is still
  allocated.
- The leave to end the process. The process stays alive until the host or
  the device is confirmed contained from outside.
- The use of that mappings' directory in that boot: the mark of the boot
  refuses the boot's next start over it. When the host can serve again is
  decided by its containment from outside, and not by a lock, a stage's
  number, a quiet reading or a missing mark.

Where the card had in truth stopped, or an IOMMU shut it out, that is a
cost with no harm kept out. A shortage of hugepages that fails a start
inside the entered initialization, with no environment returned, now ends
that start contained with its mark kept, whether or not a probe ran:
nothing at this end shows which. A shortage that refuses the arena ahead
of the initialization returns as it did. Two things spoke against holding
a start whose log shows no probe: it contains a start behind every failed
initialization on a reading that no line of this repository makes, and the
notices must then name the end as an entered initialization and not as one
that failed behind its probe, which they do. The decision of 2027-01-01
that opens "A refused start resets the network function its caller
claimed" states why a missing line is no proof.

None of these is proof that a card is contained: a register that reads
quiet, an IOMMU that somebody assumes, a missing mark, a service's time
limit, the end of the process, and the contained return itself.

The texts that ship keep every standing sentence. Two promises of theirs
meet this end. The hosted client's guide, `docs/agents/hosted-client.md`,
promises the ordinary refusal on the quiet pair of readings, in its entry
on a start whose function is shown stopped. The C header and
`docs/agents/c-interface.md` say what a returned stage's number shows and
give the leave to end the process behind it. Neither is kept here and
neither is withdrawn: a notice NOT KEPT stands beside each place, and both
promises stay owed. `docs/client-host.md` gives neither promise: its
paragraph on a start refused behind a live environment is of another
start, and its notice says so. What is kept: at this end this library's
stop check writes nothing to the function. It attempts one read of the
command register and, if that read shows bus mastering off, waits for
Transactions Pending to read clear. A start that refused before entering
native initialization keeps its existing return. This rule adds no
network-custody hold to that refusal, and it changes no existing held
release.

This adds to the decision of 2027-01-01 that opens "A refused start resets
the network function its caller claimed" and to the entry of 2026-12-27 in
`docs/DECISIONS.md` that opens "A start through the C interface echoes the
log". It replaces and amends neither: the claim's stop is as it was. What
changes is for which refusals the hosted start asks it, one more than
before, and what the start does with its answer at this one end.

Not shown: the cases run over scripted stages, a file-backed command
register, a made kernel and library for the pins, and a scripted card that
writes from its construction. As the decision of 2026-12-26, amended
2026-12-29, records, an owner's ENA on a host without an IOMMU kept
writing the owner's memory after its bus-master clear read back, until its
own reset. No device run recorded by this project shows those writes at a
hosted client's failed environment stage with no environment returned;
that history rests on the code and a scripted card. No start was run on a
device for this decision. The case that refuses every allocation from the
failed initialization's return to the hold scripts no stage that fails
behind an initialization that returned 0, by its timers or by a wrong
core, so what the native libraries' finalizers ask of the host at those
two ends, the lines they may log through the shim among it, is not shown,
and nobody has read it.

What stays open:

- What a probe gave the card beyond what stands pinned when the
  initialization returns. A reading of the native sources, by a reader
  outside this change and by no run, found that the memory of the
  device's queues and its pins outlive the finalizers that a timer's
  refusal and a wrong core run, on both roads. That reading is of what
  stands at the initialization's return. It is no word on every address
  that a probe ever gave the card, and a finding against it reopens this
  decision. The limit is of the evidence and not of the duty: the
  invariant is of any memory that the device can still write.
- A positive proof that no probe ran. By itself it gives an entered start
  no stage's number back: the standing header ties that return to the
  readings of the function as well.
- The other reads that are taken for a stop, and a reset that could be
  shown with no port, which would give the promised refusal back.
- The owner's roads, which go on reading `EnvError::probed` where they
  lift the mark and judge a failed start.
- An unwind behind a handed-back environment. Where the wait for the
  function's reset unwinds inside the release, the polling thread's own
  asking can show a clear alone, and the thread then resumes the panic
  with no reset read back.
- Memory that the environment's stage takes behind its failed call, for
  its captured log and the reading of it, and the record that the client
  program's starter builds behind its armed half: a host that gives none
  there ends the process.
- A live environment whose pages were refused and whose reset is not
  shown parks with no attempt at the echo of its kept log.
- Five waits between the failed initialization's return and the hold have
  no bound of this decision, each as it stood: the lock of the native
  log's stream where the wait for its queue offers a count, that kind of
  lock where the environment's stage flushes its capture, a read of the
  function's configuration space that the kernel holds, the client
  program's join of the helper of its log where its supervisor drops, and
  the park's own write of its notice; while one stands the process keeps
  its memory and gives nothing back, the notice may not be out, and the
  terminal's three signals may not be ignored yet.

Rejected:

- A claim's stop that refuses with nothing read where no port holds the
  function. The header says that the library reads the command register
  once there, and a caller relies on it.
- Holding only a refusal whose log shows a probe. The log's silence is no
  proof.
- A return of the stage's number beside a parked thread. The number is the
  caller's leave to end the process.
