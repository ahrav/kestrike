# 2027-01-02. An owner's published `pending` leaves out an upload that waits for its client alone, and each GET parked behind it

An owner's status counts in `pending` what the entry of 2026-12-21 in
[the decision record](../DECISIONS.md) that opens "The owner's status counts in
`io`" names, less two kinds of live request: an upload that waits for its client
alone, and each GET parked behind such an upload (`Owner::awaiting_clients` in
`crates/kestrike/src/net/owner.rs`). An upload waits for its client alone where
it was granted and its PREPARE has not come, or where its fill took every
fragment ahead of one that has not come. An upload that waits for room, for the
journal, for its class, for a write command, for a write or for a fragment's
check stays counted. While the owner holds a reply that no send has taken, every
live request stays counted.

This narrows that entry for these two kinds of request. Each other sentence of it
stands.

Reason: a peer's failure detector reads a heartbeat with work pending and flat
counts as a stalled window. An owner whose one live request was an upload that
its client had not gone on with read `Dead`, with the failure `Gray`, at the
fourth window, though no work of its own stood still
(`host::agent_composed_tests::a_put_that_waits_on_its_client_alone_reads_no_stall_at_the_standby`).

What this gives up:

- Where such an owner's own work stands still as well, its peers see the stall
  only once a request stands that waits for the owner.
- An owner cannot tell a client that sent nothing from a fragment that its own
  receive path lost, nor from a grant or an answer that its transport took and
  that never reached the client. An owner that takes no frame in the middle of
  an upload, or whose frames are lost behind its transport, reads idle, where
  its peers read it as stalled before.
