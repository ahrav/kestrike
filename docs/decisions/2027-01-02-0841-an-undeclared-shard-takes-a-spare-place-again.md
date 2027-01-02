# 2027-01-02. An endpoint's announcement of a shard that no slot declares takes a spare place again

A client of the request driver tells three kinds of shard apart, by what
its shard route table was built with:

- the shard that its own slot declares, whose frames it hands the table;
- a shard that another slot declares, whose frames it turns away;
- a shard that no slot declares, whose frames it hands the table, so that
  shard takes a spare place where one is free and gets a route.

One function decides it, `merges` of `crates/kestrike/src/net/client.rs`.
It reads the client's declared shard and the table's own mark,
`ShardRoutes::declares` of `crates/kestrike/src/net/client/route.rs`. The
claim of a driver's build, `ShardRoutes::hold`, sets that mark on each
place it names, and a place that a frame's first route took carries none.

## What this ends

This ends two sentences of the entry of 2026-12-31,
[A client of the request driver merges the frames of its slot's declared shard alone](2026-12-31-2240-client-merges-its-declared-shard-alone.md).
That entry delivered the client's declaration: the driver hands each
client the shard of its slot, and the client turned away every frame of
another shard. Three judges, none of whom wrote either side, ruled on 2
January 2027 that an older sentence of the public driver stands whole and
that the code comes to it:

> the route table of slots plus endpoints, in which the build held a
> place for each declared shard, holds a route for each shard announced
> where the endpoints announce no more undeclared shards than its spare
> places

The sentences of that entry that fall:

- "What ends is the route of a shard that no slot of the driver declares:
  a client of the driver creates none."
- Under "What this changes of earlier entries", that the sentences "The
  shards no slot declares share the spare places" and "The table refuses
  and counts the frames of each further one" of the entry of 2026-12-21
  hold "for a client that no driver built" alone. They hold again for a
  client of the driver.

Everything else of that entry stands, read so: where it says that a
client of the driver turns away the frames of "another shard", that
holds for a shard that another slot declares, and no longer for one that
no slot declares. An endpoint that announces the
shard of another slot raises no route of it: its READY is accepted, sets
its own slot's fault and reaches no route, its session is withheld for
its whole life, and an ownership frame of that shard is dropped and
counted. The slot's fault, the wire, the build's hold of a place for each
declared shard and the bound of `routes_needed` stand as they stood.

## The choice

The mark stands in the table and not in a list that each client holds.

Reason: the table is what the clients share, and the route that the rule
guards is the table's. Two drivers built over one table then keep each
other's declared shards, and the rule has one owner. A list in each
client would know the slots of its own driver alone, so an endpoint of
one driver could raise the route of a shard that a slot of the other
declares.

The mark takes the padding behind the slot's shard word, so a table
charges what it charged. A claim marks the place it finds as the place it
gives, and no mark is ever cleared. A refused claim marks nothing, as it
holds nothing.

## A session of an undeclared shard

Its READY binds the shard's route to its tenure in a spare place, and the
session is admitted by that route as the session of any shard is: its
responses are taken while the route is bound to its tenure. The driver's
READY check still sets the slot's fault, so the driver offers that
endpoint no request. Where no place is free the table refuses the frame
and counts it, the frame is dropped, and the driver turns on.

That admission ends in three ways:

- Another endpoint's READY binds the shard's route to a later tenure. The
  session's responses are then refused by the route, as for any shard.
- An owner of the slot's own shard answers at the endpoint. Its READY
  replaces the session, and the session table refuses what the former
  one still sends.
- A later build over the same table declares the shard. From its claim on
  the shard is another slot's for that endpoint. Each response and each
  request asks `merges` again (`routed` and `routable` of the client), so
  the session is refused from the next frame on, and the poll that
  follows withholds it for its life.

A place belongs to its shard for the table's life and to no session. A
rekey ends each session and frees no place.

## What a later build finds

A claim leaves a route as it finds it: "A shard that has one, held or
with a route, keeps it as it stands" (`route.rs`). So a route that an
endpoint raised while no slot declared its shard stands when a later
build declares that shard, and the owner that the later slot declares
serves only at or above that tenure. From the claim on, no frame of
another slot's endpoint changes it.

## Limits

- The mark is read without the table's lock. A client on the thread of a
  build, or on one started behind it, reads each mark of that build. A
  client on another thread that races a build reads the mark or reads
  none, as a frame ahead of that build finds none.
- `routed` and `routable` gain one comparison of two shard numbers for a
  session of the client's own shard, and one read of the table's mark for
  a session of any other shard. Nothing was measured.
- A client that no driver built holds no declaration and hands the table
  every frame, a declared shard's among them, as before.
- The hosted runtime takes one slot, so no second slot's shard stands
  there, and its cases read nothing of the route table.
