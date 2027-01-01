# 2027-01-01. A listed volume with no record holds another shard's loss back only where a create can have made it

While one shard's receipt reads `Issued`, its create may have made a
volume that no record names yet. So a looked-up volume with no record,
one that the listing does not show in good health, leaves the view of
every other shard incomplete, and an isolated loss of such a shard
waits. The issuer's own view stays complete while it is the one issuer;
beside a second one the view of each is incomplete. That holds now only
where the volume's row of the zone listing shows the layout tag, or tags
that cannot be read (`look_up` in
`crates/kestrike/src/failover/zone_loop/observe.rs`,
`ListedVolume::layout` in `zone_loop/sources.rs`). A volume that carries
no such tag counts as another workload's, as it does beside no receipt.

Reason: the zone listing holds the volumes of every workload of the
account that EC2 shows to its list calls. A new volume of another
workload, one whose first status check has not run, kept an isolated loss
of each other shard of the zone undecided, and so its replacement
unplanned, for as long as such a volume stood or a new one came.

The invariant: a volume that an unanswered create made is not
overlooked when losses are counted, from the first listing that shows it
with its tag. `create` of `crates/kestrike-aws/src/ec2/actions.rs` is the
one sender of `CreateVolume`, and it sends the token tag and the layout
tag in the same request, so no create of the reconciler makes a volume
without them. A tag that states no layout counts as the tag, and so do
tags of which one item cannot be read, since it can hide the tag.

Limits:

- **The listing's delay.** EC2 can show a new volume late. The rule was
  open before to a volume that the listing does not show yet, and it
  stays so. A row that shows ahead of its tags now reads the same way,
  as no volume of ours, until the tags show. How soon behind a create
  EC2 shows either is not measured here. For as long as the listing shows
  that volume with no tag, it counts for nothing: another shard's loss
  can be confirmed, and its whole replacement taken up to the flip, while
  two volumes are lost. The issued receipt holds one unit of
  `replacements_inflight_max`. At 1, the default, the other shard's
  replacement starts no step while that receipt holds the unit, so the
  steps need a zone that may run two replacements at once. An isolated
  loss waits for a run of at least two complete views on consecutive
  ticks, and the create, the attach, the spare naming and the flip each
  read that run again. So a tag that shows inside the run or between two
  of these steps, while the receipt still reads `Issued`, holds what is
  left. A tag that shows behind a step takes that step back in no case.
  What it costs: a replacement begun inside a wider fault, of a volume
  that is lost itself. It costs no byte and no object.
- **A tag taken off.** A person or a program that may change the
  volume's tags can take the tag off. The volume then reads as in the
  limit above. Nothing of the reconciler takes it off.
- **A second fleet.** A volume that another store's reconciler made in
  the same zone of the account carries the tag and has no record here,
  so it still holds the loss back.

Rejected: a rule by the token tag. The listing hands the loop no token,
and the layout tag goes out in the same request.
