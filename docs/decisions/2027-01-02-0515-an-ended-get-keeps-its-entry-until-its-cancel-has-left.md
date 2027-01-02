# 2027-01-02. A request that has ended can keep its entry of the hosted table, and the texts say what keeps it

The hold stands, and no product line changes with this entry. What
changes is what the texts say. They say four facts, whole in
[the hosted client's guide](../agents/hosted-client.md#an-ended-request-can-keep-its-entry):
that a request can keep its entry behind its read or cancelled ticket
and its dropped completion; what keeps it, a get's first CANCEL that is
still due or a put's source slot that the device still holds; what a
service does; and what the count cannot tell. The field `entries_in_use`
and the handle's text on `Busy` in
`crates/kestrike/src/native/hosted/handle.rs`,
[the C interface's guide](../agents/c-interface.md#the-counters) and the
comment of the counters' record in `crates/kestrike-c/include/kestrike.h`
say one sentence each and point there.

Four sentences of the guides are false while such an entry is held. Each
stays whole and reads NOT KEPT beside it:

- in `docs/agents/hosted-client.md`, "an entry that stays in use then is
  held by a ticket, a loan or a completion that the service let go";
- in `docs/agents/c-interface.md`, the same sentence for a program;
- in `docs/agents/hosted-client.md`, "a get and a purge each hold an
  entry from the submit until the completion is dropped, and a put from
  its `lend`";
- in `docs/agents/c-interface.md`, the answer to a rekey refused `Busy`,
  "Drain, and call again."

The first two are marked for three states: a get whose first CANCEL is
due, a put with a source slot at the device, and a containment, behind
which an entry whose request the polling thread held stays occupied.

None of the four can be kept by a change of today's code that breaks no
other standing sentence:

- For the get, the reasons below stand against the one change that was
  weighed.
- For the put, the entry has to wait for the device. `UploadCore::release`
  in `crates/kestrike/src/net/upload.rs` frees a put's slots "except the
  slots a device still reads", and the engine's request stands until the
  last of them is back; the request driver's case
  `net::driver_tests::a_put_reuses_no_source_slot_ahead_of_its_late_return_and_retires_at_the_release`
  holds that no slot is used again ahead of its return.
- For the containment, nothing is discharged there, so the entry stays.
  The standing rule of 2026-12-27 in `docs/DECISIONS.md` reads "a stop
  that proved nothing contains the runtime and ends no debt", and the case
  `native::hosted::runtime_tests::contained::a_turn_that_unwinds_contains_the_runtime_and_its_release_still_runs_to_its_end`
  rejects a discharge on the containment's notice, in its words "while
  the driver that took its request may still stand".
- The third sentence asks for an entry that is free at the drop of its
  completion, ahead of the engine's retirement, against the guide's
  standing sentence "An entry is used again once its completion or its
  `Lent` was dropped, or its cancelled request ended, and the engine's
  request retired."
- The fourth asks for a rekey that commits while the engine holds a
  request, against the standing case
  `net::driver_tests::owners::rekeys::a_rekey_is_refused_busy_in_each_live_case_and_changes_nothing`,
  whose row `TakenUnretired` refuses it.

The order for an orderly stop stands as it stood: a service calls `stop`
once `entries_in_use` reads zero.

The case
`native::hosted::runtime_tests::held_entries::a_get_its_wait_a_cancel_or_its_deadline_ended_keeps_its_entry_until_the_transport_takes_its_cancel`
holds the get's hold over the simulated link in two rounds, one behind
each get's first GET frame and one with no GET frame taken.

The invariant, in the engine's own words on `FetchCore::close` in
`crates/kestrike/src/net/fetch.rs`: "Retires request `id` after its
outcome is decided and any CANCEL is sent."

Reason: the other way was to let the engine retire, with no CANCEL, a
get of which no GET frame left the client. It was set aside for three
reasons.

- It takes back a standing rule. `docs/DECISIONS.md` states, under
  2026-12-26: "A get that is never handed over still ends `TimedOut` at
  its deadline and queues its CANCEL".
- It does not end the hold. A get whose first GET frame the transport
  took keeps its entry while its CANCEL is due, as the case's first
  round shows.
- It changes `crates/kestrike/src/net/fetch.rs`, which the
  recovery-and-handoff contract lists among its paths.
