# 2027-01-02. A lab owner's page ask gives a refused `open` no answer behind a lost device and behind an ask that ended with no answer while that ask's command or a list read stands

## What the ask does

The page ask of a lab owner (`Ask` of
`crates/kestrike/src/storage/device/spdk/page_reading.rs`) refuses a
request ahead of a page command of its own for five reasons: a deadline
that has passed, a deadline more than five seconds ahead, no clock
reading for the request or for its stamp, a `close` whose run is not the
run the ask keeps, and an earlier ask's page command that has not ended.
It answered each refusal with the one line of the state `unasked`.

A refused `open` now ends with no answer in two states, whichever check
refused it. The step makes no further service call, and the run the ask
keeps stays the run of the last `open` it answered.

- The driver's latest publication is the loss of its device.
- No request was taken since an ask that ended with no answer, and that
  ask's receipt reads open or the driver states a list read outstanding.

Every other refused request is answered `unasked` as before, and so is
each refused `close`. The ask reads both states from the driver's handle
as it stands at the refusal.

The ask forgets the receipt of an ask that ended with no answer only
where it takes a request. It forgot that receipt ahead of the request's
second clock reading, its stamp, so a request that was refused for a
missing stamp ended the look for the request behind it. Such a request
now looks at the earlier receipt again and makes the look's service call
once more.

## Reason

The word `page` prints an `unasked` line at status 0, and a measuring
program starts its span when the `open` returns. The program's contract
for its page command (NO WORK OF THE OPEN LEFT FOR THE SPAN in
`crates/kestrike/benches/end_to_end/program.rs`) reads the one line of a
reading that gave none, at status 0, as a statement that nothing is left
under way. Two histories made that statement untrue.

An ask ends with no answer while its request waits behind a list read
that the volume holds, so the driver has submitted no command for it.
Once the list read is taken, the next `open`'s own look makes the service
call in which the driver submits that command. The earlier receipt reads
open, the `open` was answered `unasked`, and the span began over a page
command that the `open`'s own call had just submitted. An `open` that was
refused by its deadline or by the clock while such a command stood was
answered the same way. So was one refused while the list read behind an
ended command stood, though a later service call, or the teardown of a
driver that is gone, polls that read inside the span.

The driver has published the loss of its device. An `open` that passed
the checks already got no answer there. An `open` that was refused by its
deadline or by the clock was answered `unasked`, and the ask kept its
run, so the run's `close` was taken and answered `lost` for a span that
had no opening reading.

With no answer the word ends with status 1 at two seconds behind the
request's deadline, and the measuring program stops its run ahead of the
span.

## What it costs

A refused `open` in one of the two states costs its caller the word's
whole wait where it had a line at once. The handle's statement of a list
read does not say whose page the read stands behind. While no request was
taken since an ask that ended with no answer, a list read behind a page
of the serving owner's own request therefore withholds the answer of a
refused `open` as well. The ask took the `close` of a run whose `open` it
had refused. It now refuses that `close` as the close of a run that is
not the run kept, unless an `open` of that run is the last one the ask
answered.

## What it leaves

A driver that loses its device at the poll of a list read, with no
request pending, publishes no loss. With no ask silent neither state
holds there, and a refused `open` is answered `unasked` as before: the
ask left nothing of that request behind. The next request that the ask
takes makes the service call in which the driver publishes the loss, and
an `open` ends with no answer there.

The cases run the ask over the scripted driver. No case runs an owner on
a device, and none passes a request from the page exchange through the
helper and the hook to the driver and back.

## What this replaces

Two clauses of the entry of 2026-12-30 in `docs/DECISIONS.md` that opens
"A lab build of the owner's program answers
`kestrike-owner page --config FILE --run NAME --at open|close`". The
entry keeps its text.

- The entry's clause on the state `unasked` opens "`unasked` for a
  deadline that had passed" and ends "and no clock reading for the
  request". It lists the reasons of a refused request, an earlier
  request's page command that has not ended among them. The clause no
  longer holds for an `open` in one of the two states, which gets no
  answer for each of these reasons. It still holds for a `close` in
  every state and for an `open` in every other state.
- The entry says that "the next request is refused as `unasked` while
  that ask's command stands". The clause no longer holds for an `open`:
  the standing command of an ask that ended with no answer is the second
  state, and the `open` gets no answer. It still holds for a `close`.

The rest of that entry stands.
