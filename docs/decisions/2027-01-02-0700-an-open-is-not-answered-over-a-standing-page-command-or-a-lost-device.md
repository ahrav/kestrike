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
missing stamp ended the look for the request behind it. The next request
that passes the checks ahead of the look now looks at the earlier
receipt again, by one service call. A request that is refused ahead of
the look, as one whose deadline has passed, makes no call.

In this file "no answer" means that the ask gave none. An answer is
three events: the ask gives it, the owner's helper writes it into the
page exchange, and the word receives it. The ask keeps the run of an
`open` where it gives the answer, and nothing confirms the other two to
it. A word can therefore end with status 1 behind an `open` whose run
the ask keeps: the helper's write failed, the answer was written behind
the word's last look, or the word's clock ended its wait. A later
`close` of that run is then taken.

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
command that the `open`'s own call had just submitted for the ask. An
`open` that was refused by its deadline or by the clock while such a
command stood was answered the same way. So was one refused while the
list read behind an ended command stood, though a later service call, or
the teardown of a driver that is gone, polls that read inside the span.

The driver has published the loss of its device. An `open` that passed
the checks already got no answer there. An `open` that was refused by its
deadline or by the clock was answered `unasked`, and the ask kept its
run, so the run's `close` was taken and answered `lost` for a span that
had no opening reading.

With no answer the word ends with status 1, and the measuring program
stops its run ahead of the span. The word tries the read of the answer
at each of its looks. It ends at a look where its clock reads more than
two seconds behind the request's deadline, and at an earlier look where
the clock gives no reading. Its file calls have no bound of their own.

## Why no line is the truer answer, and what the record keeps

The caller reads two things of an `open`: the status, and that a line
came. Every line of a reading that gave none starts the span at status
0, whatever its state word says, so no other word of the closed set
would tell the caller to stop. In the two states the ask cannot say
that nothing of its own is under way: a command or a list read of an
earlier ask stands, or the driver serves nothing and its teardown can
still poll a command that an earlier ask left. Silence is the one
answer that the caller's contract reads as a stop. It costs the word's
whole wait.

The obligation record
`a-page-ask-is-answered-behind-its-own-commands-or-not-at-all` of
`verification/obligations.json` keeps its sentences on the `unasked`
line word for word. The code does not deliver them for an `open` in the
two states, and three open rows of `verification/intake/` say so, each
with its sentence of the record, one input and the case that shows it:
an `open` refused ahead of the driver, an `open` refused over an earlier
ask's standing command, and an `open` whose stamp fails behind its look.
Those cases stand in no record's list of tests. The rows stay open until
a second reader has said whether the withheld line may stand.

## What the `unasked` line speaks of

The line speaks of the ask's own requests: the ask left nothing of this
request, and nothing of an earlier ask, under way. It does not speak of
the serving owner's own page commands. The entry of 2026-12-30 says that
behind an answer a page command or a request of the owner's can stand,
and that holds for this line as for a page.

The one service call of a request's look is the driver's own poll. Where
a request of the owner's waits, that call submits its page command. An
`open` that is then refused for its stamp, with nothing of an earlier
ask standing and no loss published, is answered `unasked` over that
command: the ask made no request for this `open`, and the command is
the owner's. The case
`an_open_whose_stamp_fails_behind_a_look_that_submitted_another_holder_s_command_is_answered_unasked`
holds the answer, the one entry into the service and the other holder's
receipt, which reads open behind the line. An ask that withheld the line
there would turn each page command that an owner's request had waiting
into a failed `open`.

## What it costs

A refused `open` in one of the two states costs its caller the word's
whole wait where it had a line at once. The handle's statement of a list
read does not say whose page the read stands behind. While no request was
taken since an ask that ended with no answer, a list read behind a page
of the serving owner's own request therefore withholds the answer of a
refused `open` as well. The ask took the `close` of a run whose `open` it
had refused. It now refuses that `close` as the close of a run that is
not the run kept, unless an `open` of that run is the last one the ask
answered. So a `close` does not get the answer it got before in every
history. A given refusal of a `close` gets the same line in every state,
and which refusal a `close` meets follows the run kept.

## What it leaves

A driver that loses its device at the poll of a list read, with no
request pending, publishes no loss. With no ask silent neither state
holds there, and a refused `open` is answered `unasked` as before: the
ask left nothing of that request behind. A service call that finds a
request waiting publishes the loss: the call of the next request that
the ask takes, or a call that serves a request of another holder ahead
of it. An `open` that the ask takes there ends with no answer.

The cases run the ask over the scripted driver. No case runs an owner on
a device, and none passes a request from the page exchange through the
helper and the hook to the driver and back.

## Open: the look behind a request that was refused for its stamp

One history answers as before and makes a call that it did not make
before. It is left open for a second reader, who is asked whether it is
a fault or only another order of the same events.

An ask ends with no answer. Its command then ends and its list read is
taken, so nothing of it stands. An `open` passes its checks and makes
the call of its look, reads the earlier receipt ended, and is refused
for its stamp: `unasked`, before this decision and behind it. The
serving owner then makes its own request for a page, which waits. A
second `open` passes its checks.

- Before: the ask had forgotten the earlier receipt ahead of the first
  `open`'s stamp. The second `open` makes no look and no service call.
  Where its stamp fails too, it is answered `unasked` with nothing sent.
- Behind: the ask still holds the earlier receipt. The second `open`
  makes the call of its look, in which the driver submits the owner's
  waiting command. Where its stamp fails too, it is answered `unasked`
  over that command.

Both answers are `unasked`. The one difference is that the second
`open`'s look sends a command that the owner had waiting, which the
owner's next turn would have sent. The line speaks of the ask's own
requests, as above. No case pins this history, and no line of the ask
was changed for it: forgetting the receipt behind such a refusal where
it reads ended and no list read is stated would end the second look,
and would be one more exception in the rule of the receipt.

## What this replaces

Two clauses of the entry of 2026-12-30 in `docs/DECISIONS.md` that opens
"A lab build of the owner's program answers
`kestrike-owner page --config FILE --run NAME --at open|close`". The
entry keeps its text, as the obligation record keeps its own.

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
