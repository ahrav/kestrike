# 2027-01-02. A port whose stop is not shown asks for containment before the kernel crate can end the process or unwind past the request for want of memory

**A port whose stop is not shown asks for containment before this crate
can end the process or unwind past the request for want of memory.**
From the entry of the port's stop to the first statement of its
supervisor's `contain`, no step of this crate on that thread asks the
allocator in a way whose being turned down ends the process, and no step
panics on an answer of the kernel.

The rule is stated in `crates/kestrike/src/native/ena.rs` (NOTHING OF
THE PORT'S OWN IS ALLOCATED AHEAD OF THE REQUEST) and held by the cases
of `crates/kestrike/src/native/containment_no_memory_tests.rs`.

Reason: a refused allocation ends a Rust process at once, and so does a
panic whose text gets no memory. The memory of a process that ended goes
to other programs of the host, and a device whose stop is not shown may
still write it. The call of the supervisor is what brings the answer
from outside, or the park that keeps the memory.

Three things are kept apart in this file and in the sources. The port's
call of `contain` is an attempt to ask. A request is out once the
controller's channel has taken it. A park is a thread that stays. The
rule ends at the attempt: what follows it is the supervisor's.

## One step on the road does ask

The queue's copy of a line that a native library logs on the stopping
thread is asked of the allocator, by a call that hands its answer back
(`Handoff::offer_behind`). It stays. Turned down, it loses that one
line, which is counted, and changes nothing else. Storage for the whole
queue, made ahead, would be held by each process for good.

So "asks the allocator for nothing" is said of the port's own steps and
of nothing more.

## What is guaranteed, road by road

- **A clear of bus mastering or a driver's stop that fails.** The reason
  reaches the loss unformatted and is written into the line's storage,
  which the port took where it was lent its writer.
- **A reset that is not shown.** The device's own reset and the kernel's
  reset of the function are both tried. Each answers a reset that is not
  shown with a value of fixed size (`Why` of
  `crates/kestrike/src/native/pci.rs`).
- **A wait that the host turns down.** The pause of the wait for
  Transactions Pending, the pauses of the device's own reset and the
  pause between two reads behind the kernel's reset are `idle` of
  `crates/kestrike/src/bind/tool.rs`, which waits in `poll(2)` and hands
  the answer of that call back. A wait that is turned down ends that
  attempt as not shown, with the system's error as its reason, and the
  kernel's reset is still tried behind a first reset whose wait was
  turned down. Where the kernel's reset then shows the stop, nobody is
  asked. The standard library's sleep panics there.
- **The clock of a wait.** `idle` reads the monotonic clock by
  `clock_gettime` and hands the call's error back, as a value of fixed
  size that carries the system's number. A read that is refused is no
  time that passed and no stop that is shown: the wait ends there as a
  wait whose `poll` was turned down ends. The standard library's clock
  panics on that answer.
- **The environment's record.** The record of an environment's first
  lost address names the storage of the port's claim of that address,
  which the port keeps for the life of the process. It stands ahead of
  the line and the request. An attach makes no copy of the address
  beside the claim's.
- **The supervisor's answers.** What the line states of the supervisor,
  whether it leaves its process and whether it shares it, is asked where
  the port is lent the writer of its line, once each, and read from the
  port at its loss. A port that is lent no writer asks neither and
  writes no line and no reason. A hosted client's port is lent none.
- **A stop that panics inside a port's drop.** The stop runs caught on
  either entry into the drop. The drop finishes the loss or makes the
  request that is owed, and the address stays claimed. On a thread that
  does not unwind the stop's panic then goes on with its own payload, a
  panic of the supervisor's `contain` among them.
- **A native log line on the way.** See above: dropped and counted where
  its copy gets no memory. The same holds for every writer of a
  `Handoff`: a write whose copy gets no memory answers `OutOfMemory` and
  counts its line as refused.

## The owner program

`kestrike-owner` sends no request. Its supervisor's answer to a stop
that is not shown is a line and then a park, or, for an owner whose
devices' memory stands in named files, a line and the process's own end.

- **The park.** The line is made in an array of the supervisor's frame
  and keeps its custody tag, its instruction and its line feed whatever
  the length of its reason (`last_line` of
  `crates/kestrike/src/native/last_line.rs`).
- **The end in the place of a park.** The end comes with the status
  that was chosen, also where the process gets no memory. The line is
  made by `last_line` in a room that the run took ahead of its devices,
  and the queue in front of standard error takes the room as it stands.
  The end's waits are bounded, and their pauses hand their error back.
  Then the
  process leaves with its status. The last words can be lost, and the
  status stands: where the queue is full, where the handoff has ended,
  where the room could not be had, and where the host turns a wait down.
- **What becomes of the memory** where an owner with named files ends in
  the place of a park: that end removes nothing more. Its line states
  neither the files nor the mark: the next start proves the devices
  quiet or asks for a reboot of the host where it finds the mark of
  this boot, and goes on where it finds none.
- **The end of a store cycle.** An end with status 9 holds "no start
  follows until an operator has made the reset" in the part of its line
  that no cut reaches, once, ahead of what the next start does: the
  supervisor starts no child behind that status, so the reset comes
  first. The reason ahead of it names the cycle's end and leaves the
  sentence to that part. One constant holds the sentence for the end of
  one owner and of several (`RESET` of
  `crates/kestrike/src/host/range_process.rs`).
- **One line.** A line break inside a reason is written as a space.

## Open faults of the owner program

Three places of `kestrike-owner` make a reason through the allocator
ahead of the process's answer. They stand on the main branch as they
stand here. This decision leaves them as they are, and none of them is
an allowed end.

- `crates/kestrike-aws/src/bin/kestrike-owner/run/ranges.rs`, the hold
  of an owners' loop that did not start, formats the refusal into its
  reason. It stands ahead of every port's stop.
- `crates/kestrike-aws/src/bin/kestrike-owner/run/tenure.rs`, the hold
  behind a drive's halt that was not shown, takes a reason that
  `Stage::halt` of `run/stage.rs` wrote out. It stands ahead of the
  port's stop as well.
- `closed` of `run/ranges.rs` ends several owners behind a release that
  left a device in reach. The port asked its supervisor, which for
  several owners counts and comes back; the process's answer is the
  hold, and `Finished::of` of `crates/kestrike/src/host/range_process.rs`
  makes a line between the two.

A process that ends at one of the first two for want of memory ends as
a killed owner ends, with a device that nobody has told to stop. On a
host that may run without an IOMMU the mark of the boot was laid ahead
of the device's work and stays (`crates/kestrike/src/bind/mark_guard.rs`,
`crates/kestrike/src/host/several_start.rs`), the device's memory stands
in named files that keep their pages
(`crates/kestrike/src/bind/held_memory.rs`), and the next start proves
the volume's controller and each recorded network function quiet or
refuses with its mark kept
(`crates/kestrike/src/storage/device/spdk/marked_start.rs`).

