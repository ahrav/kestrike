# 2027-01-01. A listed volume with no record holds another shard's loss back only where a create can have made it

While the receipt of one `Shared` shard reads `Issued`, its create may
have made a volume that no record names yet. So on a survey that looks
up a volume with no record, one that the listing does not show in good
health, beside such an issuer that the loop knows, the view of every
other shard is incomplete, and an isolated loss of such a shard waits.
The issuer's own view stays complete while it is the one issuer and its
receipt is of a later generation than its shard record; beside a second
one the view of each is incomplete. That holds now only where the
volume's row of the zone listing shows the layout tag, or tags that
cannot be read (`look_up` in
`crates/kestrike/src/failover/zone_loop/observe.rs`,
`ListedVolume::layout` in `zone_loop/sources.rs`). A volume that carries
no such tag counts as another workload's, as it does beside no receipt.

Reason: the zone listing holds the volumes of every workload of the
account that EC2 shows to its list calls. Beside such a receipt, a
volume of another workload that did not list in good health, as one
whose first status check has not run, kept an isolated loss of each
other shard of the zone undecided, and so its replacement unplanned, for
as long as such a volume stood or a new one came.

The invariant: a volume that an unanswered create made is not overlooked
when losses are counted, on each survey whose listing shows it with its
tag, while the loop knows the issuer. The loop knows each issuer that
the directory lists, and one that has left it where the loop last read
its receipt as `Open` or `Issued`; a loop that starts behind that knows
nothing of it. `create` of `crates/kestrike-aws/src/ec2/actions.rs` is
the one sender of `CreateVolume`, and it sends the token tag and the
layout tag in the same request, so no create of the reconciler makes a
volume without them. A tag that states no layout counts as the tag, and
so do tags of which one item cannot be read, since it can hide the tag.

Limits:

- **The listing's delay.** EC2 can show a new volume late. The rule was
  open before to a volume that the listing does not show yet, and it
  stays so. A row that shows ahead of its tags now reads the same way,
  as no volume of ours, until the tags show. The loop reads the tag anew
  on each survey, so a row that a later listing shows with no tag reads
  that way again. How soon behind a create EC2 shows either is not
  measured here. For as long as the listing shows that volume with no
  tag, it counts for nothing: another shard's loss can be confirmed, and
  its whole replacement taken up to the flip, while two volumes are
  lost.
- **What the budget holds.** While the budget charges the issued
  receipt, the receipt holds one unit of `replacements_inflight_max`,
  and at 1, the default, a fresh replacement of another shard gets no
  unit. The budget charges nothing for a receipt whose shard has flipped
  to a spare in the meantime or has left the directory, for a held one,
  and for one of an unfenced exit that has ended or whose evidence does
  not read (`replacements` in `zone_loop/plan.rs`). The other shard's
  replacement then gets the unit, at 1 as well.
- **What a late tag holds.** An isolated loss waits for a run of at
  least two complete views on consecutive ticks. The create, the attach,
  the spare naming and the loss fence each read that run again, and
  behind the fence the flip needs a complete view. So a tag that shows
  inside the run or between two of these steps, while the loop knows the
  issuer and its receipt still reads `Issued`, holds what is left for as
  long as the listing shows it. An issued receipt can still settle by
  its read on an incomplete view. A tag that shows behind a step takes
  that step back in no case. What it costs: a replacement begun inside a
  wider fault, of a volume that is lost itself. It costs no byte and no
  object.
- **A tag taken off.** A person or a program that may change the
  volume's tags can take the tag off. The volume then reads as in the
  limit above. Nothing of the reconciler takes it off.
- **A second fleet.** A volume that another store's reconciler made in
  the same zone of the account carries the tag and has no record here,
  so it still holds the loss back.

Rejected: a rule by the token tag. The listing hands the loop no token,
and the layout tag goes out in the same request.
