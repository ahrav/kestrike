# 2027-01-01. A status word the zone listing does not know reads as no value, and the row lists

The zone's volume listing and its instance listing cover every volume
and every instance of the account in the zone that EC2 shows to the
account's list calls, of whichever workload. A volume status or an
instance status check whose text is outside EC2's documented words, in
another letter case or with a space at its edge included, reads as
`insufficient-data` (`volume_status` in
`crates/kestrike-aws/src/ec2/volumes.rs`, `status_check` in
`crates/kestrike-aws/src/ec2/instances.rs`). The row and every other row
of the listing stay.

Reason: one such row of a volume or an instance that no shard uses took
its whole listing away, until the row changed or a new build ran. Without
the volume listing no volume of the zone has a health, so the loop reads
none lost and plans no replacement for one. Without the instance listing
each host that is not retired reads neither live nor lost, so the loop
plans no move off a lost one. The other listing still reads. EC2 can add
a word at any time.

The invariant: a whole listing leaves out no volume and no instance that
its own rows name. The row is present and its ID reads; one word of it is
unknown. A row of the volume status listing whose volume the volume
listing leaves out names no listed volume, and it drops under every word.
The value the word takes makes nothing live and nothing lost. A host
reads live by its own fresh report, and a check helps to make a host lost
only where it reads `impaired`.
A volume with this status has no health in every state but `error`, and
in state `error` the state decides under every status.

What stays refused, each with its whole listing: a row with no status
or a blank one, a state outside the documented words, an ID that does
not read, two rows of one volume or instance whose values differ as the
adapter reads them, and a row that names another zone. The line of a
refused row now ends with the row's ID field where that field reads as 1
to 64 ASCII letters, digits or hyphens. A reply is outside text, so no
other text of a row goes into the line.

What it costs: a cache volume under a word that means a fault reads as
a volume with no value. An isolated loss of another shard whose judgement
counts that volume waits while the word stands, as it does for a volume
whose first check has not run. An enrollment of the volume's own shard
waits too, and a counted volume in a state other than `error` whose word
stays raises the ticket `volume-unjudged`. Two rows
of one volume, one with an unknown word and one with
`insufficient-data`, are equal and list. The output of `verdict` prints
`InsufficientData` for such a volume and does not show the word.

Limit: not every step of a replacement asks for a health. Where the
replacement is an attached disk, the record of its attach and the step
onto the new disk, and the choice of the disk ahead of both, ask for the
disk's state and its attachment alone (`unfit` in
`crates/kestrike/src/failover/zone_loop/succession.rs`). They go on over
a disk that reads `insufficient-data`, as they did before this decision,
and so they go on over a disk with an unknown word as well. The refused
listing held them.

Rejected: a value of its own for an unknown word. Each judgement would
treat it as it treats `insufficient-data`. Beside a row with
`insufficient-data` a row with such a value would be a second form of the
volume and refuse the listing, and `verdict` would print another status,
unless both read the two values as one.
