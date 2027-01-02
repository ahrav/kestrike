# 2027-01-02. A port whose stop is not shown asks for containment before the kernel crate can end the process for want of memory

Where a network function's stop is not shown, the program's answer to
that goes out before a step of the kernel crate ends the process for
want of memory. The answer is the request to the controller where the
program sends one, under the controller supervisor. Where it sends
none, under a parking supervisor, the answer is its line and its park.

The invariant: NOTHING OF THE PORT'S OWN IS ALLOCATED AHEAD OF THE
REQUEST, which `crates/kestrike/src/native/ena.rs` states and the cases
of `crates/kestrike/src/native/containment_no_memory_tests.rs` hold.

Reason: an allocation that is refused ends a Rust process at once. The
memory of a process that ended goes to other programs of the host, and
a device whose stop is not shown may still write it. The process must
stay, with its memory held, until the host or the device is contained
from outside, and the request or the line is what tells the outside.

## What is guaranteed

From the entry of a port's stop to the first statement of its
supervisor's `contain`, the kernel crate's steps on the stopping thread
ask the process's allocator for nothing and call nothing else of the
supervisor. That holds on each road to the port's loss.

- **A clear of bus mastering or a driver's stop that fails.** The reason
  reaches the loss unformatted and is written into the line's storage,
  which the port made where it was lent its writer.
- **A reset that is not shown.** The device's own reset and the kernel's
  reset of the function are both tried. Each answers a reset that is not
  shown with a value of fixed size (`Why` of
  `crates/kestrike/src/native/pci.rs`), which is written out into the
  line's storage alone. So the kernel's reset is reached, and can show
  the stop, where the process can get no memory.
- **The environment's record.** The record of an environment's first
  lost address takes over a copy of the address that the port made where
  it took its claim. It stands ahead of the line and the request, as
  before.
- **The supervisor's answers.** What the line states of the supervisor,
  whether it leaves its process and whether it shares it, is asked where
  the port is made and read from the port at its loss. A port whose loss
  ends in a panic ahead of its request is asked for by its drop.
- **A native log line on the way.** A line that a native library logs
  reaches the stream's hook on the thread that logs it, the stopping
  thread among them. The queue's copy of a line is asked of the allocator
  by a call that can fail. A line that gets no memory is dropped and
  counted, as a line that finds the queue full is, and the count of
  dropped lines is written into a room of the hook's own frame. The same
  holds for every writer of a `Handoff`: a write whose copy gets no
  memory answers `OutOfMemory` and counts its line as refused.
- **The owner program's line.** The parking supervisor of
  `kestrike-owner` writes its line from an array of its frame. The line
  keeps its custody tag, its instruction and its line feed whatever the
  length of its reason, which is cut at a character's boundary
  (`last_line` of `crates/kestrike/src/native/last_line.rs`).

## What it costs

- A port holds a copy of its address from its attach on, and asks its
  supervisor's two answers once, at its making. A supervisor's answer on
  leaving or sharing is therefore one answer for the supervisor's life.
- In the port's line, a reset's reason that holds a code of the system
  names the code by its kind's words and its number, where it named it
  by the system's text. The clear's reason already did.
- A line whose copy gets no memory is lost and counted. Before, the
  process ended there.
- The owner's line cuts a long reason to keep its instruction. Before,
  it cut the line's end.

## What stays outside

- **Another cause that ends the process** ahead of the request: a
  signal, another thread's refused allocation, an abort inside a native
  library.
- **A native heap.** The native driver's stop and the access to the
  device's registers run in the native libraries, whose memory this
  crate does not govern.
- **A pipe that takes no byte.** The request is out once the
  controller's channel has taken it, and `contain` holds the asking
  thread until then. The line of the unshown stop is offered to its
  writer's queue and is written where the writer's stream takes it.
- **The owner's ending road.** A run of `kestrike-owner` that ends in
  the place of a park still starts a thread for its line, and a refused
  allocation there ends the process by an abort in the place of its
  status.
- **What `contain` asks of the allocator**, which is its supervisor's
  rule. The controller supervisor states its own: NOTHING IS ALLOCATED
  IN A CONTAINMENT.
- **A start's release that finds a function with no port not shown
  stopped.** It makes its reasons as text and asks no supervisor there.

## Not shown

The cases run over a scripted card, a file-backed command register and
pipes. The refusal is the test allocator's, in a child process of each
case. One case makes the native layer log on the stopping thread: the
line is the ethdev layer's, for a port ID that names no port. The ENA
driver's own logger runs over a probed card alone, and no case opens
one. No owner was started on a device for this decision, and the owner
program was not built: it builds in the lab alone, and its line's cases
run in the kernel crate over the function the owner calls.

## Rejected

- A contract on `Supervisor::leaves` and `Supervisor::shares` that
  forbids them to allocate or to panic. It holds no implementation by
  code, and the port needs each answer once.
- A request ahead of the environment's record and the line. A
  supervisor may hold the asking thread for good, and a record or a line
  behind such a call would never be made.
