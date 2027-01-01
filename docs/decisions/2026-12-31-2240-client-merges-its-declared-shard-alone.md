# 2026-12-31. A client of the request driver merges the frames of its slot's declared shard alone

The request driver hands each of its engine clients the shard number
that its endpoint's slot declares. Such a client hands the shared shard
routes an activating READY, a response of that READY's session and an
ownership frame only where the shard is that number.

A READY that names another shard is still accepted and still activates
its session, and the client's observer still gives the shard it named,
so the driver's READY check sets the slot's fault as before. That
session takes no place of the table and raises no route. It is withheld
from that READY on and for its whole life, whatever tenure the table
binds for the shard: each response that the session table admits on it
is dropped and counted, and it sends no request. An ownership frame
that names another shard is dropped and counted. A client built with no
declaration, as `Client::initialize` builds one, merges as before.

The line numbers below are those of commit `187d3fa3d6b7`, ahead of the
change.

## What the fault cost

Three kinds of frame raised a route, whatever shard the endpoint's slot
declared. Each came from the configured peer, parsed and authenticated
under the endpoint's key (`crates/kestrike/src/net/client.rs:1208` to
`1216`, `1762` to `1784`):

- An activating READY, under the shard its body names. `Inbox::dispatch`
  (`client.rs:1760`, `1901`) called
  `self.routes.ready(ready.shard, ready.tenure, self.binder())`
  (`client.rs:1923`), behind the session table's `on_ready`, which holds
  a READY to the pending handshake, its caps and the CONFIRMs it echoes
  (`crates/kestrike/src/net/session.rs:645` to `687`).
- An ownership frame, under the shard its body names: a HOLDER, a WRONG
  OWNER, a HEARTBEAT or a PROBE REPLY. `dispatch` called
  `self.routes.reply(&body, receiver)` (`client.rs:1976` to `1998`) on
  authentication alone, with no session
  (`crates/kestrike/src/net/client/route.rs:26`). The frame raised the
  route to the tenure it names for its responder and, as a candidate,
  to a tenure it names for another host. A retired volume's frame
  darkened the generation of its responder's tenure, where the frame,
  the held route or the receiving session names that tenure and the
  generation is the held one or a later one (`route.rs:575` to `618`;
  `crates/kestrike/src/failover/route.rs:92` to `98`, `154` to `163`).
- A response of the session that READY opened. It names no shard and
  takes the READY's shard and tenure. Behind the session table's
  admission, which holds it to the active session and to a sequence that
  session has not seen, and while the session is not withheld, `routed`
  called `ShardRoutes::admit` (`client.rs:1861` to `1875`, `1895` to
  `1897`). `admit` merges under the table's lock unless the shard's slot
  publishes that tenure as Bound or a higher `(g, a)`; over a Candidate
  of the same tenure it takes the lock and binds (`route.rs:452` to
  `463`).

No step compared the shard with the slot's. The one refusal by shard was
the full table's, in `ShardRoutes::update` (`route.rs:401`).

The table holds one high-water for each shard (`route.rs:1`), merged by
`HighWater::merge` (`failover/route.rs:100`). So the owner that another
slot declares for that shard met this:

- Below the raised `(g, a)`, its READY left the route and bound nothing.
  Its client refused each request `Unrouted` with nothing sent
  (`routable`, `client.rs:689`) and dropped each response (`routed`),
  and the driver ended the slot's requests `OwnerUnavailable` where no
  other endpoint of the slot served.
- At the raised `(g, a)`, as another host than the one that raised it,
  the route became a Conflict, which withholds the requests and the
  responses of both endpoints until a higher tenure
  (`failover/route.rs:1` to `5`, `40`).
- An owner that already served lost the route in the same two ways to a
  later frame of the other endpoint. Its client's next poll withheld
  the session and ended its work (`withhold_unrouted`, `client.rs:1058`
  to `1079`): each undecided get `SessionMismatch`, and each upload
  `Unknown`, or `NotStarted` where no send call had reached a frame of
  it (`client.rs:2034` to `2043`). In the driver's turn each invalidate
  that was sent and still pending ended `Failed`
  (`crates/kestrike/src/net/driver/mod.rs:697` to `716`;
  `crates/kestrike/src/net/driver/operation.rs:921` to `930`).
- Behind such a retired volume's frame, the route was Dark: it refused
  every tenure of that generation and of each earlier one.

The mark lasted for the table's life: "The table lives in memory and
never removes a route" (`route.rs:41`). A frame that names a higher
`(g, a)` for the shard took the route from it, or a later generation
behind a Dark route; that gave the declared owner its service back only
where the higher tenure was its own. A new table ended it too, with no
new start of the process: a driver built over a new table starts with
every route empty, and one built over the same table finds each route
as it stood (`mod.rs:339`; `route.rs:271` to `286`). The mark did not
end when the endpoint that raised the route lost its session or left,
at that endpoint's next READY of its own shard, which ends its slot's
fault and no route, at a rekey, or at a new session of the declared
owner under its old tenure.

