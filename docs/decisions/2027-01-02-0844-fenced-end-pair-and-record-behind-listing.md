# 2027-01-02. The fenced end's two listings speak of one end, and a step sends by one read of the record behind its newest listing

Two rules of the zone loop hold it to what a listing of the provider can
show, since such a listing can answer from an older state. This entry
narrows two entries of `docs/DECISIONS.md` and replaces neither: the entry
of 2026-12-24 that opens "The takeover fence takes every displaced host of
the active volume's record", whose end went out on one listing, and the
entry of 2026-12-26 that opens "The takeover fence's mark waits for a
listing that shows the instance the named standby's live entry binds, and
the End keeps its rule". That entry keeps the one-list rule at the plan and
at the end's write, "a listing that reads whole and either shows the
standby's instance or omits the ending host's". The rule stays as it
stands for a listing that shows the standby's instance. For a listing
that shows neither instance the writer now asks more, as rule E says.
The code is `crates/kestrike/src/failover/zone_loop/reclaim.rs`
(END-SETTLED, RECORD-AFTER-LISTING), `zone_loop/actuate.rs`,
`zone_loop/replace.rs`, `zone_loop/plan.rs` and
`crates/kestrike/src/failover/reconcile.rs`.

## Rule E: the pair of listings that ends an owner speaks of one end

The takeover fence ends an owner's live attach on a listing that shows
the standby's instance, as before. On a listing that shows neither that
instance nor the one the end binds, it ends the attach only as the later
of two such listings whose reads stand `detach_settle_us` or more apart.
One listing that wrongly showed nobody used to end the attach of an owner
that was attached while the standby was attached nowhere.

The end step keeps the first such listing with no time in the loop's
store of kept listings, the next survey's start dates it, and the end
goes out at the first tick whose survey stands `detach_settle_us` or more
behind that date. A survey's time precedes its own reads, so two listings
of one call are never the pair. Until then the step waits `Settling` and
gives its write back.

The two listings speak of one end: one volume, one entry, one instance,
one target and one standby, whose nomination stood at each survey between
them. The loop holds the first listing by shard, volume and the entry's
sequence number, with the instance that the end would bind, the target
and the standby, and reuses it only where all of them are the step's own.
Each survey drops it that reads another volume, entry, instance, target
or standby, or at which the nomination does not stand, whether or not the
survey's plan is carried out. A survey that reads no records of the shard
drops it where it read the standby's report and that report holds no
nomination of the pair's target, and keeps it where that report is
unread: an unknown nomination is no withdrawn one. A listing that shows
the owner's instance, an unread listing and a row that is no instance ID
drop it as they drop a release's kept listing. A survey whose plan holds
the end back for a loss flip keeps it, so an end that an abandoned spare
gives back finds it. A loop that starts anew holds none.

Four faults of the first form of this rule are closed here. A standby
that was named, replaced and named again with no end between found its
old listing, since a survey asked the nomination of whichever standby its
record named. An entry that took its first instance between the two
listings was ended on a listing kept for another instance, since the
reuse compared none. The waiting step kept a first listing behind a
nomination that had run out inside the tick; it now reads the clock ahead
of its keep, as ahead of its write, waits `Moved` there and keeps none. A
kept listing of an end gathered each instance that later listings showed
and never read them; it now holds the end's identity and its date alone.

The writer judges on the record that its write replaces.
`Reconciler::end_deposed_over` takes the sequence number of the entry and
the instance that the two listings spoke of, and refuses `Stale` a
listing that shows neither instance where its caller names no such pair
or one of another entry or instance than the write ends and binds. The
public `Reconciler::end_deposed` names the entry and the instance of its
own witness and holds no listing of its caller's to a pair: for a caller
outside the loop the pair stays that caller's to hold, by the function's
contract. No product code calls it.

Cost: a volume that both hosts have left waits for its end until the
first tick whose survey stands a settle time or more behind the first
listing's date. The wait counts on the fence's bound as every other wait
of the end, and a pair that keeps starting again alarms `Fence` on the
end from the bound on.

Open, and named as limits: two listings a settle time apart, with each
one between them, that all omit an attached owner still end its attach,
as the loss flip's fence and the release accept of their pairs; and one
listing that shows a standby which has left since, and omits an owner
that attached behind that state, ends the owner on the one-list road.

