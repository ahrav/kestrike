# 2027-01-01. A stop case of the hosted runtime hands its runtime over inside a guard, and a thread of its own asks whether admission is closed

The cases of `crates/kestrike/src/native/hosted/runtime_tests.rs` and of
the files under `runtime_tests/` that give a runtime to a new thread
call `handed`. The cases whose own thread asked in a loop whether a
stop had closed admission call `admission_closed` in that loop's
place, or `closed_then` where they ask one thing more behind the close.
The three stand in `runtime_tests.rs` beside `stop_returned`, open to
the other test files of `native/hosted`. The hook of the uncertain post
still asks by a lend in a loop of its own, on the polling thread, while
its case's wait is bounded.

- `handed` carries what it is given to the new thread inside a
  `ManuallyDrop`: a runtime, alone or with a loan or a completion that
  the thread keeps across the stop. Where the system refuses the thread,
  `thread::spawn` drops its closure on the thread that called it and
  then panics. What `handed` was given is leaked there and not dropped,
  and the spawn's panic fails the case. Whatever else the closure
  captured drops there, so a value whose drop waits or parks goes over
  as part of what is given.
- `closed_then` starts a thread that asks by `Handle::lend` until a
  lend is refused `Stopped`, tells that, asks the question it was given
  through its own handle, lets that handle go, and tells the answer.
  One deadline stands for both threads: it is read ahead of the asking
  thread's start, `PROMPT` from the call, the asking thread gives up
  where it reads it passed, and the case waits for each of the two
  words for what is left of it. The asking thread reads its own time
  only between one completed lend, with the return of its loan, and the
  next.
  `admission_closed` is `closed_then` with no question. A case calls
  either behind the handoff of its runtime.
- Between the handoff of a runtime and the opening of its gate, the
  thread of a case makes no call that takes the table's lock. The two
  cases that read a request as pending there, the case of a stop with
  requests pending and the case of a dropped runtime, ask through
  `closed_then`: the asking thread takes the ticket's answer, notes
  whether it was `Pending`, drops what it took, and only then answers
  yes or no. The case of a turn's length in
  `runtime_tests/peer_turns.rs` asks one get the same way and opens its
  gate behind that get's refusal `Stopped`.
- A loan or a completion that a case holds across the stop stands in a
  `ManuallyDrop` until the stop has returned, or goes to the stopping
  thread inside the guard. The case of a stop that stays unproven takes
  its loan behind its three submits and ahead of the waiters' tickets
  and gives it to the stopping thread with the runtime. The loan comes
  back with the report through a channel that holds no word: a case
  that has let its end of the channel go, as the control does at its
  expected panic, leaves the loan to the stopping thread, which drops
  it behind the stop's return.
- The waiters of the case of a stop that stays unproven are made ahead
  of the runtime and are given their handle and ticket by a channel. A
  thread of its own looks at their parks, since that look takes the
  table's lock. The case waits for that thread's word up to one
  deadline, read ahead of the thread's start, and with no word it fails
  with the runtime and the loan still in their `ManuallyDrop` and asks
  the table nothing more.
- A case that hands over the runtime of a scene whose port refuses its
  stop, and whose thread can fail ahead of that handoff, keeps the
  runtime in a `ManuallyDrop` from its start to the handoff: the case of
  a stop that stays unproven, and the case of the pin behind a
  containment. The case of the uncertain post keeps the word of its post
  as it came and holds it to its expectation behind the handoff, since a
  failed assertion of its transport contains the runtime ahead of it.
- A wait of the fixtures that a wake can end early, the gate's for the
  polling thread and the holding supervisor's for its asking, reads one
  deadline ahead of its loop and waits each time for what is left of
  it.
- The case of a runtime dropped behind a contained stop reads, behind
  the supervisor's return and the polling thread's end, that the
  dropping thread has not ended and has said no second word.

The invariant: from the handoff of its runtime to the stop's return, a
stalled stop holds no call of the case's own thread. That thread never
drops a runtime that it handed over. Between the handoff and the
opening of its gate it makes no call that takes the table's lock, and
up to the stop's return it drops no loan and no completion. Each wait
it makes there ends at one deadline, `PROMPT` from one reading of the
clock. No bound holds the case as a whole: its length is at most the
sum of its waits.

