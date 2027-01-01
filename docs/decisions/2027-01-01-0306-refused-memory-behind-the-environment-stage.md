# 2027-01-01. A start that ends behind its bus probe reaches the asking it owes its network function, and its park where the answer is no, with nothing asked of the allocator; what a start that goes on, the soak's two roads and the owners' bring-up do with a refused allocation is decided here

A start's native initialization turns the bus mastering of its network
function on, so from that initialization's return the start ends by a
road that asks the function to show itself stopped, or parks. An
allocation that fails ends the process at once, with no unwind, which is
neither. The entry of the same day on the native log's memory closed the
stretch from that return to the return of the environment's stage. This
entry takes what stands behind it: the roads of a hosted start that
fails, to its asking and from a refused asking to its park, built with
this change, and the roads this change decides and leaves.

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
  (`CallerStage::ahead_of_arena_release`) is not called for a start that
  ends behind an environment's stage that may have probed and that no
  finish followed. The guard is those two facts, read where the release
  has run: the start's refusal is the environment's and
  `EnvError::probed` answers yes for it, and the release ran no
  environment's finish. It is not the entry into the native call. The
  place stands ahead of that start's asking, and the client program reads
  the host's free hugepages there, which lists a directory. **This
  replaces one clause of the entry of 2026-12-26 in `docs/DECISIONS.md`**
  that opens "A `kestrike-client` start reads the host's free hugepages
  once between its view's drop and its arena's release": the start calls
  the place "behind an environment's stage that refused" only where that
  refusal is not one that may have probed with no finish behind it. Row
  by row, what the `end` record of a `kestrike-client` start holds:
  - a refused configuration, ahead of the native call: not probed, so
    the place is called and the record holds `noview=<count>`, as before;
  - a failed initialization (`Init`), and a refusal of the timers or of
    the core behind an initialization that returned 0: probed, with no
    environment's finish among the release's stages, so the place is not
    called and the record holds `view=unasked` where it held
    `noview=<count>`, and the start reads one count fewer;
  - an initialization whose kept log shows no call of a driver
    (`Unprobed`), a refusal that is formed behind the native call's
    return: `probed` answers no for it, so the place is called and the
    record holds `noview=<count>`, as before;
  - an environment that came back live and not ready, whose function
    was shown stopped and then reset through the port that holds it,
    with the reset read back, and whose finish then returned `Ok`: the
    release ran the port's stop and the environment's finish, so the
    place is called, behind the asking's answer, and the record holds
    `noview=<count>`, as before. Where the reset is not shown, as for a
    function that no port of the start holds, where the finish did not
    run, as behind a teardown watchdog that could not be armed, or
    where it returned an error, the release is held and the place gets
    no call.

  `stop` and `check` parse the field with the rest of the record: a
  record that holds both keys, or a count the writer does not write, is
  no record to them. The value of a well-formed reading decides no
  verdict and no exit status, and no runbook or alarm names it.
- The reading that shows a start to control its function
  (`EnaPort::read`, `crates/kestrike/src/native/ena.rs`) forms the
  address's C string in its own frame and holds the driver's name by
  reference to the driver's own static record. It is the one site the
  failing road shares with the road of a start that goes on: an
  environment that came back live and not ready is asked at its port's
  stop stage, and that asking needs the reading.

Three places of the list stand off that road and stay as they are. The
lift of a lent mark (`lifted`) needs the port's stop stage among the
stages of a release that ran to its end. The release of a failed
initialization never holds that stage. The release of an environment
that came back live and not ready does report it, where the function
was shown stopped and its reset was read back: the lift then stands
behind the asking's answer and the reset, on
a function that is stopped, and a hosted start lends no mark. The stop of the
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
and both park. The custody is the same while the process lives: it
stays, with its locks and its memory, and the mark of the boot stands in
the bind directory. A `check` beside the
parked process answers `check:running`. Behind its end it answers
`check:record`, as behind every park that published no record, and
`check:count` where the host's count does not read, which `check`
answers first.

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

