# 2027-01-01. An INVALIDATED takes part in its peer's pacing turn, and the owner's reply cursor does not yield behind a send that took nothing

- In `ServeCore` (`crates/kestrike/src/net/serve.rs`) an INVALIDATED takes
  part in its peer's pacing turn as a PARKED answer does. Reason: the owner
  keeps those that a full ring refused and offers them again.
- Behind a prefix of replies alone, in a batch that held no answer, a request
  frame that the send left has the next poll stage requests first, unless
  the send left an INVALIDATED of that frame's peer too.
  `a_request_frame_of_a_peer_none_of_whose_invalidated_the_send_left_leads_the_next_poll`
  of `crates/kestrike/src/net/owner_reply_round_tests.rs` holds that the
  rule reads by peer.
- An ERROR reply, a replay and a PUT reply stay outside the turn. For an
  ERROR reply that refuses a request,
  `a_refusal_ahead_of_an_answer_leaves_the_request_frame_owed_its_token` of
  `crates/kestrike/src/net/read_answer_tests.rs` holds it, and for a replay
  and a PUT reply it stands by the code alone (`ServeCore::stage_reply` and
  the walk of `ServeCore::settle`).
- The reply cursor does not yield behind a send that took nothing.
  `a_reply_that_led_a_send_that_took_nothing_keeps_the_first_place` of
  `crates/kestrike/src/net/owner_reply_round_tests.rs` holds it.

This replaces no decision.
