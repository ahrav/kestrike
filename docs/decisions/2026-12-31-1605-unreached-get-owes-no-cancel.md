# 2026-12-31. A get that reached no owner owes no CANCEL, and one that may have reached an owner keeps its request until its CANCEL was handed to a send

The fetch core queues a CANCEL for a get that its wait or a cancel ended only
where a GET frame of the get stands with the transport: handed to a send and
not put back (`FetchCore::finish` in `crates/kestrike/src/net/fetch.rs`, over
`Fetch::gets`). A get with no GET there is decided with nothing due. It sends
no CANCEL, it leaves its wire slot's record as it stands, and
`FetchCore::close` retires it in the turn that ends it. The rule covers a get
that the engine's wait ended, one a caller cancelled, one the driver's
deadline ended and one the stop's close cancelled.

The invariant: no CANCEL is owed for a get that reached no owner, and every
get that may have reached one keeps its request, and so its wire slot, until
its CANCEL was handed to a send.

Why a get that is let go with no CANCEL leaves both ends whole:

- The owner. A CANCEL ends the session's live request under its wire ID and
  key, frees the wire binding and clears the request's queued replies, and on
  an identity the owner has not seen it settles the identity, so that a late
  GET of it is dropped (`ServeCore::cancel` in `crates/kestrike/src/net/serve.rs`).
  A get of which no GET frame stands with the transport has no request at the
  owner and no GET that can arrive late.
- The reader's wire slot. A slot is released at retirement, so the CANCEL of a
  get leaves ahead of the slot's next GET. A wire ID that was never on the wire
  needs no such order: the slot's next request carries a later generation, and
  no frame can name the earlier one.
- The slot's record. A wire slot keeps the identity of one ended GET, beside
  that of one ended upload, and by it the client answers a late frame of that
  GET with a CANCEL or a final ACK. A get that reached no owner leaves that
  record as it stands, where before it took the record's place unless the
  record held a final ACK. The request ahead of it on the slot keeps its
  answer. The receipt a slot keeps of a finished hit goes only where the
  transport takes the later request's first GET or a CANCEL is owed for the
  later request. The fetch core reads the transport's taking from its `send`
  in `FetchCore::poll`, and from the client's report, `FetchCore::taken`,
  behind the staging hand-out the client calls, `FetchCore::stage`. In every
  other end of a later GET the slot keeps the hit's reply record and its
  schedule as they stand until the engine next forgets its slots' records,
  which `FetchCore::end_session` does for every slot of every peer at the end
  of any one session, as it did before this change: a final ACK that still
  waits leaves at its time, and one that left goes again only in answer to a
  further frame of the hit. A later upload is not held to this: its first
  frame drops the receipt where it reaches a send call, also one the
  transport refuses (`UploadCore::handed` in
  `crates/kestrike/src/net/upload.rs`). The namespace
  writes an ended get's identity over the slot's GET record and drops a
  receipt kept beside the earlier one in the same step (`Wires::leave` in
  `crates/kestrike/src/net/client_namespace.rs`), so the identity a slot
  keeps and the receipt beside it are always one get's: a final ACK names
  the get whose receipt it carries.
- The request ahead of it on the slot. A CANCEL of a later generation also
  ended, at the owner, a get that the slot still bound there. Such a get now
  ends by its own frames: its CANCEL, which was handed to a send before the
  slot was released, or the final ACK of the slot's kept record. Where that
  frame was lost it ends by the client's answer to its next DATA frame, by the
  slot's next request that reaches the owner, or at the owner by itself: by
  the owner's retries running out with no answer, which ends it ahead of its
  deadline, or by that deadline.

What counts as a GET that stands with the transport: `Fetch::gets` counts the
GET frames the poll handed to its send, less those put back. A datagram that
the transport refused is put back and did not leave. A send call that failed
took no datagram, and the client counts that call's leading datagram as sent
and lost by its own rule: the GET frames of that datagram are not put back,
so each of their gets counts a GET out and owes a CANCEL where its wait, a
cancel or its deadline ends it. The datagrams behind the leading one are
offered again in the same poll, and their frames are put back where that call
is refused. Neither a counted GET nor a CANCEL that left the client's list
shows that the frame was transmitted or that the owner received it.