The invariant reaches no further. Ahead of the handoff a case still
calls the table and starts its runtime on its own thread, and drops a
plain runtime where it fails; behind the stop's return it reads the
table on its own thread. A polling thread that stalls or unwinds ahead
of the handoff, a start that does not return, and a stop that returns
with the table's lock kept can still hold a case there.

Reason: a case failed its bound only where its own thread could reach
the assertion. A runtime dropped on that thread joins a polling thread
that a shut gate holds, or parks under a containment. A lend on that
thread, a take that its entry's mark does not answer, a look at a
waiter's park, and the drop of a loan or a completion, wait for the
table's lock, which a stop or a waiter that kept the lock never gives
back. In each of these the case hung until its lane's own limit cut it,
with no case named.

The handle gains no call. A lend and a submit wait for the table's
lock.
`take` answers `Pending` from its entry's mark with no lock where the
mark names the request ahead of its deadline, waits for the lock for
every other answer, and tells nothing of admission. A call that answers on
admission without the lock would serve the cases alone.

What the case of a stop that stays unproven holds: each waiter is read
as parked ahead of the stop, and each reads `Contained` inside the
bound of the case's read. It does not read what ended a wait. A wait
ends at a signal and at the requests' deadline alike, so a deadline can
end a wait that the containment should have ended: a containment that
signals nobody passes where the case's thread stalled between its
submits and its stop until that deadline fell inside the bound of its
reads. The control's expected words tell an expired get alone, so a
host that stalls the control past its deadline between the submits and
the gate's opening passes it over a containment that wakes.

What it costs:

- A thread the system refuses at a handoff leaves behind what `handed`
  was given, and a failure ahead of the handoff leaves behind the
  runtime of a case that keeps it in a `ManuallyDrop`.
- A case that fails its bound leaks the loan or the completion that it
  kept in a `ManuallyDrop`, with its entry of that case's table.
- Each observed stop starts one thread more, and the look at the parks
  one. Where each lend, each return of a loan and each further question
  comes back, that thread ends at its deadline or at its last word, and
  lets its handle go ahead of that word. Where a stalled stop or a
  waiter holds the lock, the thread stays in its call for the life of
  the test program.
- The case of a turn's length asks by a lend until the close and then
  by one get, so on a runtime whose close holds its questions start no
  request.

Not shown: no run in which the system itself refused a thread. A
planted handoff that drops its closure and panics stood in for it, and
a planted `close` that keeps the table's guard stood in for the stalled
stop. Four further plants stood in for the faults that the asking
threads bound: a stop that lets one lend read its close, then takes the
table's lock again, clears each entry's mark and keeps the lock until
the polling thread ends; a waiter's wait that keeps the table's lock
and never returns; a get that waits for the polling thread's join
before it reads the close; and a park that unwinds behind its hook.
None is committed.

Left as on `main`, for the change that takes `words_tests.rs`:

- `words_tests.rs` of the same directory still hands over three
  runtimes behind a shut gate and three beside an open one with a bare
  `thread::spawn`, and asks three times on its own thread.
- Each of these cases owns its runtime plain while it waits for an
  outcome or asserts one, so a turn that panics under it contains the
  runtime and the case's failed assertion then drops that runtime on
  the case's own thread, where the drop parks:
  `an_invalidate_whose_post_the_device_may_have_taken_reaches_the_owner_once`;
  `an_invalidate_refused_behind_a_frame_set_aside_is_offered_again_and_reaches_the_owner_once`
  and
  `a_send_taken_short_or_not_at_all_and_an_invalidate_failed_at_its_offer_fail_no_poll`,
  through `two_invalidates_meet_a_frame_set_aside`;
  `a_stop_that_closes_admission_inside_a_turn_whose_post_is_uncertain_begins_no_recovery`,
  up to its handoff; and
  `a_get_in_the_last_entry_of_a_table_of_waiting_puts_is_admitted_ahead_of_them`.

Rejected:

- A call of the handle that tries the table's lock and does not wait.
  It changes `handle.rs` and `lock.rs` for the cases alone, and a try
  that fails tells a case nothing about admission.
- The waiters' threads started where they were, through
  `thread::Builder::spawn`, with each answer kept and asserted behind
  the stop's start. The case would carry a second list and one
  assertion more, and a waiter that never started would be found only
  behind the stop.
- The take inside `admission_closed`. Every other caller holds no
  pending ticket, so the shared question would ask each of them for an
  answer it has none to give.
