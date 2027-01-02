# 2027-01-01. An INVALIDATED takes part in its peer's pacing turn, and the owner's reply cursor does not yield behind a send that took nothing

- In `ServeCore` (`crates/kestrike/src/net/serve.rs`) an INVALIDATED takes
  part in its peer's pacing turn as a PARKED answer does. Reason: the owner
  keeps one that a full ring refused and offers it again behind each send,
  so a backlog of them could take every token ahead of the peer's ready
  frame.
- Behind a prefix of replies alone, in a batch that held no answer, a request
  frame that the send left leads the next poll on its own account only where
  its peer has no INVALIDATED among the frames the send left; a frame that
  is owed its peer's next token has that poll stage requests first apart
  from this rule. The other side, that a frame of a peer with no INVALIDATED
  among those frames still leads past another peer's INVALIDATED that the
  send left, is held by
  `a_request_frame_of_a_peer_none_of_whose_invalidated_the_send_left_leads_the_next_poll`
  of `crates/kestrike/src/net/owner_reply_round_tests.rs`: the send takes an
  ERROR alone and leaves peer 1's INVALIDATED and a DATA of each peer, and
  peer 0's DATA leaves in the next poll.
- That rule sets one fact for the whole poll, and an INVALIDATED has no turn
  of its own, as an answer has none: where another peer's frame leads, the
  next poll stages requests first, and a request frame of the INVALIDATED's
  peer is staged ahead of it too. No bound on the INVALIDATED's wait is
  stated. In the history of the case named above, two peers and a transport
  that takes one datagram a poll, it waits one poll and leaves in the next,
  which stages replies first. A poll that stages replies first begins its reply
  rounds at the earliest reply that the last send left, so the rounds come
  to an older reply of another peer among those frames ahead of the
  INVALIDATED. An order by peer is not taken: it is a change of another
  size, and no invariant is broken.
- An ERROR reply, a replay and a PUT reply stay outside the turn: each
  answers one frame of the peer, so the owner refills no backlog of them.
  For an ERROR reply that refuses a request,
  `a_refusal_ahead_of_an_answer_leaves_the_request_frame_owed_its_token` of
  `crates/kestrike/src/net/read_answer_tests.rs` holds it: the refusal takes
  the token behind an answer's, and the request frame stays owed the next.
  For a replay and a PUT reply the code alone says it:
  `ServeCore::stage_reply` and the walk of `ServeCore::settle` test a reply
  for a PARKED answer or an INVALIDATED and treat each other kind alike.
- The reply cursor does not yield behind a send that took nothing. Reason,
  a walk with the yield: A and B each have a reply queued, and the
  transport takes one frame in each odd poll and none in each even one, for
  no peer's cause. Poll 1 stages A, B and takes A; poll 2 stages B, A and
  takes none, and the yield moves the cursor to A; poll 3 stages A, B and
  takes A. B never leaves; without the yield B leaves in poll 3.
- The sender sees a count and no cause, so a transport that stops at one
  destination holds back the other peers' replies while that destination's
  reply leads; that and the data
  round's cursor are left to a change of its own, in which the transport
  says why a take was short. The burst transport stops for no destination.

This replaces no decision.
