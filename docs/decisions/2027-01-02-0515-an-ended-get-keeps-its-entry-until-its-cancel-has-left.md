# 2027-01-02. A request that has ended can keep its entry of the hosted table, and the texts say that and no more

The hold stands, and no product line changes with this entry. What
changes is what the texts say.
[The hosted client's guide](../agents/hosted-client.md#an-ended-request-can-keep-its-entry)
says three things:

- a request can keep its entry behind its read or cancelled ticket and
  its dropped completion;
- the caller's take, cancel and drop do not free such an entry: the
  polling side still owes it a report, and three acts end what is owed,
  the polling thread's report of the retirement, the return of a start
  that the request driver did not take, and the discharge of a proven
  stop (`Table::retired`, `Table::unstarted` and `Table::discharge` in
  `crates/kestrike/src/net/driver/table.rs`);
- a count above zero does not say why an entry is held.

The field `entries_in_use` and the handle's text on `Busy` in
`crates/kestrike/src/native/hosted/handle.rs`,
[the C interface's guide](../agents/c-interface.md#the-counters) and the
comment of the counters' record in `crates/kestrike-c/include/kestrike.h`
say one sentence each and point there.

The texts give a service no order for an entry that stays held, and they
name no time and no list of the ways by which a CANCEL leaves. An order,
a cause, a time or a list stands in them only where one line of code or
one case carries it whole. The order for an orderly stop stands in the
guide's two places, with its words as they stood, and this entry repeats
it nowhere. What a service does where its count does not fall is not
written here.

The hold that the case shows lasts while the get's first CANCEL is due,
and not until a CANCEL was sent. `FetchCore::close` in
`crates/kestrike/src/net/fetch.rs` retires a get whose outcome is
decided and whose CANCEL is no longer due
(`fetch.outcome.is_some() && fetch.cancel_due.is_none()`), and a CANCEL
that the transport took, one whose send failed and one that the engine
discarded are each due no more. The engine's own sentence on that
function reads "Retires request `id` after its outcome is decided and any
CANCEL is sent."

Four sentences of the guides promise more than the code does. Each stays
whole and reads NOT KEPT beside it:

- in `docs/agents/hosted-client.md`, "an entry that stays in use then is
  held by a ticket, a loan or a completion that the service let go";
- in `docs/agents/c-interface.md`, the same sentence for a program;
- in `docs/agents/hosted-client.md`, "a get and a purge each hold an
  entry from the submit until the completion is dropped, and a put from
  its `lend`";
- in `docs/agents/c-interface.md`, the answer to a rekey refused `Busy`,
  "Drain, and call again."

The first two are marked as an inference that does not hold, with two
examples, each shown by a case: a get whose first CANCEL is due, and a
request that the polling thread held at a containment. The standing rule
of 2026-12-27 in `docs/DECISIONS.md` reads "a stop that proved nothing
contains the runtime and ends no debt", and the case
`native::hosted::runtime_tests::contained::a_turn_that_unwinds_contains_the_runtime_and_its_release_still_runs_to_its_end`
reads one entry in use behind the stop, with the get's completion taken
and dropped. The third is marked as no end of the hold. The fourth is
marked as not enough by itself: drained tickets alone do not finish the
request driver's work, and the driver refuses a rekey `Busy` while a
request is live at its check (`Driver::rekey` in
`crates/kestrike/src/net/driver/rekey.rs`), which the row
`TakenUnretired` of the standing case
`net::driver_tests::owners::rekeys::a_rekey_is_refused_busy_in_each_live_case_and_changes_nothing`
shows for the driver.

The case
`native::hosted::runtime_tests::held_entries::a_get_its_wait_a_cancel_or_its_deadline_ended_keeps_its_entry_until_the_transport_takes_its_cancel`
holds the get's hold over the simulated link in two rounds, one behind
each get's first GET frame and one with no GET frame taken. Behind each
CANCEL that the transport takes it reads that exactly that get's entry
is free, and each round ends with the runtime's stop, whose report reads
`Stopped`.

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