Every client of one driver shares the table (`mod.rs:397`) and asks it
ahead of each request it admits and each response it takes, and the
router reads it in `holds`
(`crates/kestrike/src/net/driver/router.rs:297`). So one client's merge
changed what the client of another slot did. A table that another
driver holds alone took no part. The driver's fault stood behind the
merge: `Router::counted` reads the client's observer behind the poll
(`router.rs:243`). The hosted runtime takes one slot
(`docs/agents/hosted-client.md:306`), so no declared owner of another
slot stands there; a driver of several slots, which `slots_stand`
admits (`crates/kestrike/src/net/driver/config.rs:73`), had the fault.

## The choice

A check ahead of the merge, and no stated trust.

Reason: a slot's list says which endpoints may speak for its shard. The
driver already holds that a request of one slot reaches no endpoint of
another (A KEY'S SLOT IS ITS ONLY SLOT, `router.rs:5`), and it already
names the endpoint that announces another shard as a fault of the
configuration that it expects and outlives: the entry of 2026-12-15 in
[Decisions](../DECISIONS.md) that opens "The configuration of a hosted
client declares the shard number of each slot" gives "the first READY
can come from a wrong endpoint" as its reason. Under a stated trust that
expected fault of one slot takes another slot's owner out of service for
the table's life, and nothing short of a new table or a later tenure of
that owner ends it. An authenticated frame shows that its sender holds
the endpoint's key. It does not show that the sender's slot is the
shard's. The check costs one number in each client and one comparison
in three places: where a READY activates a session, where an ownership
frame is taken, and in the poll's route check of a session that is
already withheld.

The check takes no frame from an owner that is listed under its own
shard, which is one whose slot declares the shard of its serving token.
The token is the owner's own, and the slot's number is the operator's
word about that owner (`hosted-client.md:306`). Where the two differ,
the owner's READY is the fault that the driver names, and the check
turns that owner's frames down. A production owner names one shard, its
serving token's, in each frame that reaches the routes:

- Its READY carries `shard: token.shard`
  (`crates/kestrike/src/net/owner.rs:6371` to `6375`).
- It answers a WHO HOLDS or a PROBE only where the question names the
  token's shard (`owner.rs:5561` to `5565`), and the HOLDER or WRONG
  OWNER it sends takes its body from `OwnerView::body`, which writes
  `shard: token.shard` (`owner.rs:6539`,
  `crates/kestrike/src/net/owner_view.rs:274`).
- It sends no HEARTBEAT and no PROBE REPLY to a client. Two cases hand
  a test client one of each
  (`crates/kestrike/src/net/owner_tenure_tests.rs:2793`, `2817`).

A host holds one volume (`route.rs:509`). Where the shard's own read
returned no value and the own volume's record names another shard than
the session's, the owner's view retires the volume
(`owner_view.rs:5` to `7`), which changes the volume's state in the
body and not the body's shard. So of the frames that could name a shard
outside the sender's slot, none exists:

- A handoff's target and a standby stand in the shard's own slot, whose
  list is "Every endpoint that may be designated for the shard, the
  owner and its standbys" (`config.rs:52`). A handoff keeps the shard
  (`owner.rs:8274` to `8280`), and the READY of each names the slot's
  shard and binds as before. A host outside the list is reached only
  behind a new configuration, as the entry of 2026-12-15 in Decisions
  that opens "When a host outside a slot's list is designated" has it.
- A reply that names a peer's tenure names it under the responder's own
  shard: the tenure's host is the record's owner, where the caller
  bound one, and the body's shard is the token's (`owner_view.rs:110`
  to `112`, `243` to `254`). The check compares the shard and never the
  host, so the frame raises the route to the peer's tenure as before.
  The host that ships binds no such owner, so a former owner there
  names no tenure of another host
  (`crates/kestrike/src/host/duties.rs:1446`).

What ends is the route of a shard that no slot of the driver declares:
a client of the driver creates none. The router reads no such route,
since `holds` asks for the declared shard. An endpoint whose activating
READY named such a shard is offered no request; an ownership frame
alone sets no fault (`router.rs:247` to `253`; `mod.rs:767` to `770`).

Under a stated trust an operator would have had to know that each
endpoint with a key decides the tenure of every shard, and that one
endpoint in a wrong slot ends another slot's service until that slot's
owner takes a later tenure or the client is built over a new table. The
operator would have read it under "The slot's declared shard" of
`docs/agents/hosted-client.md` and under "The slot's fault" of
`docs/agents/c-interface.md`. Neither says it, and with the check
neither needs to.

## What stays

- The slot's fault stays, and the check does not make it unreachable.
  The READY that names another shard is accepted and its session is
  active, and the client's observer gives the shard that READY named
  whether or not the session is withheld (`client.rs:1621` to `1634`).
  So `Router::counted` sets the fault as before, an offer passes the
  endpoint over, and its session is opened anew by the rules that
  stand.
- No counter is added. The endpoint's row names the READY: its `fault`
  holds the shard the READY named (`router.rs:40`). A dropped ownership
  frame counts once in `PollReport::unrouted` and once in `dropped`, the
  fields of the engine's poll (`client.rs:239` to `242`), as the frame
  of a shard the full table does not hold counts there
  (`client.rs:1996`). It counts as no HOLDER and as no refusal of the
  table. A response that the session table admits under a session of
  another shard counts in the same two fields (`client.rs:1872` to
  `1874`); one that the session table turns away, as a duplicate or as
  stale, returns ahead of that count. The text of both fields
  gains the frame of another shard than the declared one. The driver's
  counters give no sum of either field over its turns, and gain none.
- The route table keeps its rule: it merges each frame it is handed, and
  a route never falls. The check stands in the client, ahead of the
  table. It keeps RouteMonotonic (`failover/route.rs:1`): it adds no
  merge and changes none, so each shard's high-water still never
  decreases in `(g, a)`.
- The wire keeps every byte: no frame gains or loses a field, and no
  version moves.
- The build's hold of a place for each declared shard stays
  (`ShardRoutes::hold`, `route.rs:375`; `mod.rs:423`), and so does the
  bound of `routes_needed`, slots plus endpoints (`config.rs:103`). A
  table can be shared with a client that no driver built, and that
  client's frames still take a place under the shard each names.
- The check stands on no path that a request runs. `routed`, which each
  response passes, and `routable`, which each request passes, keep every
  line: both already read the session's withheld mark. At a READY of
  another shard the client sets that mark where every READY cleared it
  (`client.rs:1927`). The poll's route check could clear it again in
  the same poll, where the table binds the session's tenure
  (`client.rs:1058` to `1065`); for such a session it keeps the mark.
  The check adds no lock, no allocation and no pass over a table. Each
  receive batch that is not empty copies the client's declared shard
  into its inbox once, and nothing was measured.

## What this changes of earlier entries

Each entry keeps its bytes. These sentences no longer hold as written
for a client that the driver built:

- In the entry of 2026-12-15 in Decisions that opens "The configuration
  of a hosted client declares the shard number of each slot": the
  sentences that begin "The router checks READY against that number",
  "On an activating READY" and "It does not undo the engine client's
  earlier merge". The engine client holds the declaration. It offers an
  activating READY of another shard to no route, and no ownership frame
  of another shard updates the table through it. The declaration scopes
  what the client hands the routes; it still places no key.
- In the entry of 2026-12-21 in Decisions that opens "The request
  driver's build holds a place of the shared shard route table": the
  sentence that begins "The shards no slot declares share the spare
  places", the sentence behind it, "The table refuses and counts the
  frames of each further one", and the reason's sentence that begins
  "Reason: the engine client merges an activating READY". They hold
  from now on for a client that no driver built. The table of two that
  two undeclared shards filled is what stood ahead of this entry and no
  rule of the table. Of the three things that entry left undecided,
  this entry decides one, "a declaration held by each client".
- In the entry of 2026-12-20 in Decisions that opens "The request driver
  reaches several owners through a hub of its own": "The request driver
  builds one unchanged client for each configured endpoint" and "The
  one item the engine client gains is its session observer". The client
  gains the declaration as a further item, beside the observer and the
  hold of the entry of 2026-12-21. The hub stands as it is.
- In the entry of 2026-12-15 in Decisions that opens "Of the three
  options that the specifications and the code permit": "The client
  raises its shared route from an activating READY" holds for a client
  of the driver at its slot's shard alone.

Four cases of `net::driver_tests::owners` pin the reach that ends and
fail under the check as written.
`an_endpoint_whose_ready_names_another_shard_holds_its_slots_fault_and_every_declared_slot_serves`
counts three places of the table's five, the undeclared shard's among
them. It keeps its rows, its puts and the endpoint that is sent no
request, and counts the two declared places.
`an_endpoint_that_announces_two_undeclared_shards_and_then_its_slots_shard_serves_the_slot`
and
`a_holder_of_one_undeclared_shard_and_a_ready_of_another_leave_the_declared_shard_its_route`
run one script in two branches. In the first branch the READY of an
undeclared shard sets the fault and is then held to a place it no
longer takes. In the second no session is bound, and the case waits for
the candidate route that a HOLDER made; the client now drops that
HOLDER, and the case reads the drop in the poll's count, since an
absent route shows no receipt. Both keep their first count of the
table, one place held of two, which already rejects a build that holds
no place, and their put and get with bytes, keys and the table's
refusals. The undeclared shards then reach the table through its own
test entry for a frame of no session, which stands for pressure from
outside the driver. The fourth,
`rekeys::behind_a_commit_no_frame_leaves_at_the_old_epoch_and_each_session_serves_under_the_new_key`,
used the route of a shard that no slot declares as its sign that a key
authenticates a frame. It reads that sign in the poll's count of
unrouted frames, which holds a frame that the key authenticated and the
check turned down, and no frame that the key refused. The case
`an_endpoint_that_announces_another_slots_declared_shard_holds_its_own_slots_fault_and_serves_neither`
stays as it is: it launches the declared owner at a higher tenure, so
it holds which endpoint is chosen and not the route at an equal or a
lower tenure.

Limits: the owner's side was read and not run for this entry. A client
that shares the table and was built with no declaration still raises
the route of any shard its owner names, a declared one among them: the
driver alone supplies the declaration.
