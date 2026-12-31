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
- The slot's record. A wire slot keeps the identity of one ended request, by
  which the client answers a late frame of that request with a CANCEL or a
  final ACK. A get that reached no owner leaves that record as it stands, where
  before it took the record's place unless the record held a final ACK. The
  request ahead of it on the slot keeps its answer. The receipt a slot keeps
  of a finished hit goes only where the later request's first GET is taken by
  the transport (`FetchCore::taken`) or a CANCEL is owed for the later request;
  in every other end it stays, and the slot's release makes the hit's final ACK
  due again.
- The request ahead of it on the slot. A CANCEL of a later generation also
  ended, at the owner, a get that the slot still bound there. Such a get now
  ends by its own frames: its CANCEL, which was handed to a send before the
  slot was released, or the final ACK of the slot's kept record. Where that
  frame was lost it ends by the client's answer to its next DATA frame, by the
  slot's next request that reaches the owner, or by the owner's own deadline
  for it.

What counts as a GET that stands with the transport: `Fetch::gets` counts the
GET frames the poll handed to its send, less those put back. A frame of a send
that the transport refused is put back and did not leave. A frame of a send
that the transport failed is not put back: it counts as sent and lost, and its
get owes a CANCEL, since a failed call does not say whether the device took
the frame.

This replaces one clause of the entry of 2026-12-26 in
[Decisions](../DECISIONS.md) that opens "A get's fetch ladder runs from the
turn that hands its first GET to the transport". Its last sentence says that a
get that is never handed over "still ends `TimedOut` at its deadline and queues
its CANCEL". Such a get still ends `TimedOut` at its deadline, and queues no
CANCEL. The rest of that entry stands.

Reason: an ended get keeps its request, and with it its entry of the hosted
client's table, until its CANCEL was handed to a send. A client whose
transport took no frame kept one entry for each get that ended meanwhile,
though no frame of those gets had left, and a table filled so answered `Busy`
to every later call.

What stays: a get of which a GET frame left, and that its wait, a cancel or
its deadline ended, keeps its entry until a send took its CANCEL or failed,
its session ended or the runtime stopped, for as long as the transport takes
no frame. The text of `Counters::entries_in_use` and of `Handle` says so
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

The Quint window model (`quint/window.qnt`) sets a CANCEL due for every cancel
and every deadline of a request. Its invariants hold of the changed core, which
now sends less than the model allows, and the model is left as it is.
