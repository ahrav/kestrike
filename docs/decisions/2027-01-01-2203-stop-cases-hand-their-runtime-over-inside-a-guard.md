# 2027-01-01. A stop case of the hosted runtime hands its runtime over inside a guard, and a thread of its own asks whether admission is closed

The cases of `crates/kestrike/src/native/hosted/runtime_tests.rs` and of
the files under `runtime_tests/` that give a runtime to a new thread
call `handed`. The cases whose own thread asked in a loop whether a
stop had closed admission call `admission_closed` in that loop's
place. Both stand in `runtime_tests.rs` beside `stop_returned`, open to
the other test files of `native/hosted`. The hook of the uncertain post
still asks by a lend in a loop of its own, on the polling thread, while
its case's wait is bounded.

- `handed` carries what it is given to the new thread inside a
  `ManuallyDrop`: a runtime, alone or with a completion that the thread
  keeps across the stop. Where the system refuses the thread,
  `thread::spawn` drops its closure on the thread that called it and
  then panics. What the closure held is leaked there and not dropped,
  and the spawn's panic fails the case.
- `admission_closed` starts a thread that asks by `Handle::lend` until a
  lend is refused `Stopped`, and the case waits within `PROMPT` for that
  thread's one word. That wait is the bound: the asking thread reads its
  own time only between one completed lend, with the return of its
  loan, and the next, and both wait for the table's lock. A case calls
  it behind the handoff of its runtime.
- A loan or a completion that a case holds across the stop stands in a
  `ManuallyDrop` until the stop has returned, or goes to the stopping
  thread inside the guard.
- The waiters of the case of a stop that stays unproven are made ahead
  of the runtime and are given their handle and ticket by a channel.
- A case that hands over the runtime of a scene whose port refuses its
  stop, and whose thread can fail ahead of that handoff, keeps the
  runtime in a `ManuallyDrop` from its start to the handoff: the case of
  a stop that stays unproven, and the case of the pin behind a
  containment. The case of the uncertain post keeps the word of its post
  as it came and holds it to its expectation behind the handoff, since a
  failed assertion of its transport contains the runtime ahead of it.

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

The handle gains no call. A lend and a submit wait for the table's
lock.
`take` answers `Pending` from its entry's mark with no lock where the
mark names the request ahead of its deadline, waits for the lock for
every other answer, and tells nothing of admission. A call that answers on
admission without the lock would serve the cases alone.

What it costs:

- A refused thread leaks the runtime, and so does a failure ahead of the
  handoff in a case that keeps its runtime in a `ManuallyDrop`. Its
  polling thread turns until the test program ends, and its memory
  stays. No later case meets it: each scripted scene takes a latch of
  its own from `process_latch`, and a start over the simulated link
  takes none.
- A case that fails its bound leaks the loan or the completion that it
  kept in a `ManuallyDrop`, with its entry of that case's table.
- Each observed stop starts one thread more. Where each lend and each
  return of a loan comes back, that thread ends at the bound or at its
  word, and lets its handle go ahead of the word. Where a stalled stop
  holds the lock, the thread stays in its lend or in the return of its
  loan for the life of the test program.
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
