# 2027-01-02. A get that the client ended keeps its entry of the hosted table until its CANCEL has left, and the texts say for how long

The hold stands. A get of the hosted client that the engine's own wait,
a cancel or its deadline ended, and one whose object the engine refused
as above the get's caps, queues a CANCEL (`FetchCore::finish` in
`crates/kestrike/src/net/fetch.rs`), and the engine retires it only
where no CANCEL is due (`FetchCore::close`). The completion table counts
the get's entry in use until the polling thread reports that retirement.
An ended put is held by the same rule of the table for another cause:
the engine retires its upload only once its outcome is known and the
device has returned every source slot of the put that it still read
(`UploadCore::close` in `crates/kestrike/src/net/upload.rs`).
No product line changes with this entry.

What changes is what the texts say. The field `entries_in_use` and the
handle's text on `Busy` in `crates/kestrike/src/native/hosted/handle.rs`,
[the hosted client's guide](../agents/hosted-client.md#an-ended-get-keeps-its-entry-until-its-cancel-has-left),
[the C interface's guide](../agents/c-interface.md#the-counters) and the
comment of the counters' record in `crates/kestrike-c/include/kestrike.h`
now state:

- which gets hold an entry so, a get of which no GET frame left the
  client among them;
- what lets the entry go: a send call that took the CANCEL or failed, a
  frame that failed to encode or to tag, a poll that dropped the frame
  because its session was no longer the active one or had spent its send
  sequence, and a proven stop;
- that a send of which the transport takes no frame keeps the CANCEL
  due, and that no timer of the runtime ends the hold;
- how a service tells such an entry from one it let go and from a table
  that is too small, by `entries_in_use` beside the fetch counters'
  `timed_out` and `cancelled`, and that `stop` is the act that ends the
  hold.

Two sentences of the guides were false for such an entry: each said that
an entry which stays in use behind a service's own drain is held by a
ticket, a loan or a completion that the service let go. Each stays whole
and reads NOT KEPT beside it for both states: for the get with the case
that shows it, and for the put with the request driver's case
`net::driver_tests::a_put_reuses_no_source_slot_ahead_of_its_late_return_and_retires_at_the_release`
and the one step that stands by reading, from the driver's entry to the
table's. No timer of the runtime bounds the device's return of a source
slot.

The case
`native::hosted::runtime_tests::held_entries::a_get_its_wait_a_cancel_or_its_deadline_ended_keeps_its_entry_until_the_transport_takes_its_cancel`
holds the hold over the simulated link.

The invariant: the engine lets a get that may have reached its owner go
only behind that get's CANCEL.

Reason: the other way was to let the engine retire, with no CANCEL, a
get that reached no owner. It was set aside for four reasons.

- It says less than the records do. The engine's text and the decision
  record state that the client tells the owner of each get that its wait
  or a cancel ended, and no promise is weakened to fit a change.
- It does not end the hold. A get whose first GET frame the transport
  took may have reached its owner and still waits for its CANCEL, so a
  table can still fill with such gets while the transport takes no
  frame.
- It changes the fetch core's path of every get, and it was not shown
  that a get is as fast with it.
- It changes `crates/kestrike/src/net/fetch.rs` and cases beside it,
  which the recovery-and-handoff contract lists among its paths.

What the other way would have asked: a rule of the engine that names the
gets it lets go with no CANCEL, with the invariant it keeps, that no
CANCEL is owed for a get that reached no owner; a case for each side of
that rule; a measurement of the get path against the base; and a change
of each sentence that promises the CANCEL.

Not settled: whether a native port can take no frame of its sends for
as long as a service lives. The texts say so and claim nothing of it.