**The sentence this replaces.** The entry of 2026-12-27 in
`docs/DECISIONS.md` that opens "A start whose caller claimed its network
function, as a hosted start does, and that its registration, its
caller's attach or its port's attach refuses has that function shown
stopped inside its release, at the stage `PortStop`" holds this
sentence: "A start that parks on these arms keeps its arena mapped and
its registration standing where one was made, and its `end` record names
`PortStop` as held, so a later start in that state directory is refused
until the record is removed: that is wanted, since the stop is
unresolved." **This replaces that sentence**, and the rest of the entry
stands:

A start that parks on these arms keeps its arena mapped and its
registration standing where one was made. It publishes no `end` record:
the attempt at the record asks the allocator on both threads with the
function in reach, and an allocation that fails there ends the process
over a device that can still write the memory the process hands back.
While the process lives, its locks hold a later start off its two
directories. Once it is gone, by a signal or by its unit's own timeouts,
nothing in its state directory does. The mark of the boot holds off a
start over the same mappings' directory, in the same boot alone. A start
over the same state directory with another mappings' directory is
admitted, and so is a start in a later boot, a boot that a kexec began
among them: the admission removes the mark as another boot's, and the
start then runs where its mappings are that boot's and is refused for
mappings the earlier boot wrote. No record names the run and the stage.
The bar on the state
directory is still wanted, since the stop is unresolved, and it is owed:
by a writer of the `end` record that asks the allocator for nothing, in
the bind module's record writer and in the client program's record,
which publishes the record where the start is contained. Until that
writer lands, the operator's rule of
`docs/runbooks/failover/RB-bind-volume.md` stands alone in the bar's
place: nothing is started on a host whose client parked, whatever the
program admits.

The entry of 2026-12-26 that opens "A start of `kestrike-client` refuses
a state directory whose whole `end` record names a held release" made
the admission's rule. Its words on the record as "the one word such a
start leaves that names the run and the stage" hold from here for a
start that came up.

**The loss, against the tree this change started from, and no wider.**
At that tree a failed start left a record that bars only where its
release was held: the record then named the held stage, and the
admission refused its state directory, whichever boot wrote the record.
A start whose initialization failed over a live function left
`held=none`, which bars nothing, and a start that its supervisor
contained left no record. So this change gives up the bar of one kind of
start: one that did not come up, whose release was held and whose
function is not shown stopped. Where the loss falls:

- In the same boot, over another mappings' directory: the harm is real.
  A second start can take memory that the first start's function still
  writes. The record was a partial guard of it, since it barred that
  one state directory and no other.
- Behind a reboot by a platform reset: no harm to memory, since the
  reset ends the device's reach. What is lost is the one word that names
  the run and the stage.
- Behind a reboot by a kexec: the harm can go on. A kexec resets no
  device, the mark reads as another boot's and is removed, and nothing
  in the tree shows the device reset.

The case
`native::hosted_tests::boot_mark::a_start_behind_the_end_of_a_contained_start_s_process_is_held_off_by_the_mark_of_its_mappings_and_its_boot_alone`
holds the three admissions behind the end of a contained start's
process, each in a process of its own that a signal ends. The contained
start is one whose port's attach is refused and whose release is held
at `PortStop`, the stage its record would name: the same
mappings' directory in the same boot is refused by the mark; the same
state directory over another mappings' directory is admitted; the same
directories in a later boot, under an inventory of that boot, are
admitted, with the admission's host and the stages' host showing one
boot ID. A control row holds the later boot under the first boot's
inventory: the mark is removed as stale and the start is refused for
its mappings, with no stage called. Its text calls the two admissions a
known loss. The writer of the record turns them to refusals, and with
them two premises of the case: the state directory then holds the
record behind the first start's end, and the first row is refused by
the record, which the admission reads ahead of the mark.

**What the runbook says from this change on**
(`docs/runbooks/failover/RB-bind-volume.md`, step 3's Deviation, with
its revision raised): which thread attempts each of the two park lines;
that a client which did not come up attempts no `end` record; the two
limits of the mark; that the service manager can end a parked client
with no act of anybody, so a process that is gone shows nothing
contained; that nothing is started on the host, over these directories
or any others, whatever the state directory holds, and that a start the
program admits is no leave to start; that the evidence store keeps, of
each line of a park in the journal, its time, the unit and its kind, and
no other word of the journal, ahead of any reboot; and that a reboot is
asked of the escalation's owner, by a platform reset and no kexec, and
the host takes a hosted client again on that owner's word alone.
`docs/client-host.md` and `docs/agents/hosted-client.md` state the same
limits.