## Rule R: a step sends by the newest listing that it read, and by one read of the record that follows this listing

The detach. The fault was the order: the step read its witness, asked its
listing and judged the listing by a record read earlier than the listing.
A former owner was detached beside an attachment that no record explains,
and a reclaim detach could take an instance that a write in between had
recorded live again. The step now asks its listing first and its witness
behind it, and the witness hands out the volume record that its one read
returned (`Reconciler::deposition_read`, `detachable_read`,
`relisted_read`; the public witnesses drop the record). Every attach is
recorded ahead of its call, so an attachment that the listing shows stands
in a record read behind the listing, or no record explains it. What the
plan decided about the step's host rests on that host's own entries and
pairs: the step compares them whole, by value, with the survey's, and
where they differ it waits `Moved`. The entries of other hosts are judged
by that one record and by nothing of the survey: `unrecorded` for a
fenced owner with no mark asks it, and the write-back ahead of the detach
counts its ended entries.

A first form read the record behind the listing and let the witness read
it again. It is set aside: the second read passed the count that the
fleet's step table holds for a detach, one read of the volume record, and
the two reads were two snapshots, so an entry of another host that went
gone between them was judged as it stood at the first. A form that
waited on every difference between the record and the survey's was built
before that and set aside as well: the loop's own write for one host held
the detach of another for a tick.

The attach of a standby (`ZoneLoop::attach`) read the volume record that
admits its request ahead of its listing. It now lists, then reads the
record, then judges in the order it had. An input that the record turns
down, which took no call, now takes the step's listing and no request.
The shard record and the census are read ahead of the listing as before:
a flip or a slot's move that commits behind them meets one attach request
and is read by the next survey, which was so before this entry and stays
open.

The attach of a replacement (`ZoneLoop::attach_replacement`) read the
replacement's record ahead of its listing as well, and that read decides
a dozen branches that ask no listing. The sender reads the record once
more behind the listing, beside its read of the shard record, and sends
only where the record stands at the version that admitted the request.
The price is one read of the replacement's record more on the tick that
sends.

The release of a census slot judged the survey's listing alone. It now
keeps the slot where a listing of its call shows the instance, and where
an answer of its call was not read, as it does for the survey's listing.

A designation of a slot host over a standing standby is chosen by the
survey's listing. Where a later listing of its call, read whole, omits the
host's instance, the step waits `Moved`, and the next survey chooses
between the attach and the designation.

Open, and named as the limit it is: a record that changes between its
read and the provider's call. Between the witness's read and the detach
request stand the write-back of the shard record and the call's spend,
with no further listing and no wait, and the request names the volume and
the instance with no condition on the record. Inside one loop
RECORD-SETTLED holds a new attach record of the pair a settle time behind
the detach's return; between two reconcilers of one zone it stays the
condition of RB-activation's step 2.

## Cases

`failover::zone_loop::tests::end_settled` holds rule E through the loop:
one listing, the pair, each event that starts it again, a survey that is
not carried out, the standby named again, the first binding, the clock,
the unbound owner, the kept listing and the bound.
`failover::reconcile_deposition_tests::an_end_over_a_listing_that_shows_neither_instance_asks_its_caller_for_the_pair`
holds the writer, and
`takeover_fence::an_end_held_back_longer_than_the_settle_time_behind_an_abandoned_spare_advances_at_its_first_turn`
the end that comes back. For rule R: the cases of
`zone_loop::tests::fence_steps` whose names begin `a_record`,
`a_listed_instance_that_the_later_record`, `each_detach_reads` and
`an_older_gone_entry`;
`actuate::an_attach_whose_entry_ends_or_whose_volume_retires_at_its_listing_is_not_requested`;
`replace::a_replacement_that_retires_at_its_attach_step_s_listing_takes_no_attach_request`;
`reclaim::relisted_slot::a_listing_of_the_call_that_shows_the_candidate_keeps_the_slot_that_the_survey_would_release`;
and
`slot_host::a_designation_over_a_later_listing_of_its_call_that_omits_the_slot_host_waits_for_the_next_survey`.
The scheduled case
`net::takeover_history_tests::fleet::repair_tests::the_repair_and_host_scenarios_pass_on_their_scheduled_roots`
holds the detach tick to its count of reads.
