# 2027-01-01. The owner's reply cursor yields behind a send that took nothing, and an INVALIDATED takes part in its peer's pacing turn

Both rules stand in `crates/kestrike/src/net/serve.rs`.

- `ServeCore::settle` moves the reply cursor to the peer behind the first
  reply's peer where the send took no frame of a batch that a reply led.
  Reason: a transport takes a prefix, so one destination that refused
  held back every other peer's replies while its own reply stood first.
- An INVALIDATED takes part in its peer's pacing turn as a PARKED answer
  does. Reason: the owner keeps an INVALIDATED that a full reply ring
  refused and offers it again behind each send, so under a slow pacer a
  backlog of them took every token ahead of the peer's ready request
  frame, with no new request of the peer.
- An ERROR reply, a replay and a PUT reply stay outside the turn. Reason:
  each answers one frame of the peer, so the owner refills no backlog of
  them, and `crates/kestrike/src/net/read_answer_tests.rs` holds that
  rule. Under a pacer slower than the plan's, such a reply can still take
  a token ahead of its peer's owed frame.
- The data round keeps its cursor at the earliest frame the send left.
  Its cursor is by request and carries the open burst, so its yield is a
  design of its own, left to a change of its own.

This replaces no decision.
