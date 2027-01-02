# 2026-12-31. A listing handed to the reconciler carries two readings, and the reconciler proves the settle rule by its own check

A listing handed to `Reconciler::mark_deposed`,
`Reconciler::release_attach` or `Reconciler::flip_to` carries two
readings of the caller's clock. `Listing`, in
`crates/kestrike/src/failover/reconcile.rs`, holds `from`, the start of
the survey whose tick read the listing, and `until`: for the first
listing a reading at or behind its read, and for the later listing its
own survey's start again, no bound from above, which no step reads.
The steps' one check, `settled`, holds
`Settle::requested` to the first listing's `from` and the first
listing's `until` to the second listing's `from`, each by the settle
time. It is directed, so the three steps refuse a pair handed later
first, which they took in either order, and it refuses a first listing
whose `until` lies below its `from`.

Reason: the one reading that the zone loop handed bounds a kept
listing's read from above and proves nothing about its gap to the
request. The reconciler's own proof of that gap rested on the loop's
stop ahead of each keep, which made one invariant with two owners. The
loop's stops stay as a saving: each spares the keep of a listing that
the reconciler would refuse later.

This adds to the entry of 2026-12-29 under "Recovery" in
[Decisions](../DECISIONS.md), the entry that opens "A loss flip's fence
dates its first clean listing by the next survey". The next survey's date
and the wait measured from it are unchanged. That entry's first sentence
reads: "`ZoneLoop::fence` keeps the first clean listing of the displaced
volume with no time, the start of the loop's next survey gives it that
survey's time (`Fencing::stamp`), and the fence settles at a clean step
whose survey's time is `detach_settle_us` or more behind it." [NOT KEPT,
"with no time" alone: the loop keeps the keeping survey's start beside the
listing until the next survey gives the date; the case is
`flip_to_refuses_a_first_listing_started_inside_the_settle_time_under_a_late_upper_bound`.]
