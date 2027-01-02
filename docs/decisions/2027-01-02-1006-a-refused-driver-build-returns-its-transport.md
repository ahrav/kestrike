# 2027-01-02. A refused build of the request driver returns the transport it was given

`Driver::new` of `crates/kestrike/src/net/driver/mod.rs` returns
`Result<Self, DriverRefusal<D>>`. `DriverRefusal<D>`, of
`crates/kestrike/src/net/driver/config.rs`, is one `must_use` struct in the
form of `ClientRefusal`: it holds the `DriverError` and the transport, both
open to the caller. Its `Debug` prints the error alone, as `DriverError`
prints it, under no bound on the transport's type. Every refusal of the
build returns the transport, the driver's own refusals and a client's alike.

This replaces three statements of the entry of 2026-12-26 in
[Decisions](../DECISIONS.md) that opens "A refused client initialization
returns the transport it was given": the words of its heading "and the
request driver's refused build still drops its own", the sentence that
`Driver::new` "reads the cause out of the client's refusal and hands nothing
back", and its last sentence, "A caller that passes the driver an owned
transport loses it at a refused build, and the tree holds none outside
tests." That entry stays as written, and everything else in it stands.

Reason: the change that made a refused client initialization return its
transport promised the same of the request driver's constructor, "its own
refusals and the client's", and that part was set aside for its cost with no
proof that it could not be kept. A promise is not set aside for its cost. A
caller that gives the driver an owned transport, which can hold a started
port, keeps it behind a refusal, and with it the port's stop, the proof the
pools' release asks and the registration's undo.

**How the transport moves.** It moves to exactly one of the driver and the
refusal, and no path of the build forgets it or drops it.

- The shape checks and the driver's own debit run ahead of the hub's making
  and read nothing of the transport. A refusal among them returns it as it
  was given.
- Behind the hub's making, a request table's charge, a client's own refusal,
  the nonce's and the claim's leave through one exit. That exit drops the
  clients built so far, each with its port of the hub, and then takes the
  transport out of the hub by `Hub::into_transport`, the act by which
  `Driver::close` gives it out. A port is made at one place and comes back
  inside the built client or inside that client's refusal, which is read to
  its cause where the port drops, so no port stands when the hub is asked.
  A port that did stand would be a fault of the build: the hub then gives
  nothing out and panics, as it does for a driver's close.
- The checks keep their order and their kinds, the fill is called as before,
  the staged budget is committed on success alone, and the claim of the route
  table stays the build's last refusal.
- A build that unwinds, as under a fill that panics, returns nothing, and
  the build catches no unwind. The transport then drops in the unwind, once,
  as it did before this change.

**A type of the driver's own.** One generic refusal for the client and the
driver would have one shape, and it would change the error type of
`Client::initialize`, an item of the engine's client that the hosted client's
specification lets change for the client's own refusal alone. So the driver
has its own type beside `DriverError`, in the words of `ClientRefusal`.

**What its `Debug` prints.** `ClientRefusal` prints its own name around the
error. `DriverRefusal` prints the error as `DriverError` prints it and
nothing else, so an `expect` or an `unwrap` on a refused build panics with
the message it had while the build returned the bare error. A standing case
that expects such a message, as
`net::put_tests::two_cells_that_declare_one_shard_are_refused_at_the_drivers_build`
does, passes unchanged.

**The hosted start.** `serve` of `crates/kestrike/src/native/hosted/runtime.rs`
lends the driver a shared borrow of its loan and keeps the loan in its own
frame, as THE TRANSPORT IS ON LOAN of that module states. A refused build
hands that borrow back and no more. The start does with it what it does with
a loan no driver holds: nothing, and the port goes to the ordered release as
before. No outcome, error or custody of a start changes.

**The cases.**
`net::driver_tests::owners::a_refused_build_returns_the_transport_it_was_given_whichever_check_refuses`
builds each refusal over a transport that counts its drops in a cell of the
row's own. It asks the cause whole, that the refusal holds the transport the
row gave, that the transport has not dropped while the refusal lives, and
that the transport drops once, where the row drops the refusal. Its rows
reach every kind of `DriverError` on both sides of the hub's making.
`net::driver_tests::owners::a_build_that_unwinds_drops_its_transport_once`
holds the unwind: a fill that panics at its first draw and at its second
leaves one drop of the transport each time.
