# 2027-01-01. A status word the zone listing does not know reads as no value, and the row lists

The zone's volume listing and its instance listing cover every volume
and every instance of the account in the zone that EC2 shows to the
account's list calls, of whichever workload. A volume status or an
instance status check whose text is outside EC2's documented words, in
another letter case or with a space at its edge included, gives no value
(`volume_status` in `crates/kestrike-aws/src/ec2/volumes.rs`,
`status_check` in `crates/kestrike-aws/src/ec2/instances.rs`). A check
reads as `insufficient-data`. A volume status reads as
`VolumeStatus::UnknownWord`, which every judgement of a health takes as
it takes `insufficient-data`. An otherwise valid row lists, and so does
every other row of the listing. One thing stays as it was: a shard
chooses no attached disk with no record whose own status is such a word,
and steps onto none under it.

## The old rule, superseded

The adapter's text said: "a state or status outside the documented
values" and, for an instance, "a state or check outside the documented
values" make "the view `Unlisted`". For a status and for a check this
entry supersedes that rule. For a state it stands.

Reason: the rule contradicts the promise that a lost host or a lost
volume is replaced. One such row of a volume or an instance that no
shard uses took its whole listing away, until the row changed or a new
build ran. Without the volume listing no volume of the zone has a
health, so the loop reads no volume lost and begins no replacement for
one. Without the instance listing each host that is not retired reads
neither live nor lost, so the loop begins no move off a lost one. Each
listing takes its own evidence with it and no more: the other still
reads, a shard of reach `Instance` whose bound instance ended moves with
no volume listing, a receipt that carries the mark of a proved loss needs
no fresh proof, and a retired host reads lost without either. EC2 can
add a word at any time.

## The attached disk under such a word

Where the replacement is an attached disk, the choice of the disk, the
record of its attach and the step onto it read the disk's state and its
attachment (`unfit` in
`crates/kestrike/src/failover/zone_loop/succession.rs`). These say where
a disk is and not whether it serves, and a new word can say that it does
not. The refused listing stopped the choice of a disk with no record,
the record and the step, so for the one disk that carries the word they
stay stopped: it is not chosen and the next disk that fits is, its
attach gets no record, and the shard does not step onto it. The wait
ends with the word. The refusal is the one of a disk in state `error`,
phase by phase. At `Open` and at `Issued`, another disk that fits is
taken, which leaves the shard's row no blocker; with none, the step
answers `NoDisk::Unfit` and the row reads `NoEligibleHost`. At `Created`
the step answers `NoDisk::Failed` and the row reads `NoEligibleHost`. A
receipt at `Open` holds no unit of `replacements_inflight_max`. One at
`Issued` or at `Created` leaves its unit to another shard while it waits
under either answer, as every receipt does whose disk cannot be taken.
It keeps the unit where a wait that the step reads first answers in the
word's place: a record that did not read, or at `Created` a host that
does not read live. So a word that stays on one disk does not by itself
keep the zone's units. Once the
word goes, the receipt takes a unit anew ahead of its next step and
waits while none is free (`grant_replacements` in
`crates/kestrike/src/failover/zone_loop/plan.rs`), so the bound holds. A
disk whose record this shard's own create left is still taken at
`Issued`, as it was under a refused listing, and waits at `Created`
ahead of its attach record. Under
`insufficient-data` and with no status row all three go on, as before
this decision.

## Why no value is safe

The invariant: a whole listing leaves out no volume and no instance that
its own rows name. The row is otherwise valid: it is present and its ID
reads, and one word of it is unknown. A row of the volume status listing
whose volume the volume listing leaves out names no listed volume, and
it drops under every word. The value the word takes makes nothing live
and nothing lost. A host reads live by its own fresh report, and a check
helps to make a host lost only where it reads `impaired`. A volume with
this status has no health in every state but `error`, and in state
`error` the state decides under every status.

What stays refused, each with its whole listing: a row with no status or
a blank one, a state outside the documented words, an ID that does not
read, two rows of one volume or instance that differ, and a row that
names another zone. The words of two rows are compared as the replies
give them, ahead of the value they take. So an unknown word beside
`insufficient-data`, and two unknown words that differ, refuse the
listing as an unknown word beside `ok` does. The line of a refused row
now ends with the row's ID field where that field reads as 1 to 64 ASCII
letters, digits or hyphens. A reply is outside text, so no other text of
a row goes into the line.

## What it costs

A cache volume under a word that means a fault reads as a volume with no
value: the word gives it no health and is no impairment. An isolated
loss of another shard whose judgement counts that volume waits while the
word stands, as it does for a volume whose first check has not run.

Beside a receipt of a `Shared` shard that reads `Issued`, a listed
volume that no record names leaves the view of every other shard
incomplete under such a word, whatever its tags say and of whichever
workload it is, since that shard's create can have made it (`look_up` in
`crates/kestrike/src/failover/zone_loop/observe.rs`). Each decision of
those shards that needs a complete view then waits, an isolated loss
among them. It does so under `insufficient-data` as well. A lost tenure
of reach `Instance` that a terminated instance proves needs no such
view. That volume is in no count of `part.volumes.unknown`, since no
record names it, so this wait alone raises no ticket.

An enrollment of the volume's own shard that has a step to take waits
too. A counted volume in a state other than `error` whose word stays
raises the ticket `volume-unjudged` once 36 accepted statuses in a row
count a volume.

The rejection of a created replacement comes ahead of the gate that asks
for `Available` in two cases: the loop retries a rejection that it has
made already, or the
shard leaves its volume by a sealed exit and the spare that its record
names reads retired in a record of its own
(`crates/kestrike/src/failover/zone_loop/replace.rs`). A new mismatch of
the volume's attachment is read behind that gate, so under such a word
it waits.

`verdict` prints `UnknownWord` for such a volume, a fifth word in its
lines, and not the word that EC2 gave.

## Rejected

- One value for an unknown word and for `insufficient-data`. Nothing
  could then keep an attached disk under an unknown word from a shard
  and let one go on whose first check has not run.
- The refusal of the whole listing kept beside it. It withholds the
  replacement of a volume in state `error` and the life that a fresh
  report shows, both of which stand whatever the word says.