## What changes for a caller

- In the port's line, a reason that holds a code of the system, the
  clear's or a reset's, names the code by its kind's words and its
  number. On the main branch both named it by the system's text.
- A wait of the stop that the host turns down, or whose read of the
  clock is refused, ends that attempt as not shown: the wait for the
  function's pending request ends the stop so, and a wait of the
  device's own reset ends that reset, behind which the kernel's reset is
  tried. Where the kernel's reset shows the stop, nobody is asked. On
  the main branch the wait panicked.
- The line of several owners' end with status 9 holds the reset's
  sentence behind its reason and ahead of its instruction, where the
  reason held it, and a reason of any length leaves it whole.
- A supervisor's answers on leaving and sharing are asked where the port
  is lent its writer, and never for a port with none. An implementor
  keeps one answer for the supervisor's life: where an answer changes
  behind the asking, the line states its act by the earlier one and can
  tell an operator a wrong act.
- A lost port keeps its claim of its address from its loss on.
- A line whose copy gets no memory is lost and counted. On the main
  branch the process ended there.
- The owner's line, in the park and in the end, cuts a long reason at a
  character's boundary to keep its instruction. On the main branch the
  line was written whole at any length, through the allocator.
- The owner's line of an end goes out through the run's own queue,
  behind the run's earlier lines. On the main branch a thread of its own
  wrote it to standard error.

## What stays outside

- **Another cause that ends the process** ahead of the call: a signal,
  another thread's refused allocation, an abort inside a native library.
