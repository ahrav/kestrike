# 2026-12-31. A client of the request driver merges the frames of its slot's declared shard alone

The request driver hands each of its engine clients the shard number
that its endpoint's slot declares. Such a client hands the shared shard
routes an activating READY, a response of that READY's session and an
ownership frame only where the shard is that number. A READY that names
another shard still activates its session and raises no route: the
driver's READY check reads it as before and sets the slot's fault. An
ownership frame that names another shard is dropped and counted. A
client built with no declaration, as `Client::initialize` builds one,
merges as before.

The line numbers below are those of commit `187d3fa3d6b7`, ahead of the
change.

## What the fault cost

Three kinds of frame raised a route under the shard the frame named,
whatever shard the endpoint's slot declared:

- An activating READY. `Client::dispatch` called
  `self.routes.ready(ready.shard, ready.tenure, ..)`
  (`crates/kestrike/src/net/client.rs:1923`). Ahead of it stood the
  frame's authentication under the endpoint's key (`client.rs:1783`)
  and the session table's `on_ready`, which holds a READY to the pending
  handshake and its caps (`crates/kestrike/src/net/session.rs:645`).
- An ownership frame: a HOLDER, a WRONG OWNER, a HEARTBEAT or a PROBE
  REPLY. `dispatch` called `self.routes.reply(&body, receiver)` for the
  shard the body names (`client.rs:1976` to `1998`) on authentication
  alone, with no session (`crates/kestrike/src/net/client/route.rs:26`).
  The frame raised the route to its responder's tenure and to a tenure
  it names for another host, and a retired volume's frame darkened the
  generation (`route.rs:575` to `618`).
- A response of the session that READY opened. `routed` called
  `ShardRoutes::admit` with the session's shard and tenure
  (`client.rs:1861`), which merges where the shard's slot publishes
  neither that tenure nor a higher one (`route.rs:452`).

No step compared the shard with the slot's. The one refusal by shard was
the full table's, in `ShardRoutes::update` (`route.rs:401`).

The table holds one high-water for each shard (`route.rs:1`), merged by
`HighWater::merge` (`crates/kestrike/src/failover/route.rs:100`). So the
owner that another slot declares for that shard met this:

- Below the raised `(g, a)`, its READY left the route and bound nothing.
  Its client refused each request `Unrouted` with nothing sent
  (`routable`, `client.rs:689`) and dropped each response (`routed`),
  and the driver ended the slot's requests `OwnerUnavailable` where no
  other endpoint of the slot served.
- At the raised `(g, a)` under its own host, the route became a
  Conflict, which withholds requests and responses of both endpoints
  until a higher tenure (`failover/route.rs:40`).
- An owner that already served lost the route in the same two ways to a
  later frame of the other endpoint, and its client's next poll ended
  the session's gets and uploads (`withhold_unrouted`,
  `client.rs:1058`).
- Behind a retired volume's frame, the route was Dark for that
  generation and every earlier one.

The state lasted for the table's life: "The table lives in memory and
never removes a route" (`route.rs:41`). It ended at a frame that names a
higher `(g, a)` for that shard, a later generation behind a Dark route,
or with a new table, which a new start of the client's process brings.
It did not end when the endpoint that raised the route lost its session
or left, at that endpoint's next READY of its own shard, which ends its
slot's fault and no route, at a rekey, or at a new session of the
declared owner under its old tenure.

Every client of one driver shares the table
(`crates/kestrike/src/net/driver/mod.rs:397`) and asks it ahead of each
request it admits and each response it takes, and the router reads it
in `holds` (`crates/kestrike/src/net/driver/router.rs:297`). So one
client's merge changed what the client of another slot did. The driver's
fault stood behind the merge: `Router::counted` reads the client's
observer behind the poll (`router.rs:243`). The hosted runtime takes one
slot (`docs/agents/hosted-client.md:306`), so no declared owner of
another slot stands there; a driver of several slots, which
`slots_stand` admits (`crates/kestrike/src/net/driver/config.rs:73`),
had the fault.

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
the table's life, and nothing short of a new start of the client or a
later tenure of that owner ends it. An authenticated frame shows that
its sender holds the endpoint's key. It does not show that the sender's
slot is the shard's. The check costs one number in each client and one
comparison where a session is activated and where an ownership frame is
taken.

The check takes no frame that an owner of this tree sends. An owner
names one shard, its serving token's, in each frame that reaches the
routes:

- Its READY carries `shard: token.shard`
  (`crates/kestrike/src/net/owner.rs:6371` to `6375`).
