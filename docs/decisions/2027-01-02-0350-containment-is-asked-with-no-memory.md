# 2027-01-02. A port whose stop is not shown asks for containment before the kernel crate can end the process or unwind past the request for want of memory

**From the entry of a port's stop to the first statement of its
supervisor's `contain`, no step of this crate on that thread asks the
allocator in a way whose being turned down ends the process, and none
panics on an answer of the kernel.** The rule ends at that first
statement. What stands behind it is the supervisor's, and this decision
neither touches it nor says anything new of it. The code of a supervisor
that comes from outside this crate, its two answers at the loss among
it, is not under the rule either.

The rule is stated in `crates/kestrike/src/native/ena.rs` (NOTHING OF
THE PORT'S OWN IS ALLOCATED AHEAD OF THE REQUEST) and held by the cases
of `crates/kestrike/src/native/containment_no_memory_tests.rs`.

Reason: a refused allocation ends a Rust process at once, and so does a
panic whose text gets no memory. The memory of a process that ended goes
to other programs of the host, and a device whose stop is not shown may
still write it. The port's call of `contain` is its attempt to ask for
the answer from outside, or for the park that keeps the memory.

## What is guaranteed, road by road

- **A clear of bus mastering or a driver's stop that fails.** The reason
  reaches the loss unformatted and is written into the line's storage,
  which the port took where it was lent its writer.
- **A reset that is not shown.** The device's own reset and the kernel's
  reset of the function are both tried. Each answers a reset that is not
  shown with a value of fixed size (`Why` of
  `crates/kestrike/src/native/pci.rs`).
- **A wait whose sleep the host refuses.** The pause of the wait for
  Transactions Pending, the pauses of the device's own reset and the
  pause between two reads behind the kernel's reset are one sleep for a
  relative time on the monotonic clock (`slept` of
  `crates/kestrike/src/native/pci.rs`), the call that the standard
  library's sleep makes. It reads no clock. A call that a signal
  interrupts goes on with the rest that the kernel wrote back. Any other
  answer comes back as an error that holds the plain number, or as a
  fixed error where the answer is no error number. A refused sleep ends
  that attempt as not shown: the wait for Transactions Pending ends the
  stop, and a pause of the device's own reset ends that reset, behind
  which the kernel's reset is tried. Where the kernel's reset then
  shows the stop, nobody is asked. The standard library's sleep panics
  on a refused call.
- **A read-back behind the kernel's reset that fails.** It is made
  again, whatever failed in it, a refused wait for Transactions Pending
  among them, and the last read-back's answer stands. No read-back is
  taken for shown without its own read of each register and of the
  pending bit.
- **The environment's record.** The record of an environment's first
  lost address names the storage of the port's claim of that address,
  which the port keeps for the life of the process. It stands ahead of
  the line and the request. An attach makes no copy of the address
  beside the claim's.
- **The supervisor's answers.** What the line states of the supervisor,
  whether it leaves its process and whether it shares it, is asked at
  the loss, where the port writes the line, once each, as on the main
  branch. A start that loses nothing asks neither, and an answer that
  changed behind the attach is the one the line states. What the two
  calls do is the supervisor's: the supervisors of this crate answer
  with no call of the allocator. A port that is lent no writer writes
  no line and no reason and asks neither; a hosted client's port is
  lent none.
- **A stop that panics inside a port's drop.** The stop runs caught on
  either entry into the drop. The drop finishes the port's loss and asks
  in the stop's place, once, and on a thread that does not unwind the
  stop's panic then goes on to the drop's caller.
- **A native log line on the way.** The queue's copy of a line that a
  native library logs on the stopping thread is asked of the allocator
  by a call that hands its answer back (`Handoff::offer_behind` of
  `crates/kestrike/src/native/handoff.rs`). Turned down, it loses that
  one line, which is counted, and changes nothing else. So "asks the
  allocator for nothing" is said of the port's own steps and of nothing
  more.

## What changes for a caller

- In the port's line, a reason that holds a code of the system, the
  clear's or a reset's, names the code by its kind's words and its
  number. On the main branch both named it by the system's text.
- A sleep of the stop that the host refuses ends that attempt as not
  shown. On the main branch it panicked. The stop of the functions that
  a start was allowed, and the look for a pending request in the proof
  of a quiet port, take the same sleep.
- A lost port keeps its claim of its address from its loss on.
- A native log line whose copy gets no memory is lost and counted. On
  the main branch the process ended there.
- The last wait for the native libraries' lines tries the stream's lock
  at each look, where a count of dropped lines stands, and does not
  wait for it. Where another thread holds the lock through the whole
  wait, the wait ends at its bound with the count unwritten. On the
  main branch the wait took the lock with no bound. The gain is a
  process that leaves. The price is one count: a lock that other
  threads hold at each of the wait's looks, which come 200 microseconds
  apart with one more as the bound is found passed, leaves the count
  unwritten, where the main branch's wait would have had the lock at one
  of their turns.

## What this decision does not give

Each of these stands as on the main branch.

- **The owner program's own line and its end.** The line of a port
  under a supervisor that leaves says "this process ends and removes
  nothing more". That end is `kestrike-owner`'s, and it asks the
  allocator for its line: where it gets no memory the process is
  aborted. It still ends and removes nothing, its status can be a
  signal's, and no status is claimed here. The owner's park makes its
  line the same way.
- **The hosted client's wake**, which reads the standard library's
  clock, and whatever a supervisor does behind the first statement of
  its `contain`.
- **The deadline's road.** A stop that passes its deadline is asked for
  on the watchdog's thread, which takes its time from the standard
  library's clock and waits on a condition with a timeout
  (`crates/kestrike/src/native/watchdog.rs`; the recovery's watch
  stands on the same timer). A host that refuses the clock panics
  there. The rule above speaks of the port's stop and not of this road.
- **The last wait for the native libraries' lines, beyond its lock.**
  A refused copy leaves a count on a queue that has room, where the
  main branch's process ended at that copy, so this decision adds one
  way to the stream's lock in that wait (`written` of
  `crates/kestrike/src/native/log.rs`), and for that way the lock is
  tried and not waited for. The wait is the main branch's in everything
  else: its order, its bound, its sleep and its read of the clock.
