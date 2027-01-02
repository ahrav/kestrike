# 2027-01-01. A gone mark on a volume whose record names another shard waits by that shard's owner and standby

Where a volume's record names another shard than the one that asks, and
that shard's record names the volume active, the gone mark of an ended
entry waits for the row of the named shard's standby, beside the wait
of the asking shard's own test. The named shard's test is the one of
the entry of 2026-12-27 named below, asked of the named shard's record:
while no live attach of that shard's owner stands on the volume and the
entry's host is unfenced (`fence_waits`), the mark follows a newest
listing that shows the instance that the live entry of that shard's
standby binds (`standby_awaited`).

- `Reconciler::release_attach`
  (`crates/kestrike/src/failover/reconcile.rs`) decides that wait by
  the named shard's record as `Reconciler::entry_exits` read it in the
  same call, and refuses `Stale` with no write. It adds no read of the
  store and drops none: where the write can complete the fence it reads
  the asking shard's stored record as before, for the asking shard's
  own test. A stored record that names another volume active by then
  refuses `Conflict`, one of `Instance` or `Attached` reach refuses
  `SingleReach`, and a failed read of its key ends the call with its
  error, each ahead of the last listing and with no write. The census
  read of the exit's check, the two settled listings and the last
  listing stand as well.
- The loop's release step (`ZoneLoop::release` in
  `crates/kestrike/src/failover/zone_loop/reclaim.rs`) decides that
  wait by the survey's read of that record and waits `Unlisted` ahead
  of the call.
- The plan (`Zone::unwinds` in
  `crates/kestrike/src/failover/zone_loop/plan.rs`) holds a gone mark
  over a volume whose record names another shard in `Plan::mismatched`,
  outside its steps, while the survey's listing counts an instance by a
  row that a fresh report contradicts. The writer refuses that over
  every such volume, whoever owns either shard. The plan asked it only
  where the asking shard's own fence waits, so beside a live owner of
  the asking shard the release stayed among its steps, where the wait
  for the standby's row answers ahead of the writer.

On such a volume, while the named shard's fence waits, the mark waits
as well for the row of each other host whose live entry holds its
enrolled pair and binds an instance (`takers` in `reconcile.rs`),
whether or not the named shard's record names that host. The call
reads the named shard's record at no version that its write stands on:
a designation of that shard that commits
behind the read names a standby whose row the call never asked a
listing for, and the write on the volume's record is not turned down by
it. A designation names no host whose live attach holds no enrolled
pair in the volume's record (`Reconciler::designate`). So each host
that the named shard can name standby, while the volume's record stands
at the version that the write replaces, is one of these hosts, and an
enrollment behind the call's read of that record fails the write's
version condition. The reconciler judges them on the record that its
write replaces and refuses `Stale`; the loop's step judges them on the
survey's record and listing and waits `Unlisted`, so a host whose row
stays away costs the asking shard no write of the tick.

The asking shard's own test stands beside these on such a volume, as on
every other: while no live attach of the asking shard's owner stands on
the volume, the mark follows a newest listing that shows the instance
of the asking shard's awaited standby, and that wait ends where the
loop reads that standby lost, as the entry of 2026-12-27 has it. A mark
needs all three: the asking shard's test, the named shard's standby and
the enrolled hosts. For the named shard's wait no reading of a lost
standby ends it: the reconciler holds the named shard's record by its
own read and holds no reading of the caller's for that shard's standby,
so a caller that read that standby lost cannot be told from one that
read an earlier record. The named shard's own release of the same
entry, which the loop plans beside the asking shard's, keeps the end at
a lost standby and writes the mark.

Reason: two shard records can name one volume active where an earlier
build stored them, and the volume's record names one of them. The shard
that the volume does not name ends, detaches and releases its own
candidate's entry there, and that gone mark can be the last write of the
named shard's takeover fence. Both places judged the wait by the asking
shard's record. Where the asking shard's owner is the named shard's live
standby they found a live owner and no standby to wait for, so the mark
went out under a newest listing that omits the standby's instance, and
the fence read complete on a listing that the named shard's own release
refuses as stale.

Which rule holds. Two entries of [Decisions](../DECISIONS.md) disagree
on this road:

- The entry of 2026-12-26 that opens "A gone write on a volume whose
  record names another shard than the one that asks waits for the last
  listing" says that the fence which that release can complete is the
  named shard's. That sentence holds, and this entry carries it to the
  wait for the standby's row. Its last listing is taken for every gone
  write on such a volume, as before.
