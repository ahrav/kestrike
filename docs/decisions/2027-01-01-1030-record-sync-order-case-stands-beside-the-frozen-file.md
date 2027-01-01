# The case of the record sync's order stands beside `publishes_nomination_only`

On 2027-01-01 we chose to hold one property of the detector's record
sync in a case of its own,
`a_sync_in_another_order_keeps_each_publication_with_its_shard` of
`crates/kestrike/src/failover/detect_attempt_tests.rs`, and to leave
`publishes_nomination_only` of
`crates/kestrike/src/failover/detect_host_tests.rs` as it stands. The
property: a sync that lists its records in another order keeps each
target's publication with its shard.

Reason: the case swaps a published and a pending shard that share their
`(g, owner, E)`, and the plan was to add that swap to
`publishes_nomination_only`. That case's file stands under
`frozen_paths` of `verification/recovery-and-handoff/project.yaml`. The
new case builds the same records, the same swap and the same assertion
in the module `attempt` of the same test tree, which holds the cases of
what a sync keeps when its records change.

- The new case rejects a lookup that accepts the target at the place it
  tries on its `(g, owner, E)`, with no comparison of its shard.
  `publishes_nomination_only` passes that lookup as it stands.
- `publishes_nomination_only` as it stands rejects a lookup that accepts
  the place it tries with no comparison at all.
