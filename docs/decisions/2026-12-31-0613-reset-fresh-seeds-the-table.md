# 2026-12-31. `reset --config FILE fresh` seeds a fresh volume's records in the table, and no other word seeds

Behind its reset and under the same owner lock, a lab build's
`reset --config FILE fresh` creates the volume's record with the layout
that a start plans and the record of shard 1 at generation 1 with the
configuration's own host as the owner (`lab_seed`, from
`crates/kestrike/src/host/owner_store.rs`). Ahead of the reset it holds
the host to the file: it refuses a file whose own host is another
instance than the host reads as, and mappings that are not this host's
from this boot. It sizes its coverage pages ahead of the lock and judges
the mappings under the lock, so a refused seed removes nothing. Behind a
seed that created nothing it holds the standing volume's record to its
shard and layout, and the host's live attach in it to its instance.

The seed's shard record states the mapping's reach, and a mapping of a
single reach is seeded only where the build's device acceptance serves
its kind. The table's records of a volume are the cell's to empty: a
reset sends the table nothing, and a seed cut between its two creates is
completed by no later seed.

The seed plans the configuration as a start with no record does
(`Plan::starting`). That plan is one owner's over the whole device, so it
refuses a configuration of several owners, whose run writes its ranges'
first records into the file store.

Reason: the seed binds the own host's first attach to an instance, so a
file copied from another host must not seed; and a refusal behind the
reset would leave a host with its local records gone and nothing seeded.

This replaces no decision.
