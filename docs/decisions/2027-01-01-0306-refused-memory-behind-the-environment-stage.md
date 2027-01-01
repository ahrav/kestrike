# 2027-01-01. A start that ends behind its bus probe reaches the asking it owes its network function with nothing asked of the allocator; what a start that goes on, the soak's two roads and the owners' bring-up do with a refused allocation is decided here

A start's native initialization turns the bus mastering of its network
function on, so from that initialization's return the start ends by a
road that asks the function to show itself stopped, or parks. An
allocation that fails ends the process at once, with no unwind, which is
neither. The entry of the same day on the native log's memory closed the
stretch from that return to the return of the environment's stage. This
entry takes what stands behind it: the roads of a hosted start that
fails, built with this change, and the roads this change decides and
leaves.

## The failing roads of a hosted start

From the environment stage's return to the return of the asking, a
hosted start that is refused asks the allocator for nothing of its own.
Place by place:

- The release's list of stages (`Start`'s `ran`, in
  `crates/kestrike/src/native/bringup.rs` and in the owners' bring-up,
  `crates/kestrike/src/native/bringup/several.rs`) is made with the room
  of a whole release, ahead of the pin and of the environment's stage. A
  release runs each stage once at the most, so no push grows the list.
- The asking's refusal of a function that no port of the start holds and
  whose register reads bus mastering on (`shown_stopped`,
  `crates/kestrike/src/native/dataplane.rs`) is its kind alone, `Other`,
  as each error of the register's own reads is a kind or the operating
  system's code. The stop of the allowed functions, which prints a
  refusal for an operator, words that kind there.
- `Pins::unpin` (`crates/kestrike/src/native/pin.rs`) takes each piece
  out of the table where its walk finds it and keeps no list of them, and
  the list of freed slots has room for every slot of the table from the
  table's making, which stands ahead of the native initialization.
- The caller's place ahead of the arena's release
  (`CallerStage::ahead_of_arena_release`) is not called for a start whose
  environment's stage refused at or behind its native initialization's
  call, with no finish behind it. The place stands ahead of that start's
  asking, and the client program reads the host's free hugepages there,
  which lists a directory. A stage that refused ahead of the native call
  keeps the call. **This replaces one clause of the entry of 2026-12-26 in
  `docs/DECISIONS.md`** that opens "A `kestrike-client` start reads the
  host's free hugepages once between its view's drop and its arena's
  release": the start calls the place "behind an environment's stage that
  refused" only where that stage refused ahead of its native
  initialization's call. What an operator sees: the `end` record of a
  `kestrike-client` start whose initialization failed holds
  `view=unasked` where it held `noview=<count>`, and the start reads one
  count fewer. No verdict, no exit status, no `stop` and no `check` read
  that field, and no runbook or alarm names it.
- The reading that shows a start to control its function
  (`EnaPort::read`, `crates/kestrike/src/native/ena.rs`) forms the
  address's C string in its own frame and holds the driver's name by
  reference to the driver's own static record. It is the one site the
  failing road shares with the road of a start that goes on: an
  environment that came back live and not ready is asked at its port's
  stop stage, and that asking needs the reading.

Three places of the list stand off that road and stay as they are. The
lift of a lent mark (`lifted`) needs the port's stop stage among the
stages of a release that ran to its end, which a refused environment's
release never holds, and a hosted start lends no mark. The stop of the
allowed functions is the asking of a start that claimed no function; a
hosted start claims its function, and its release asks the claim's stop
in that stop's place. The teardown watchdog of a live and not ready
environment is armed behind the asking's answer.

## Where the asking answers no: a start that did not come up is contained and publishes no end record

Reaching the asking is half of the rule. Where the function answers that
it is not shown stopped, the process has to stay, and a refused
allocation on the way to its park ends it over a device that can still
write the memory the process hands back. So from the function's answer
to the park the start asks the allocator for nothing.

A start that did not come up, one whose polling thread had not told its
starter that the driver stands, is contained where that answer is read:
the polling thread tells the containment through the shell
(`Shell::contain`, which allocates nothing by its own rule) and parks
there with the line of a function in reach. That is the road a start
with no starter's hold has had, and a start of the client program now
takes it as well (`crates/kestrike/src/native/hosted/runtime.rs`, the
arm behind the reading of `in_reach`). The starter reads the
containment's notice, and the client program parks that thread as it
does behind every containment.

**What changes for an operator.** A `kestrike-client` start that did not
come up and whose network function is not shown stopped publishes no
`end` record: a `start-fail`, and a `serve` that a stage refused, whose
initialization failed over such a function or whose release is held with
no stop of its port proven. Before, it made one attempt at that record,
with `failed` and `held`, and parked behind it. Now the polling thread
makes its one attempt at
`kestrike: the client's network function may still reach memory: ...; custody stays held until the host is contained`,
the starter makes its one attempt at
`kestrike: a stop of the client's dataplane stayed unproven or passed its deadline; custody stays held until the host is contained`,
and both park. The custody is the same: the process stays, with its
locks and its memory, and the mark of the boot stands in the bind
directory and refuses a later start in that boot. A `check` beside the
parked process answers `check:running`, and behind its end
`check:record`, as behind every park that published no record.

