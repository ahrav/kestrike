# 2027-01-01. The census slot of an exit under another shard's name leaves behind two settled omissions

Behind the gone mark of the exit of a shard's own candidate from a volume
whose record names another shard, the shard's census slot stays on the
candidate until two listings of the volume, a settle period apart, omit
the gone entry's instance (OMISSION-SETTLED, `ZoneLoop::settle` in
`crates/kestrike/src/failover/zone_loop/reclaim.rs`):

- A survey's whole, timely listing that omits the instance is the first
  omission. The next such survey dates it, since that survey's time lies
  behind the first listing's read. The slot may leave at the first such
  survey `detach_settle_us` or more behind that date.
- A survey or a step whose listing shows the instance, comes late or
  does not read whole starts the count again, as it starts the gone
  mark's own pair of listings again.
- The two listings that carried the gone mark count: a gone write of the
  loop brings the date of its own first listing. So an exit whose
  instance no listing shows again frees its slot on the tick it did.

The loop hands the settled instances to the plan and to
`Reconciler::release` in the tick's view (`ZoneView::settled`), and
`relists` of `crates/kestrike/src/failover/zone_loop/plan.rs`, which
both ask, reads an instance that is not settled as one that is listed.

The count stands in the survey's memory (`plan::Memory`) and not in the
loop's kept listings (`Clean`), which carry the gone mark's own pair:
`ZoneLoop::forget` drops a kept listing once its entry reads gone, and a
release step alone makes one, so the other form would have changed what
`forget` keeps for every volume and let a survey make a kept listing.
The three places that set a kept listing back set this count back as
well, by the same test: `ZoneLoop::saw` at a step's listing that shows
the instance or holds an identifier that is no instance ID,
`ZoneLoop::unread` at a listing that does not read or comes late, and
`ZoneLoop::none_listed` at a survey with no whole volume listing. A
survey's own listing sets the count back in `ZoneLoop::settle`, where it
sets a kept listing back in `ZoneLoop::forget_sighted`.

Reason: the detach of an instance that lists again behind the gone mark
is proved by the shard's slot on the host. The plan kept that slot only
while a survey listed the instance, late or unread. One timely listing
that omits an instance that is attached still, as an eventually
consistent listing can, released the slot, and the next listing that
showed the instance planned no detach under the name. The gone mark
asks two settled omissions; the release of the slot that proves the
detach asked one.

This replaces three sentences of the entry of 2026-12-27 in
[Decisions](../DECISIONS.md) that opens "Behind the gone mark of the exit
under another shard's name, the shard's census slot stays on a lost
candidate until a survey's timely listing of the volume omits the gone
entry's instance": that the first survey whose timely listing omits the
instance ends the hold; that the rule keeps no record, so a successor
loop holds the slot by its own listing alone; and its limit that one
timely listing that omits an attached instance ends the hold. The count
is the loop's memory, and a successor loop counts anew from its own
listings. The rest of that entry stands, and so does the entry of
2026-12-28 on `Reconciler::release`, which takes the same reading.

Cost, the new limit: where a listing showed the instance behind the gone
mark, or the loop holds no count of its own, as a successor loop and a
loop behind another writer's gone mark do, the slot leaves one settle
period and one tick later than it did, the tick being the survey that
dates the first omission. It counts under the zone's caps for that time.

Limits:

- A shard that the directory leaves out keeps the rule of one omission.
  The loop counts for a shard of the directory alone, and the census
  entry of a shard outside it must still be able to leave.
- The first omission may stand at the first survey behind the detach's
  return. It waits no settle period behind that return, as the gone
  mark's first listing does.
- An instance that is attached again between a survey whose listing
  omits it and that survey's release step leaves the slot released, as
  before: the release reads the survey.

The cases stand in
`crates/kestrike/src/failover/zone_loop_tests/relisted_slot.rs`:
`one_listing_that_omits_an_attached_instance_keeps_the_slot_and_its_detach_is_sent_again`,
and four cases that state the release's new tick.
