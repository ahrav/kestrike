# 2027-01-02. A hosted start whose native initialization was entered and failed ends contained, whatever its network function reads

A hosted start claims its network function ahead of its environment. Where
its environment's stage refuses at or behind the entry of the native
initialization's call and hands back no environment, the start ends
contained: the Rust `start` returns `StartError::Contained`, the C
`kestrike_start` returns `KESTRIKE_START_CONTAINED` with the stages the
start holds and no token, and the client program parks behind its attempt
at its `end` record. The polling thread tells the containment ahead of its
park and the call joins nothing. The mark of the boot and the lock of the
mappings' directory stay, also behind a release that ran to its end, and
the bring-up does not end the ring of the pins.

That holds whatever the function's command register reads. At this end
this library's stop check writes nothing to the function. It attempts one
read of the command register and, if that read shows bus mastering off,
waits for Transactions Pending to read clear: the claim's stop
(`Claimed::stop` and `shown_stopped` in
`crates/kestrike/src/native/dataplane.rs`) is not changed by a line. The
answer of that check returns no start at this end.

The rule has one place, `failed_at_its_initialization` in
`crates/kestrike/src/native/hosted/runtime.rs`, which the polling thread
alone asks. It asks one question of the environment's refusal,
`EnvError::entered` in `crates/kestrike/src/native/env.rs`: whether the
refusal came at or behind the entry of the initialization's call, whatever
the captured log shows of a probe. `in_reach` is not changed, so a caller
of it that runs no hosted start keeps its answer. The bring-up asks the
same question where it decides whether to end the ring of the pins
(`run` in `crates/kestrike/src/native/bringup.rs`), for every caller of the
bring-up: there a start holds more than before and returns the same.

A start through the C interface echoes the log that its environment's
stage kept ahead of the containment's notice, so a host that reads the
contained number has had the native lines of the failure on its error
stream, where that stream drains, ahead of the call's return.

The invariant: no memory that a device can still write is given back.

Reason: the initialization's probe programs the function. Where the stage
then fails, no environment comes back, so no port of the start holds the
function, nothing of the start can clear it or reset it, and its release
never reaches the stage `PortStop`, where a reset stands behind the stop.
The start returned its stage's refusal on a command register that read bus
mastering off with no request pending, lifted the mark and gave the lock
back; on a host with no IOMMU the process's end then hands back the memory
whose addresses the probe gave to the card. A register that reads quiet
does not show that the device writes no more. Its reset, read back, does,
and at this end none can be read back. A log that lacks the line of a probe
is a diagnosis and no proof that no probe ran, so a refusal whose log shows
no probe is held the same way.

What the caller loses:

- The stage's number and its diagnosis. The Rust refusal's cause, its
  release and its stages' times do not come back, and the C number no
  longer names the environment's stage. The kept native log is what says
  why the environment did not start.
- The leave to end the process. The process stays alive until the host or
  the device is confirmed contained from outside.
- The use of that host until a reboot by a platform reset: the mark of the
  boot refuses the boot's next start over that mappings' directory.

Where the card had in truth stopped, or an IOMMU shut it out, that is a
cost with no harm kept out. A host that is short of hugepages now ends its
first start contained, with its mark kept, though no probe ran there,
because nothing at this end can show that. Three things spoke against
holding such a start: it contains a start behind every failed
initialization on a reading that no line of this repository makes; the
notices name the end as an initialization that failed behind its probe;
and no refusal of the environment's stage is left that returns with a
native log. The way back is a positive proof that no probe ran. It is
work of its own and is not built here.

None of these is proof that a card is contained: a register that reads
quiet, an IOMMU that somebody assumes, a missing mark, a service's time
limit, the end of the process, and the contained return itself.

The texts that ship keep every standing sentence. The C header,
`docs/agents/c-interface.md`, `docs/agents/hosted-client.md` and
`docs/client-host.md` promise, for this end, a refusal behind a quiet
reading and the leave to end the process behind a returned stage's number.
Neither is kept here and neither is withdrawn: a notice NOT KEPT stands
beside each place, and both promises stay owed. What is kept: at this end
this library's stop check writes nothing to the function. It attempts one
read of the command register and, if that read shows bus mastering off,
waits for Transactions Pending to read clear. A start that refused before
entering native initialization keeps its existing return. This rule adds
no network-custody hold to that refusal; it changes neither an existing
held release nor the treatment of an unwind.

This adds to the decision of 2027-01-01 that opens "A refused start resets
the network function its caller claimed" and to the entry of 2026-12-27 in
`docs/DECISIONS.md` that opens "A start through the C interface echoes the
log". It replaces and amends neither: the claim's stop and the asks that a
start's caller makes stay as they are, and what changes is what the hosted
start does with a quiet answer at this one end.

Not shown: the cases run over scripted stages, a file-backed command
register, a made kernel and library for the pins, and a scripted card that
writes from its construction. As the decision of 2026-12-26, amended
2026-12-29, records, an owner's ENA on a host without an IOMMU kept
writing the owner's memory after its bus-master clear read back, until its
own reset. No device run recorded by this project shows those writes at a
hosted client's failed environment stage with no environment returned;
that history rests on the code and a scripted card. No start was run on a
device for this decision.

What stays open:

- What a probe gave the card beyond what stands pinned when the
  initialization returns. A reading of the native sources, by a reader
  outside this change and by no run, found that the memory of the
  device's queues and its pins outlive the finalizers that a timer's
  refusal and a wrong core run, on both roads. That reading is of what
  stands at the initialization's return. It is no word on every address
  that a probe ever gave the card, and a finding against it reopens this
  decision.
- A positive proof that no probe ran, which would give a start that probed
  nothing its return back.
- The other reads that are taken for a stop, and a reset that could be
  shown with no port, which would give the promised refusal back.
- The owner's roads, which go on reading `EnvError::probed` where they
  lift the mark and judge a failed start.

Rejected:

- A claim's stop that refuses with nothing read where no port holds the
  function. The header says that the library reads the command register
  once there, and a caller relies on it.
- Holding only a refusal whose log shows a probe. The log's silence is no
  proof.
- A return of the stage's number beside a parked thread. The number is the
  caller's leave to end the process.