- **Another cause that ends the process** ahead of the call: a signal,
  another thread's refused allocation, an abort inside a native library.
  The native driver's stop and the access to the device's registers run
  in the native libraries, whose memory this crate does not govern.
- **A start's release that finds a function with no port not shown
  stopped.** It makes its reasons as text and asks no supervisor there.

## Sentences of `docs/DECISIONS.md` against this decision

The search read each entry that names the reset's walk, the queue's
offer and the supervisor's answers. Two sentences are kept word for
word, and one is not kept in one case.

1. The entry of 2026-12-29 that opens "An ENA function that a start put
   to work": "The sequence is `reset_shown`
   (`crates/kestrike/src/native/ena_reset.rs`)." KEPT.
2. The entry of 2026-12-29 that opens "A sequence of nine steps": "The
   reset and its read-back are `reset_shown` of `native/ena_reset.rs`,
   the one walk that a port's stop makes as well". KEPT, by the same
   function.
3. The entry of 2026-12-27 on the kept native log: "the queue's offer
   copies each line it takes on the offering thread (`Handoff::offer`
   in `crates/kestrike/src/native/handoff.rs`)". NOT KEPT, in one case:
   a port's line of a stop that is not shown is made ahead, in storage
   the port took from the queue, and is taken as it stands
   (`Handoff::offer_made`). `Handoff::offer` copies each line it takes,
   as the sentence says. The case
   `native::containment_no_memory_tests::a_driver_s_stop_that_fails_is_followed_by_the_request_with_no_allocation_between`
   shows it.

## Not shown

The cases run over a scripted card, a file-backed command register and
pipes. The refusal is the test allocator's, in a build with debug
assertions; the cases that refuse every allocation of a process run in a
child process of their own. A sleep is refused by a seccomp filter of
the stopping thread, and scripted, as the clock's refusal is, by the
test executable's own definition of the call. The stream's lock is held
by a thread of the case inside a write to a pipe that takes nothing.
One case makes the native
layer log on the stopping thread: the line is the ethdev layer's, for a
port ID that names no port. The ENA driver's own logger runs over a
probed card alone, and no case opens one. The attach itself is run by
no case: the count of the claim's storage is taken over the cases'
builder.

## Rejected

- A wait that reads the clock and polls, as `idle` of
  `crates/kestrike/src/bind/tool.rs` does. A refused read of the clock
  then ends a wait that the main branch's sleep would have made, and a
  stop behind a quiet device is not shown.
- The supervisor's two answers asked ahead of the loss, at the port's
  lending or ahead of its attach, and kept. A start that loses nothing
  then runs the supervisor's code, and a supervisor whose answer changes
  is told by an old one.
- A contract on `Supervisor::leaves` and `Supervisor::shares` that
  forbids them to allocate or to panic. It holds no implementation by
  code.
- A request ahead of the environment's record and the line. A
  supervisor may hold the asking thread for good, and a record or a line
  behind such a call would never be made.
- Storage for the native log's whole queue, made ahead. It would be
  held by each process for good.
