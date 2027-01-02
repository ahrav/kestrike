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
new case stands in the module `attempt` of the same test tree, which
holds the cases of what a sync keeps when its records change.

What the new case has of the planned one, and what it has not:

- Alike: the property, and the swap of published shard 1 with pending
  shard 5, which share their `(g, owner, E)`, in a list of six records
  of one owner.
- Not alike: `publishes_nomination_only` holds two further records that
  are no target of the observer and runs under a changed bound, and the
  planned assertion asked the first published nomination alone. The new
  case holds the six targets alone under the detector's test bounds,
  asks all four earlier nominations behind the sync, and asks the shards
  the next tick publishes by a literal list.
- On 2027-01-02 the case gained a second row, in which shard 1 changes
  places with pending shard 6, so the order of the two pending shards
  turns and the next tick publishes shard 6 ahead of shard 5. The first
  row leaves the pending shards in their old order.

What the cases reject:

- The first row rejects a lookup that accepts the target at the place it
  tries on its `(g, owner, E)`, with no comparison of its shard.
  `publishes_nomination_only` passes that lookup as it stands.
- The second row rejects a sync that keeps the old order of its targets
  where the new list holds the same shards. The first row passes it.
- `publishes_nomination_only` as it stands rejects a lookup that accepts
  the place it tries with no comparison at all.