The record gives way because its attempt cannot be had on that road
inside this change. The polling thread boxed its refusal and copied the
release's list to tell them; the starter copied both, read a third
count, which lists a directory, formed the record's pairs as owned
strings and published them through the record writer of
`crates/kestrike/src/bind/mappings.rs`, which forms a staging name. Each
of those asks the allocator.

**What stays.** A start that came up and whose stop leaves the function
in reach still arms its starter's half of the hold and makes its attempt
at its `end` record ahead of its park. That is the road of a start that
goes on, decided below, and it is held by the cases of a served start
(`a_served_start_that_stopped_behind_a_held_pool_and_an_unshown_clear_parks_behind_its_end_record`
and its neighbours). A start whose bring-up unwound arms that half as
well and resumes its panic on the starter, as it did.

**The way back** is a writer of the record that asks the allocator for
nothing, in the bind module's record writer and in the client program's
record, which returns the record to this road. It is a work of its own.
Until it lands, the sentence of
`docs/runbooks/failover/RB-bind-volume.md` that a client "attempts its
`end` record ahead of this park where its starter did not unwind" holds
for a start that came up alone; the same runbook already reads a missing
record as no attempt or a failed publication, with the custody the same.

The case is
`native::hosted_tests::boot_mark::a_failed_start_over_a_live_function_parks_both_its_threads_with_every_allocation_refused`:
through the program's own admission and its guarded start, the refusal
stands from the environment stage's refusal until both threads have
parked, the polling thread's count of allocation calls is the same at
the function's answer and at its park, and the starter made no request
under the refusal.

## Two sites that joined: the take of the held lines, and a port's re-initialization

`held` (`crates/kestrike/src/native/env.rs`) takes the lines a hold of
the native log has buffered by one take with room for the shim's whole
buffer, so the lines are the bytes the buffer held where the take began,
under the shim's lock. A start under a hold calls it while the hold
stands. A loop of takes that ended at the first short one went on for as
long as a thread that logs refilled the buffer between two takes, with a
growth refused as without, and the environment's stage did not return.
What a writer adds meanwhile reaches the kept log through the take
behind the hold's release, in its order. The taken bytes still grow in
parts, so a refused growth keeps the whole lines ahead of it. The shim
gets no new word.

A port's re-initialization turns its function's bus mastering back on,
and a failed restart is answered with a second stop, which an abort
never reaches. Behind the copy of the re-initialization's log,
`EnaPort::replay` and `llq` (`crates/kestrike/src/native/ena.rs`) ask
the allocator for nothing: `llq` reads the log in one pass and keeps no
list of its lines, and the start's writer takes a last line that ends
with no line feed with the feed in its one copy (`Handoff::write_ended`,
`crates/kestrike/src/native/handoff.rs`). A line whose copy the allocator
refuses is refused and counted, as a line that finds the queue full is.

## The road of a start that goes on, from the environment stage's return to the port's attach

A start whose initialization returned 0 asks the allocator for memory at
each stage it goes on with. A stage that refuses is answered by the
release, which asks the function at its port's stop stage, so only an
allocation that fails ends such a start with nothing asked. The sites
fall into three kinds, and this change builds of them only the reading
above.

- **Set aside ahead of the native initialization:** the lists whose
  bound is known ahead of it. The stages' times of the polling thread's
  stage (`Timed`'s `times`, `crates/kestrike/src/native/hosted/runtime.rs`)
  and the shell's list of completed stages (`Shell::acquired`,
  `crates/kestrike/src/native/hosted/handle.rs`) hold one entry an
  acquisition stage at the most. The registration's list of one address
  a hugepage (`crates/kestrike/src/native/registration.rs`) holds the
  arena's pages, which the arena's stage knows.
- **Made to need no heap:** the reading that shows control, built here,
  and with it the attach's reading of the placements, which is `llq`.
  The three sites that are text lose text where a growth is refused, as
  the native log does: each native log line's copy and the copy of a
  re-initialization's log do so since the entry on the native log's
  memory, that log's replay does so with this change, and the
  lines a start notes for a linked driver that lacks a mark (`unmarked`
  and its two fellows, `KeptLog::note`) are left to be formed in the
  frame and put behind the kept log by a growth that may fail.
- **Stay:** what a start reads of its host and of its devices behind the
  probe, whose answers it goes on with. These are the host's four paths
  (`Host::system`), the registration's reads of the guest IOMMU, of
  VFIO's no-IOMMU setting and of the memory-lock limit, the port's check
  of the instance and the boot with the judged reads that copy the mount
  table, the port's claim of its address and its function's
  descriptors, the client program's count of free hugepages behind the
  environment's stage, which its rule for the start reads, and the owner
  program's attach of its controller. Each asks the standard library or
  a native library for its memory, and none has a bound this crate can
  set aside. The attach's reads judge the host as it stands at the
  attach, so a copy read ahead of the initialization would not stand for
  them.