One history stands beside this change and is no part of it: the
exercise program of the C interface
(`crates/kestrike-c/native/c_client.c`) removes the records of its state
directory unread, an `end` record that names a held release among them,
at the tree this change started from and behind it.

The case is
`native::hosted_tests::boot_mark::a_failed_start_over_a_live_function_parks_both_its_threads_with_every_allocation_refused`:
through the program's own admission and its guarded start, the refusal
stands from the environment stage's refusal until both threads have
parked, the polling thread's count of allocation calls is the same at
the function's answer and at its park, and the starter made no request
under the refusal.

## The page hold behind the probe

The page hold (`crates/kestrike/src/native/pin.rs`) is a callback of
this crate that the EAL runs for each page it maps, and its release for
each page it gives up. The EAL maps pages behind the bus probe as well.
This is a reading of the sources at the two pins of
`crates/spdk-sys/native/install.sh`, DPDK `cf36799c473a` and SPDK
`44b23be7c354`; no native library was run for it.

- The timers' initialization, which the environment's stage runs behind
  the native initialization's return, reserves a memzone of 64 timer
  records through the heap (`lib/timer/rte_timer.c` lines 135 to 150).
- The heap maps pages where no free element holds a request
  (`lib/eal/common/malloc_heap.c` lines 688, 534, 496, 393, 293 and
  314, into `eal_memalloc_alloc_seg_bulk` and `alloc_seg` of
  `lib/eal/linux/eal_memalloc.c`, lines 1053 and 531), and the page
  hold's patch has `alloc_seg` call the hold for each page.
- SPDK's environment passes the EAL no memory size unless its options
  give one (`lib/env_dpdk/init.c` lines 25, 105, 298 and 299), and this
  crate's stage gives none, so nothing is mapped ahead for that request.
- A failed contiguity check rolls the pages back through `free_seg`
  (`malloc_heap.c` lines 325, 280 and 288; `eal_memalloc.c` line 777):
  the release. What becomes of the timers' memzone and of its pages
  behind the end of the library's environment is not shown here.

So a hold or a release can run with the function in reach, inside the
environment's stage. The release asked the allocator for nothing since
the table's unpin was cured, above. The hold inserted each piece into a
map, whose nodes it asked for by a request that cannot fail. The table
now keeps its pieces in a list ordered by their bases, made with its
room where the table is made, ahead of the initialization. The room is
the table's own count of slots, 16,384: a piece holds one slot, so the
list never holds more pieces than that, and a hold that would pass it
is refused as a full table is refused today, with `ENOSPC`, and grows
nothing. The case is
`native::env::init_tests::a_page_the_timers_initialization_maps_is_held_with_every_allocation_refused`.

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
the allocator for nothing: `llq` reads the log in one walk of its lines,
in which it looks for a descriptor fallback as well, and keeps no list
of them, and the start's writer takes a last line that ends with no line
feed with the feed in its one copy (`Handoff::write_ended`,
`crates/kestrike/src/native/handoff.rs`). A line whose copy the allocator
refuses is refused and counted, as a line that finds the queue full is.

Where that second stop's clear of the bus mastering itself fails, the
function stays in reach and the port asks its supervisor to contain,
which can hold the thread for good. Between the failed clear and that
request the port forms the line of the stop that is not shown in a
frame of the bound of each writer a start lends, and asks the allocator
for the writer's one copy alone, which may be refused. An error of the
operating system reads in that line as its kind's words and its code,
`input/output error (os error 5)`, where it read the operating system's
own text with the same code: the standard library forms that text as an
owned string. The environment's record of the lost port copies the
port's address by a growth that may fail, and names the port by a fixed
text where it is refused; each later start of a port is blocked either
way. That text then stands where the port's address stands, in what
`Registrations::lost_port` returns and in `PortError::LostPort`.

