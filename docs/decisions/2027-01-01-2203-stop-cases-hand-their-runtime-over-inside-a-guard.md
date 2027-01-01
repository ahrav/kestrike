# 2027-01-01. A stop case of the hosted runtime hands its runtime over inside a guard, and a thread of its own asks whether admission is closed

The cases of `crates/kestrike/src/native/hosted/runtime_tests.rs` and of
the files under `runtime_tests/` that give a runtime to a new thread
call `handed`, and the cases that wait for a stop's close of admission
call `admission_closed`. Both stand in `runtime_tests.rs` beside
`stop_returned`, open to the other test files of `native/hosted`.

- `handed` carries what it is given to the new thread inside a
  `ManuallyDrop`: a runtime, alone or with a completion that the thread
  keeps across the stop. Where the system refuses the thread,
  `thread::spawn` drops its closure on the thread that called it and
  then panics. What the closure held is leaked there and not dropped,
  and the spawn's panic fails the case.
- `admission_closed` starts a thread that asks by `Handle::lend` until a
  lend is refused `Stopped`, and the case waits within `PROMPT` for that
  thread's one word. A case calls it behind the handoff of its runtime.
- A loan or a completion that a case holds across the stop stands in a
  `ManuallyDrop` until the stop has returned, or goes to the stopping
  thread inside the guard.
- The waiters of the case of a stop that stays unproven are made ahead
  of the runtime and are given their handle and ticket by a channel.

The invariant: a bounded stop case ends inside its bound. The thread of
the case never drops a runtime that it handed over, and between that
handoff and the stop's return it takes the table's lock for neither a
question on admission nor a drop.

Reason: a case failed its bound only where its own thread could reach
the assertion. A runtime dropped on that thread joins a polling thread
that a shut gate holds, or parks under a containment. A lend on that
thread, and the drop of a loan or a completion in its unwind, wait for
the table's lock, which a stop that stalled with the lock held never
gives back. In each of these the case hung until its lane's own limit
cut it, with no case named.

The handle gains no call. `lend`, `take`, `counters`, `contained` and
`closed` all wait for the table's lock, and a call that answers without
it would serve the cases alone.

What it costs:

- A refused thread leaks the runtime. Its polling thread turns until
  the test program ends, and its memory stays. No later case meets
  it: each scripted scene takes a latch of its own from
  `process_latch`, and a start over the simulated link takes none.
- A case that fails its bound leaks the loan or the completion that it
  kept in a `ManuallyDrop`, with its entry of that case's table.
- Each observed stop starts one thread more. That thread gives up at
  the bound and lets its handle go ahead of its word.
- The case of a turn's length in `runtime_tests/peer_turns.rs` asks by
  a lend where it asked by a get, so its question starts no request.

Not shown: no run in which the system itself refused a thread. A
planted handoff that drops its closure and panics stood in for it, and
a planted `close` that keeps the table's guard stood in for the stalled
stop; neither is committed. `words_tests.rs` of the same directory
still hands over three runtimes behind a shut gate and three beside an
open one with a bare `thread::spawn`, and asks three times on its own
thread; those places take these two helpers in a change of their own.

Rejected:

- A call of the handle that tries the table's lock and does not wait.
  It changes `handle.rs` and `lock.rs` for the cases alone, and a try
  that fails tells a case nothing about admission.
- The waiters' threads started where they were, through
  `thread::Builder::spawn`, with each answer kept and asserted behind
  the stop's start. The case would carry a second list and one
  assertion more, and a waiter that never started would be found only
  behind the stop.