- The entry of 2026-12-27 that opens "The gone mark of an ended entry
  that the takeover fence waits for follows a newest listing that shows
  the instance the named standby's live entry binds" keeps every word
  in the decision record. It says that the exit over such a volume
  waits by the asking shard's test: where the step's shard has no live
  attach of its owner on the volume and its named standby holds a live
  entry there whose instance the listing omits. That sentence stands on
  every such volume, with its end at a lost standby: the named shard's
  wait is made beside it and takes nothing of it away. Two sentences of
  that entry are not kept where the named shard's record names the
  volume active. Neither lets a write through or turns one down: the
  first says which records are read, and the second gives a ground.
  - Not kept: "Neither site reads the shard that the volume's record
    names". The two sites show it: `Reconciler::release_attach`
    (`crates/kestrike/src/failover/reconcile.rs`) takes that shard's
    record from `Reconciler::entry_exits` and asks `fence_waits` of its
    owner (its binding `named`), and `ZoneLoop::release`
    (`crates/kestrike/src/failover/zone_loop/reclaim.rs`) reads that
    record from the survey (its binding `fence`).
  - Not kept: "No fence runs over such a volume, and that wait protects
    nothing there." The case
    `failover::zone_loop::tests::last_mark::foreign::a_gone_write_of_another_shard_than_the_volume_names_lands_behind_its_last_listing_when_due`
    shows it: there the asking shard's gone mark is the write behind
    which the named shard's takeover fence reads complete.

  Where the named shard's record names another volume active, that
  entry stands whole. The rest of it stands on every volume.

Limits: on such a volume a lost standby of the named shard, whose live
entry binds an instance that no listing shows, holds the asking shard's
gone mark at least until the named shard's own release writes it. The
hold ends as well where that standby's entry is no longer live, where a
listing shows its instance again, where the named shard's record names
another standby or another volume active, where the named owner holds a
live attach on the volume, and where the entry's host is fenced for the
takeover (`standby_awaited`, `fence_waits`).
A host in no role holds the mark the same way: where its attachment is
gone and the named shard's loop has not yet ended its live, enrolled
entry, the asking shard's gone mark waits, and the asking shard's
census slot with it, until the named shard's own release writes the
mark or that entry is no longer live. A host whose live entry binds no
instance has no row to wait for, with an enrolled pair or without, as
on every volume. The named shard's owner is the one that the call's
read of that shard's record gives. Where the asking shard's standby is
gone for good and the loop does not read its host lost, the asking
shard's mark waits for that row as it does on the main branch: the
named shard's own release of the entry ends that wait as well.
The loop's step judges the survey's listing and the survey's read of
the named shard's record, and the reconciler the newest listing and the
stored record, so the two can answer differently.
Where the newest listing omits an awaited row that the survey's
listing showed, or the stored record names a standby that the survey's
does not and the newest listing omits that standby's row,
`release_attach` refuses `Stale`, which reads `Wait(Moved)` and takes
one of the tick's writes.
Where the stored record gives the entry's host a role that the survey's
does not, the exit's check refuses `ForeignVolume`. At
`Reconciler::detachable` the step reads that alarm ahead of the write's
spend; where the role lands behind that call, `release_attach` gives it
behind the spend. No `Wait(Moved)` follows either.

The cases: six rows of
`a_gone_write_beside_a_live_owner_lists_last_where_the_volume_names_another_shard`
(`crates/kestrike/src/failover/reconcile_tests.rs`), "the named shard's
standby omitted, last", the one on a named shard that names another
volume active, the two on the asking shard's stored record, which
names another volume active in the one and whose read fails in the
other, and the two that stand the named shard's standby apart from the
asking shard's owner;
`a_gone_write_under_another_shard_s_fence_waits_for_each_enrolled_host_of_the_volume_s_record`
in the same file, with the designation committed inside the call that
gives the last listing;
`a_gone_write_under_another_shard_s_name_waits_for_the_asking_shard_s_own_standby_as_well`
there for the asking shard's own test; the second scene of
`a_gone_mark_the_fence_waits_for_is_held_out_of_the_steps_under_a_contradicting_statement`
(`crates/kestrike/src/failover/zone_loop_tests/survey.rs`) for the
plan; and, in
`crates/kestrike/src/failover/zone_loop_tests/last_mark_foreign.rs`,
`another_shard_s_gone_write_waits_on_a_survey_that_omits_the_named_shard_s_standby`
and
`another_shard_s_gone_write_is_refused_on_a_last_listing_that_omits_the_named_shard_s_standby`,
each under four layouts of the roles, and
`a_lost_standby_of_the_named_shard_holds_another_shard_s_gone_write_and_its_own_release_lands`.