The line of a stop that is not shown quotes the driver's words behind
`the probe:`. Where the initialization's log is the one line of a lost
log, those words read that they are not known because the log's copy
was refused its memory, where they read "it wrote no line": a lost copy
is no silence of the driver.

A port's read takes the name of the driver that serves it where the
info call that filled the port's record has returned, and nowhere else:
the conversion of a raw record's name into a reference for the
process's life is an unsafe function whose text states what its record
has to be, so safe code cannot make such a reference from a record of
its own.

## A port whose stop is not shown, and the observer's word of a release

Three further places stood between a function in reach and a
containment or a park. The first two are cured by one form: what is
said there is formed where it is written, and what is kept is kept by a
request that may fail. The third is moved behind the port's stop.

- **The line of a port whose clear failed**
  (`crates/kestrike/src/native/ena.rs`). A failed restart clears its
  function's bus mastering a second time, and where that clear fails
  the port is lost and asks its supervisor to contain. The line of that
  stop was an owned text, and the lost port's address a copy that could
  not fail. The line is now formed in the frame that offers it to the
  start's writer, and the address's copy is a growth that may fail:
  where it is refused, the environment names the lost port by fixed
  words, "a port whose address the allocator gave no room for", which
  are no address. An error of the operating system reads in that line
  as its kind's words and its code, `input/output error (os error 5)`,
  since the standard library's own text of such an error is an owned
  string.
- **The refusals of a port's two resets**
  (`crates/kestrike/src/native/ena_reset.rs`, `pci.rs`). A port's stop
  resets its function behind the clear, through the device's registers
  and then through the kernel, and a reset can leave the command
  register other than the clear left it. Each refusal is now the facts
  it names and no text. The callers that return an owned text, the
  storage side's proof of a quiet device and the stop of the allowed
  functions, form it from the same facts and keep their words. No rule
  of what a reset or a clear proves changed.
- **The observer's word of a release** (`bringup.rs`,
  `hosted/runtime.rs`). Behind a refused attach the release's first
  stage is the caller's own stop, ahead of the port's stop stage, and
  the hosted runtime told its observer there that the release begins.
  The client program's observer reads its second count of the host's
  free hugepages at that word: directory names, a map's inserts and a
  copy. The caller's stage is now told that the port's stop stage ran
  (`CallerStage::port_stopped`), and for a start that did not come up
  the runtime gives its observer the word there. Such a start reads its
  second count behind its port's stop, and none where that stop is not
  shown. A start that came up is told where it was.

The cases are
`native::ena_reset_log_tests::a_failed_restart_whose_second_clear_fails_asks_its_containment_with_every_allocation_refused`,
`native::ena_reset_log_tests::a_stop_whose_reset_leaves_the_function_in_reach_asks_its_containment_with_every_allocation_refused`
and
`native::hosted_tests::boot_mark::a_refused_attach_over_a_live_function_parks_both_its_threads_with_every_allocation_refused`.

## The road of a start that goes on, from the environment stage's return to the port's attach

A start whose initialization returned 0 asks the allocator for memory at
each stage it goes on with. A stage that refuses is answered by the
release, which asks the function at its port's stop stage, so only an
allocation that fails ends such a start with nothing asked. The sites
fall into three kinds, and this change builds of them only the reading
above.

- **Set aside ahead of the native initialization:** what has a bound
  that is known ahead of it. The stages' times of the polling thread's
  stage (`Timed`'s `times`, `crates/kestrike/src/native/hosted/runtime.rs`)
  and the shell's list of completed stages (`Shell::acquired`,
  `crates/kestrike/src/native/hosted/handle.rs`) hold one entry an
  acquisition stage at the most. The registration's list of one address
  a hugepage (`crates/kestrike/src/native/registration.rs`) holds the
  arena's pages, which the arena's stage knows. Three pieces of fixed
  size belong here as well. The registration's readiness is one shared
  flag (`Readiness`, the same file), made behind the registration's
  native step by an allocation that cannot fail, so a refusal there ends
  the process behind the registration and returns no
  `RegistrationError`. The port's reset flag
  (`crates/kestrike/src/native/ena.rs`) is one flag a port, leaked at
  its attach. And the host's four roots (`Host::system`,
  `crates/kestrike/src/bind/host.rs`) are four literals, whose path
  storage is fixed; the reads made through them are fresh reads and
  stay, below.