- **A native heap.** The native driver's stop and the access to the
  device's registers run in the native libraries, whose memory this
  crate does not govern.
- **What `contain` does.** What it asks of the allocator, and whether a
  request goes out, is its supervisor's rule. The controller supervisor
  states its own: NOTHING IS ALLOCATED IN A CONTAINMENT. A channel that
  takes no byte holds the asking thread.
- **The clock of the two drains.** The wait of an owner's end for its
  handoff (`Drained::within` of `crates/kestrike/src/native/handoff.rs`)
  and the wait for the native libraries' last lines (`written` of
  `crates/kestrike/src/native/log.rs`) read the time they began through
  the standard library, which panics where `clock_gettime` answers an
  error. Their pauses are `idle`'s. Neither wait stands between a
  port's stop and its request.
- **A start's release that finds a function with no port not shown
  stopped.** It makes its reasons as text and asks no supervisor there.

## Sentences of `docs/DECISIONS.md` against this decision

The search read each entry that names the reset's walk, the queue's
offer, the supervisor's answers and the owner's end. It found three
sentences that the first form of this decision did not keep word for
word. Two are kept again, and one is not kept.

1. The entry of 2026-12-29 that opens "An ENA function that a start put
   to work": "The sequence is `reset_shown`
   (`crates/kestrike/src/native/ena_reset.rs`)." KEPT. The walk bears
   that name at that place again and the port's stop calls it; the case
   `native::ena_reset::tests::a_reset_seen_on_and_off_with_its_queue_addresses_gone_is_shown`
   walks it.
2. The entry of 2026-12-29 that opens "A sequence of nine steps": "The
   reset and its read-back are `reset_shown` of `native/ena_reset.rs`,
   the one walk that a port's stop makes as well (the entry of this date
   that opens "An ENA function that a start put to work"); this sequence
   puts the open of a killed owner's function ahead of it and the closes
   behind it, and reads each refusal of the walk at a step of its own."
   KEPT, by the same function.
3. The entry of 2026-12-27 on the kept native log: "Reason: the path
   from the request to contain to the park allocates nothing, since a
   refused allocation ends the process the park keeps, and the queue's
   offer copies each line it takes on the offering thread
   (`Handoff::offer` in `crates/kestrike/src/native/handoff.rs`); the
   write of the kept log is cut at the bound of the start's last lines,
   and the queue's one wait ends no write, so the lines it took would
   follow the park's notice for as long as the log lasts; and with no
   destination the queue's echo writes on standard error with no bound."
   NOT KEPT, in one case: a line that its writer made ahead, in storage
   it took from the queue, is taken as it stands and is not copied
   (`Handoff::offer_made`, `Drained::offer_made`). A port's line of a
   stop that is not shown and an owner's last line are such lines.
   `Handoff::offer` copies each line it takes, as the sentence says. The
   case
   `native::containment_no_memory_tests::a_driver_s_stop_that_fails_is_followed_by_the_request_with_no_allocation_between`
   shows it: the line is written whole and the stopping thread's count
   of allocator calls does not move.

## Not shown

The cases run over a scripted card, a file-backed command register and
pipes. The refusal is the test allocator's; the cases that refuse every
allocation of a process run in a child process of their own. A wait is
turned down by a seccomp filter of the stopping thread. One case makes
the native layer log on the stopping thread: the line is the ethdev
layer's, for a port ID that names no port. The ENA driver's own logger
runs over a probed card alone, and no case opens one.

No owner was started on a device for this decision. The owner program
builds under the lab's attribute alone: its file `run/hold.rs` was read
by the compiler and by clippy as a copy with stand-ins, its own cases
run in the lab lane, and the cases of its line and of its end run in the
kernel crate over the functions it calls.

## Rejected

- A contract on `Supervisor::leaves` and `Supervisor::shares` that
  forbids them to allocate or to panic. It holds no implementation by
  code, and the port needs each answer once.
- A request ahead of the environment's record and the line. A
  supervisor may hold the asking thread for good, and a record or a line
  behind such a call would never be made.
- Storage for the native log's whole queue, made ahead. See above.
- A second wait beside `idle`. `idle` is the bind module's, and one
  wait serves both.
