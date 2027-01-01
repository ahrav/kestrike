# 2027-01-01. A listed volume with no record holds another shard's loss back only where a create can have made it

While one shard's receipt reads `Issued`, its create may have made a
volume that no record names yet. So a looked-up volume with no record
leaves the view of every other shard incomplete, and an isolated loss
of such a shard waits. That holds now only where the volume's row of
the zone listing shows the layout tag, or tags that cannot be read
(`look_up` in `crates/kestrike/src/failover/zone_loop/observe.rs`,
`ListedVolume::layout` in `zone_loop/sources.rs`). A volume that carries
no such tag counts as another workload's, as it does beside no receipt.

Reason: the zone listing holds the volumes of every workload of the
account. A new volume of another workload, one whose first status check
has not run, kept each other shard of the zone without a replacement for
as long as such a volume stood or a new one came.

The invariant: a volume that an unanswered create made is not
overlooked when losses are counted. `create` of
`crates/kestrike-aws/src/ec2/actions.rs` is the one sender of
`CreateVolume`, and it sends the token tag and the layout tag in the
same request, so no create of the reconciler makes a volume without
them. A tag that states no layout counts as the tag, and so do tags of
which one item cannot be read, since it can hide the tag.

Limits:

- **The listing's delay.** EC2 can show a new volume late. The rule was
  open before to a volume that the listing does not show yet, and it
  stays so. A row that shows ahead of its tags now reads the same way,
  as no volume of ours, until the tags show. How soon behind a create
  EC2 shows either is not measured here. What protects the count in that
  time: an isolated loss waits for a run of at least two complete views
  on consecutive ticks, and the create, the attach, the spare naming and
  the flip each read that run again. A tag that shows inside the run or
  between two of these steps holds what is left.
- **A tag taken off.** A person or a program that may change the
  volume's tags can take the tag off. Nothing of the reconciler does.
- **A second fleet.** A volume that another store's reconciler made in
  the same zone of the account carries the tag and has no record here,
  so it still holds the loss back.

Rejected: a rule by the token tag. The listing hands the loop no token,
and the layout tag goes out in the same request.
