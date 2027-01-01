# 2027-01-01. An INVALIDATED takes part in its peer's pacing turn, and the owner's reply cursor does not yield behind a send that took nothing

- In `ServeCore` (`crates/kestrike/src/net/serve.rs`) an INVALIDATED takes
  part in its peer's pacing turn as a PARKED answer does. Reason: the owner
  keeps one that a full ring refused and offers it again behind each send,
  so a backlog of them took every token ahead of the peer's ready frame.
- Behind a prefix of replies alone, in a batch that held no answer, a request
  frame that the send left leads the next poll on its own account only where
  its peer has no INVALIDATED among the frames the send left. The other side,
  that another peer's frame still leads, is held by
  `kept_answers_and_another_peer_s_data_share_a_transport_that_takes_one_datagram_a_turn`.
- That rule sets one fact for the whole poll, and an INVALIDATED has no turn
  of its own, as an answer has none: where another peer's frame leads, the
  next poll stages requests first, and a request frame of the INVALIDATED's
  peer is staged ahead of it too. The wait is bounded: the INVALIDATED leads
  the next poll that stages replies first. An order by peer is not taken: it
  is a change of another size, and no invariant is broken.
- An ERROR reply, a replay and a PUT reply stay outside the turn: each
  answers one frame of the peer, so the owner refills no backlog of them;
  `crates/kestrike/src/net/read_answer_tests.rs` holds that rule.
- The reply cursor does not yield behind a send that took nothing. Reason,
  a walk with the yield: A and B each have a reply queued, and the
  transport takes one frame in each odd poll and none in each even one, for
  no peer's cause. Poll 1 stages A, B and takes A; poll 2 stages B, A and
  takes none, and the yield moves the cursor to A; poll 3 stages A, B and
  takes A. B never leaves; without the yield B leaves in poll 3.
- The sender sees a count and no cause, so a transport that stops at one
  destination holds back the other peers' replies; that and the data
  round's cursor are left to a change of its own, in which the transport
  says why a take was short. The burst transport stops for no destination.

This replaces no decision.
