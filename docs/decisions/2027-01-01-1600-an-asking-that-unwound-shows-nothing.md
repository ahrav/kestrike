# 2027-01-01. A hosted start whose release's stop or reset of its claimed function unwinds is held as one whose reset is not shown

The stages' custody of a claimed network function (`Custody` in
`crates/kestrike/src/native/bringup.rs`) keeps a word on an asking of its
own that began and gave no answer. `Custody::stop` and `Custody::reset`
each set the word ahead of their first step and clear it behind their
answer, `Ok` or an error, so it stands only behind one that unwound.
While it stands, `Custody::stop` fails with nothing read and nothing
written.

A release asks both at one place, the stage `PortStop` of a start whose
caller claimed its network function and that is refused with no port
attached (`Start::stop_allowed`). An unwind out of either leaves the
bring-up's call with no release shown. The hosted start's polling thread
catches it with its payload kept and asks its stages' stop, as the entry
of 2026-12-31 on a polling thread that unwinds states. That stop now
shows nothing, so `in_reach` of
`crates/kestrike/src/native/hosted/runtime.rs` answers that the function
is in reach, and the start is held as one whose release is held at
`PortStop`:

- With no starter that pays the hold, the thread tells the containment
  and parks. `start` returns `StartError::Contained`, and the payload
  stays with the parked thread.
- With a starter that pays the hold, as the client program is, the
  thread arms that hold and then resumes the unwind's own payload on the
  starter, which parks where its half of the hold drops. No `end` record
  is attempted.

`in_reach`, the polling thread's catch and the bring-up's stage read as
before, and the asks that a start's caller makes stay the claim's stop
alone.

The invariant: no memory that a device can still write is given back. A
start whose release asked its claimed function's stop or reset at
`PortStop` returns, or resumes an unwind with no hold armed, only behind
that reset read back.

Reason: the release's stop clears the function's bus mastering ahead of
its reset. Where the reset then unwound partway, the polling thread's own
asking read bus mastering off with no request pending, took that for the
function's stop and resumed the panic with no hold armed. A clear that
reads back is no evidence of a reset; the entry of 2027-01-01 on the
reset of a refused start gives the reason. A stop that unwound at that
stage made no reset at all, and the thread's second asking could read
the same two registers clear.

It replaces one clause of the entry of 2026-12-31 that opens "A hosted
client's polling thread that unwinds takes the asking a refused start
takes": the thread asks "where the unwind came out of the release's own
asking". The thread still asks there, and that asking now shows nothing.

What it costs: a start whose release's stop unwound once, and whose
function would have read stopped at a second asking, now ends held, and
the host then wants a reboot by a platform reset, as for every start
held at `PortStop`. The words of the park's notice are unchanged.

Not held by this decision: the word is the custody's, and only an asking
of its own sets it. An unwind of a hosted start behind the environment's
probe and outside that asking is asked the claim's stop alone, as
before, and no reset: in the registration's stage, the caller's attach
and the port's attach, which hold no port; in the stages between the
port's attach and the port's start, whose attached port took no receive
pool and stops nothing where it drops; and in the release's stop of such
a port, whose own reset the drop does not ask again.

Not shown: the cases run over scripted stages, a file-backed command
register and a scripted card. No start was run on a device for this
decision, and no run has shown a stop or a reset of a device that
unwinds.

Rejected:

- A catch around the reset inside the bring-up's stage, which turns the
  unwind into a release held at `PortStop`. It drops the payload of the
  unwind, and the entry of 2026-12-31 keeps a bring-up's payload for the
  start's caller.
- The reset asked by the polling thread behind its stop wherever a start
  unwound. It would hold the unwinds named above as well. It would also
  ask a second reset behind each port whose own drop reset it, hold
  every unwind at which no port of the environment holds the function,
  one between the arena's stage and the environment's and one behind the
  environment's finish among them, and set aside the sentence of the
  entry of 2027-01-01 that the caller's asks stay the claim's stop alone.