This replaces one clause of the entry of 2026-12-26 in
[Decisions](../DECISIONS.md) that opens "A get's fetch ladder runs from the
turn that hands its first GET to the transport". Its last sentence says that a
get that is never handed over "still ends `TimedOut` at its deadline and queues
its CANCEL". Such a get still ends `TimedOut` at its deadline, and queues no
CANCEL. The rest of that entry stands.

It narrows one clause of a second entry of that day, the one that opens "A
hosted stop closes its request driver once, ahead of the port's stop, and the
close hands the transport the CANCEL of each get the engine holds undecided,
best effort": the close hands the transport the CANCEL of each undecided get
of which a GET stands with the transport, and none for a get with no GET out.
The offer stays best effort, and the rest of that entry stands.

It amends one more sentence of that second entry, which says that the close
"receives nothing, waits for no reply and offers no CANCEL twice". The close
consumes no frame twice. It can offer a CANCEL more than once: a CANCEL that
stood behind the datagrams a send call took, or behind the leading datagram
of a send call the transport failed, is offered again in the same pass, and
it stays due where that next call is refused.

Reason: an ended get keeps its request, and with it its entry of the hosted
client's table, until its CANCEL was handed to a send. A client whose
transport took no frame kept one entry for each get that ended meanwhile,
though no frame of those gets had left, and a table filled so answered `Busy`
to every later call.

What stays: a get of which a GET stands with the transport, and that its
wait, a cancel, its deadline or the client's own refusal of an object above
its caps ended, keeps its entry while its CANCEL is due. The CANCEL stops
being due where a send took its datagram; where it led a send call that
failed, which the client counts as sent and lost; where the client discarded
it with no send call, its session ended, its send sequence spent or its
frame not encoded or sealed; and at a proven stop of the runtime. A send the
transport refuses leaves it due, and so does a failed call in which it stood
behind the leading datagram: that frame is offered again, and it is put back
where the next call is refused. So the hold lasts for as long as the
transport refuses each send of the CANCEL, taking nothing with no error, and
nothing else discharges it; a send call that fails discharges the CANCEL that
leads it. An entry that came back does not show that the
owner was told. The text of `Counters::entries_in_use` and of `Handle` says so
(`crates/kestrike/src/native/hosted/handle.rs`), with the hosted client's
guide and the C interface's guide. Two other forms were read and not taken. A
bound on that hold drops a CANCEL an owner would have used and puts a timer on
decided requests. Retiring at once with the CANCEL left due in the wire slot's
record, as an upload leaves its PUT CANCEL, changes what `close` promises and
rests the order of a CANCEL and its slot's next GET on one record a slot.

A put needs no such rule: an upload that no send call reached ends
`NotStarted` with no PUT CANCEL, and the engine decides every upload at its
deadline whatever the transport took (`UploadCore::cancel` and
`UploadCore::scan` in `crates/kestrike/src/net/upload.rs`).

The Quint window model (`quint/window.qnt`) is left as it is. It sets a CANCEL
due for every cancel and every deadline of a request, and its `close` retires
such a request only behind that CANCEL, so it holds no step in which a request
that a caller's cancel or its deadline ended with no GET out retires with no
CANCEL; a request that its session's end decided retires with none in the
model, as in the code. Its poll drops the slot's kept record
where the transport takes the next GET, also where the link then holds that
GET back (`pollHeld`), and keeps it behind a poll the transport refuses, as
the code does. It holds no frame staged ahead of the transport's verdict and
no send call that failed, so no GET of it counts as sent with none taken, and
it holds no cancel, deadline or retirement of the next request. The model's
checks therefore say nothing of those steps, for them or against them. What
checks them in the code are cases of `net::unreached_get_tests`:
`a_get_with_no_get_frame_out_ends_with_no_cancel_and_retires_at_once` for the
retirement with no CANCEL,
`a_get_that_reached_no_owner_leaves_its_wire_slot_s_record_of_the_request_ahead_of_it`
for the slot's record behind it, and
`a_get_behind_a_finished_hit_takes_its_receipt_only_with_a_get_taken_or_a_cancel_owed`
for the kept receipt. They assert those readings and no invariant of the
model. The list of the model's abstractions in `quint/README.md` names what
the model omits.
