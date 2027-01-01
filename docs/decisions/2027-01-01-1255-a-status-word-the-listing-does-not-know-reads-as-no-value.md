# 2027-01-01. A status word the zone listing does not know reads as no value, and the row lists

The zone's volume listing and its instance listing cover every volume
and every instance of the account in the zone, of whichever workload.
A volume status or an instance status check whose text is outside EC2's
documented words, in another letter case or with a space at its edge
included, reads as `insufficient-data` (`volume_status` in
`crates/kestrike-aws/src/ec2/volumes.rs`, `status_check` in
`crates/kestrike-aws/src/ec2/instances.rs`). The row and every other row
of the listing stay.

Reason: one such row of a volume or an instance that no shard uses took
the whole listing away, and with it the failover of every shard of the
zone, until the row changed or a new build ran. EC2 can add a word at
any time.

The invariant: a whole listing leaves out no row it read. The row is
present and its ID reads; one word of it is unknown. The value it takes
makes nothing live and nothing lost. A host reads live by its own fresh
report, and a check helps to make a host lost only where it reads
`impaired`.
A volume with this status has no health in every state but `error`, and
in state `error` the state decides under every status.

What stays refused, each with the whole listing: a row with no status
or a blank one, a state outside the documented words, an ID that does
not read, two differing rows of one volume or instance, and a row that
names another zone. The line of a refused row now ends with the volume
ID or instance ID that the row holds, where that is at most 64 letters,
digits and hyphens. A reply is outside text, so no other text of it goes
into the line.

What it costs: a cache volume under a word that means a fault reads as
a volume with no value, so an isolated loss of another shard waits while
the word stands, as it does for a volume whose first check has not run. Two rows
of one volume, one with an unknown word and one with
`insufficient-data`, are equal and list. The output of `verdict` prints
`InsufficientData` for such a volume and does not show the word.

Rejected: a value of its own for an unknown word. Each reader would
treat it as it treats `insufficient-data`.