- It answers a WHO HOLDS or a PROBE only where the question names the
  token's shard (`owner.rs:5561` to `5565`), and the HOLDER or WRONG
  OWNER it sends takes its body from `OwnerView::body`, which writes
  `shard: token.shard` (`owner.rs:6539`,
  `crates/kestrike/src/net/owner_view.rs:274`).
- No code of this tree sends a HEARTBEAT or a PROBE REPLY to a client.

A host holds one volume (`route.rs:509`), and the owner's view retires
a volume whose record names another shard than its session's
(`owner_view.rs:5` to `7`). So of the frames that could name a shard
outside the sender's slot, none exists:

- A handoff's target and a standby stand in the shard's own slot, whose
  list is "Every endpoint that may be designated for the shard, the
  owner and its standbys" (`config.rs:52`). The READY of each names the
  slot's shard and binds as before. A host outside the list is reached
  only behind a new configuration, as the entry of 2026-12-15 in
  Decisions that opens "When a host outside a slot's list is
  designated" has it.
- A reply that names a peer's tenure names it under the responder's own
  shard: the tenure's host is the record's owner, and the body's shard
  is the token's (`owner_view.rs:243` to `254`). The check compares the
  shard and never the host, so the frame raises the route to the peer's
  tenure as before.

What ends is the route of a shard that no slot of the driver declares:
a client of the driver creates none. The router reads no such route,
since `holds` asks for the declared shard, and the endpoint that
announced it is offered no request.

Under a stated trust an operator would have had to know that each
endpoint with a key decides the tenure of every shard, and that one
endpoint in a wrong slot ends another slot's service until that slot's
owner takes a later tenure or the client starts anew. The operator
would have read it under "The slot's declared shard" of
`docs/agents/hosted-client.md` and under "The slot's fault" of
`docs/agents/c-interface.md`. Neither says it, and with the check
neither needs to.

## What stays

- The slot's fault stays, and the check does not make it unreachable.
  The session of a READY that names another shard is active, and the
  client's observer still gives the shard that READY named
  (`client.rs:1621`), so `Router::counted` sets the fault as before, the
  endpoint is offered no request, and its session is opened anew by the
  rules that stand.
- No counter is added. The endpoint's row names the READY: its `fault`
  holds the shard the READY named (`router.rs:40`). A dropped ownership
  frame counts in `PollReport::unrouted` and `dropped`
  (`client.rs:239` to `242`), as the frame of a shard the full table
  does not hold counts there (`client.rs:1996`), and the driver folds
  both into its own report (`mod.rs:1141` to `1142`). A response under
  such a session counts there as well.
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
  line. The comparison stands where a READY activates a session, where
  an ownership frame is taken, and in a poll's route check while the
  session is already withheld. It adds no lock, no allocation and no
  pass over a table.

## What this changes of earlier entries

Both entries keep their bytes.

- The entry of 2026-12-15 in Decisions that opens "The configuration of
  a hosted client declares the shard number of each slot" had the router
  check READY "above the unchanged engine client", and said that the
  comparison "does not undo that update". The engine client now holds
  the declaration, and the update that the comparison could not undo is
  not made. The rest of that entry stands.
- The entry of 2026-12-21 in Decisions that opens "The request driver's
  build holds a place of the shared shard route table" left "a
  declaration held by each client" undecided; this entry decides it.
  Its sentence "The shards no slot declares share the spare places,
  whatever frame brings them" now holds for the frames of a client that
  no driver built: a driver's own client brings none.

Three cases of `net::driver_tests::owners` pin the reach that ends, and
change with it:
`an_endpoint_whose_ready_names_another_shard_holds_its_slots_fault_and_every_declared_slot_serves`,
which counts the undeclared shard's route among the table's places, and
`an_endpoint_that_announces_two_undeclared_shards_and_then_its_slots_shard_serves_the_slot`
and
`a_holder_of_one_undeclared_shard_and_a_ready_of_another_leave_the_declared_shard_its_route`,
which fill a table of two through the driver's own client. Each is
restated for what stands: a driver's client gives an undeclared shard
no place, and the build's claim still keeps the declared shard's place
from the frames of a client that no driver built. The case
`an_endpoint_that_announces_another_slots_declared_shard_holds_its_own_slots_fault_and_serves_neither`
stays as it is.

Limits: the owner's side was read and not run for this entry. A client
that shares the table and was built with no declaration still raises
the route of any shard its owner names, a declared one among them.