What a start does where a site that stays is refused: the allocator ends
the process with nothing asked and nothing parked. That is the end the
runtime's own text states for a build whose panics abort. The direct
caller's rule of the bring-up names what bounds it: on a host whose
IOMMU contains the function, the process may end with the function not
shown stopped. On a host with no IOMMU nothing bounds it. The mark of
the boot, which only a release that ran to its end lifts, stays laid
there, so the boot's next start over that directory is refused and names
the reboot; it does not keep the memory the process hands back.

The sites of the first two kinds and the closing of the third are left
to the work `refused-memory-on-the-road-to-the-attach`. One form closes
the third kind whole and is that work's to weigh first: the asking on
the road an abort itself takes, a handler of the abort's signal that
asks the claimed function and holds the process where it is not shown
stopped. It is not decided here. It sets a disposition of the whole
process, which the service that embeds the client owns; its asking has
to be safe inside a signal's handler; and it needs cases of its own.
The case that holds what is decided and built is the reading's,
`a_reading_of_a_port_asks_the_allocator_for_nothing`.

## The soak's two roads

The acceptance step and the bound run (`crates/kestrike/src/soak/acceptance.rs`,
`crates/kestrike/src/soak/bound.rs`) call the environment themselves.
A failed initialization there owes neither an asking nor a park. Both
allow their environment one function, the volume's controller, and no
network function. The native initialization's bus probe maps a function
only for a driver that is registered with the bus by then, and the
controller's driver registers behind that probe; the probe that maps the
controller and turns its bus mastering on runs in the driver's own
enumeration, at the step's attach. The acceptance step's own text states
this for the environment's finish behind a refused registration, and it
holds for a failed initialization the same way: no call of the process
has opened the controller, so no function is in reach of memory.

Their copy of the kept log for their writer thread
(`started_within`, `crates/kestrike/src/soak/bound.rs`) therefore stays
as it is. Where the allocator refuses it, the process ends with no
device in reach, as it ends at any other refused allocation ahead of its
attach. The decision holds while those environments are allowed the
volume's controller alone: a soak road that allowed a network function
would owe the asking a hosted start owes.

## The owners' bring-up and a caught unwind

`bring_up_several` has a `run` of its own
(`crates/kestrike/src/native/bringup/several.rs`). Behind an
environment's stage that refused at or behind its native initialization,
it meets the same two sites as the hosted road, the unpin and the first
push of its release's list, which this change cures for it as well. It
then makes no asking: it returns with its stop not shown and the mark of
the boot kept, to the owner's program, which holds the process by its
own rule. What that hold and the owners' stop of their functions ask of
the allocator is the owner program's road and is left to the work
`refused-memory-on-the-owners-road`.

The polling thread's frame that catches an unwind of the bring-up's call
allocates nothing: it keeps the payload and resumes it behind the
asking. The payload itself and its message are the standard library's
to allocate where a stage panics, so a refusal inside a panic ends the
process there, whatever this crate sets aside.

## Rejected

- The asking moved ahead of the caller's place and of the arena's
  release, as the release of a refused registration asks it at its
  port's stop stage. It would keep the client program's reading, and it
  changes what a refused environment's release reports and where that
  release holds, for every caller and for the lift of a lent mark. The
  reading is one observation that no verdict reads.
- The client program's reading made to need no heap. It opens and lists
  a directory through the bind module's judged readers, whose memory is
  the standard library's.
- A message for the asking's refusal that is tried on the heap, with the
  kind as its fallback. An `io::Error` with a message boxes it with no
  leave of the allocator, so the refusal cannot ask softly.
- A growth that may fail at each push of the release's list. The list's
  bound is the release's own stages, so its room is known ahead and a
  refused push would need an answer of its own.
- A word of the shim that counts the bytes its buffer holds, for the
  take of the held lines. One take with room for the whole buffer needs
  none and is one lock's work.
- An owned copy of the driver's name in the frame of each reading. The
  name is a static string of a driver the product links as a static
  archive, so a reference stands for the process's life; a copy is the
  other form where a driver ever gives a name that is no such string.

## Limits

The cases refuse allocations of the test allocator in a child process,
over the scripted stages, whose own lists get their room ahead of the
scripted initialization; no case runs the native libraries under a
refusal, and what they allocate inside their own calls is theirs. The
hosted cases of the runtime lift their refusal where the stages have
answered the asking; the client program's case keeps it to both parks.
The attempt at the park's line itself, a write to the error stream
through the standard library, is inside that refusal and is the
standard library's. The
road of a live and not ready environment behind an asking that answered
(the teardown watchdog's thread among it) is behind a function shown
stopped. The hardware cell's own copy of the take of held lines
(`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/binding/held_log.rs`)
keeps its loop. The soak's decision rests on the acceptance step's
statement of the pinned install's order of its bus probe and its
driver's registration, which was read there and not in the install's
source.