- **Made to need no heap:** the reading that shows control, built here,
  and with it the attach's reading of the placements, which is `llq`.
  The three sites that are text lose text where a growth is refused, as
  the native log does: each native log line's copy and the copy of a
  re-initialization's log do so since the entry on the native log's
  memory, that log's replay does so with this change, and the
  lines a start notes for a linked driver that lacks a mark (`unmarked`
  and its two fellows, `KeptLog::note`) are left to be formed in the
  frame and put behind the kept log by a growth that may fail. A lost
  capture costs more than its text where the capture is the evidence of
  the port's placement: an initialization or a re-initialization that
  returned 0 and whose log is the one line of a lost log states no
  placement, so the attach refuses the port for its placement, and a
  restart ends with `ENOTSUP` and the second stop. Each fails closed;
  neither goes on with a placement it could not read.
- **Stay:** what a start reads of its host and of its devices behind the
  probe, whose answers it goes on with. These are the reads through the
  host's roots, the registration's reads of the guest IOMMU, of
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
then makes no asking: it returns with its stop not shown to the owner's
program, which keeps custody in one of two ways, and neither way is
both a live process and a mark. On a host whose IOMMU contains the
function (`Ground::Iommu`, `crates/kestrike/src/host/several_start.rs`)
no mark of the boot was laid, and a run that holds no hugepage files
parks: the process is the custody (`Unproven::Parks`,
`crates/kestrike-aws/src/bin/kestrike-owner/run/hold.rs`). On a host
with no IOMMU (`Ground::Files`) the mark was laid and the owners hold
named hugepage files: the program writes its line and ends
(`Unproven::Ends`, which calls `leave`), and the files and the mark are
the custody. A failed initialization that probed, on held files, so ends
the process with its files and its mark kept; the mark and the files
there show no live process. What the park, the leave and the owners'
stop of their functions ask of the allocator is the owner program's
road and is left to the work `refused-memory-on-the-owners-road`.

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
- An `end` record on the road from a refused asking to the park, by the
  record's present writer with its allocations made ahead or made to
  fail softly. The writer is the bind module's, which forms its staging
  name and its errors on the heap, and the client's record is a list of
  owned strings: both change whole for it, in a work of their own.
- An `end` record that names the held stop, published ahead of the
  probe, where an allocation that fails harms nothing, and replaced at
  the start's word that it is ready or at an orderly end. It would keep
  the bar on the state directory with nothing asked of the allocator on
  the road to the park. It would also bar that directory behind every
  kill and every timeout of a start ahead of that word, across a
  reboot, until a person removes the record, and it needs a form of the
  record that every reader of the state directory meets during a start.
- The park's line formed in a frame with the refused stage and the held
  stage behind the text of a function in reach. It would keep the two
  facts the record held, and it changes a line that the bind runbook
  quotes word for word in two passages.

## Limits

The cases refuse allocations of the test allocator in a child process,
over the scripted stages, whose own lists get their room ahead of the
scripted initialization; no case runs the native libraries under a
refusal, and what they allocate inside their own calls is theirs. The
hosted cases of the runtime lift their refusal where the stages have
answered the asking, and the case of a live and not ready environment
whose function no port holds where its thread enters its containment,
behind the reset that the release asks; the client program's case keeps
it to both parks.
The attempt at the park's line itself, a write to the error stream
through the standard library, is inside that refusal and is the
standard library's. The
road of a live and not ready environment behind an asking that answered
and a reset that was read back
(the teardown watchdog's thread among it) is behind a function shown
stopped. The hardware cell's own copy of the take of held lines
(`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/binding/held_log.rs`)
keeps its loop. The soak's decision rests on the acceptance step's
statement of the pinned install's order of its bus probe and its
driver's registration, which was read there and not in the install's
source.
