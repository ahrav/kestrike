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

The same hosts are awaited under the asking shard's own fence, on every
volume. One rule holds for both writers of the mark, the release under
another shard's name and the named shard's own: a gone mark that can
complete a takeover's fence is written only behind a newest listing
that shows each other host whose live entry, on the version of the
volume's record that the write replaces, holds its enrolled pair and
binds an instance. The named shard's own release of the entry, and each
release on a volume whose record names the asking shard or none, took
its standby from the shard's record alone: the caller's reading, or the
stored record where the write can complete the fence. A designation
that commits behind that read and ahead of the write names a standby
whose row no listing was asked for, as under the named shard's fence.
While the asking shard's fence waits, `Reconciler::release_attach` now
refuses `Stale` under a newest listing that omits such a host, and the
loop's step waits `Unlisted`. The stored standby's wait of the entry of
2026-12-27 stands beside it as it was.

Two exceptions stand, each in the words of the entry of 2026-12-27, and
there is no third.

- A lost host. "The wait for the standby's row ends where the loop
  reads the named standby's host `Lost`: the release step then waits
  for no row and passes no standby to `Reconciler::release_attach`,
  which writes the gone mark under a newest listing that omits that
  instance." That end holds for each host that the caller reads lost,
  one host at a time: the loop hands the call the hosts that it reads
  lost, and a second enrolled host that the listing omits still holds
  the write. It holds in a call in which the asking shard's fence alone
  waits: the named shard's own release, each release on a volume that
  names the asking shard or none, and the release under another shard's
  name while that shard's owner holds a live attach, where the main
  branch's code ends the exit at a lost standby as well. It does not
  hold in the release under another shard's name while that shard's
  fence waits: there no reading of the caller's ends a wait, and
  whether that fence waits is judged on the volume's record at the
  version that the write replaces. Behind a mark that the third of
  those places let through, the named shard's owner can be deposed, and
  that shard's fence then begins to wait with the lost host as its
  standby; its last write is the mark of its owner, which keeps its own
  rule on the standby's row whatever the standby reads
  (`Reconciler::mark_deposed`).
- A live entry that binds no instance. "A standby whose live entry
  binds no instance has no row to wait for and the gone mark is written
  as before". That sentence binds here, and this entry keeps it for
  every awaited host: an enrolled host whose live entry binds no
  instance is awaited by none of the waits.

The loop's step makes the waits that this entry adds, for the named
shard's standby and for the enrolled hosts, on the survey's listing,
and lets them pass where the newest point answer that the tick has read
of the volume shows each row that they ask for. A survey can lag behind
the provider, and the main branch's step ends that exit: held to the
survey alone, the added waits stopped the mark on every tick whose
survey omitted a row that the tick's own listing showed. The asking
shard's test of its awaited standby stays on the survey, as before, and
`Reconciler::release_attach` asks its own last listing whichever way
the step passed.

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
entry, which the loop plans beside the asking shard's, ends that hold
where the awaited host reads lost: it leaves out the hosts that its
loop reads lost, waits for every other enrolled host, and writes the
mark where a lost host's row is the only one that the listing omits. A
host that reads live and whose row stays away holds both releases.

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
  in the decision record. Its sentence on this road reads whole:
  "Neither site reads the shard that the volume's record names, so the
  exit over a volume whose record names another shard waits by the same
  test: where the step's shard has no live attach of its owner on that
  volume and its named standby holds a live entry there whose instance
  the listing omits." Its opening clause alone is not kept. The test
  that the sentence states stands on every such volume, with its end at
  a lost standby: the named shard's wait and the wait for the enrolled
  hosts are made beside it and take nothing of it away. One sentence
  more of that entry is not kept where the named shard's record names
  the volume active. Neither lets a write through or turns one down:
  the first says which records are read, and the second gives a ground.
  - Not kept, the opening clause: "Neither site reads the shard that
    the volume's record names". The two sites show it: `Reconciler::release_attach`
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

  Where the named shard's record names another volume active, only the
  asking shard's wait is as before. The exit's check
  (`Reconciler::entry_exits`) reads the named shard's record there too,
  so the opening clause is not kept there either, and the enrolled
  hosts are awaited under the asking shard's own fence there as on
  every volume. The rest of that entry stands on every volume.

Limits. Each hold, how it ends, and the word that the loop reports.

- The word. A hold of the release step reads `Wait(Unlisted)` where the
  step finds a row missing, and `Wait(Moved)` where `release_attach`
  refuses `Stale` on its own last listing, which takes one of the
  tick's writes. From the fence's bound on it reads `Alarm(Fence)` on
  every tick until it ends, where the asking shard's owner holds no
  live attach on the volume (`ZoneLoop::fencing`,
  `ZoneLoop::overdue_steps`). Beside a live owner of the asking shard
  the release under another shard's name raises no `Alarm(Fence)` of
  its own, as before: the named shard's own steps raise it, its release
  of the same entry among them, which waits for the same rows but those
  of the hosts that its loop reads lost. No step ends a hold at the
  bound; a person reads the alarm.
- Under the named shard's waiting fence, in the release under its name:
  the named shard's standby and each enrolled host. The hold ends where
  a listing shows the host's instance again, where its entry is no
  longer live, for an enrolled host where its entry holds no pair any
  more, for the standby where the named shard's record names another
  standby or another volume active, where the named owner holds a live
  attach on the volume, and where the entry's host is fenced for the
  takeover (`standby_awaited`, `fence_waits`, `takers`). A host that
  reads lost does not end it there. The named shard's own release of
  the entry ends it: that release leaves the lost host out and writes
  the mark, unless the row of a second enrolled host is missing as
  well.
- Under the asking shard's own fence, on every volume: the awaited
  standby and each enrolled host. The hold ends where a listing shows
  the host's instance, where its entry is no longer live or, for an
  enrolled host, holds no pair, where the loop reads the host lost,
  where the asking shard's owner holds a live attach, and where the
  entry's host is fenced.
- A host that reads live and whose attachment is gone for good holds
  every release of the entry, the asking shard's with its census slot
  and the named shard's own. The loop sends an attach request for a
  standby that a record names and none for a host that no record names;
  such a host holds the mark until the loop ends its live, enrolled
  entry. Where nothing brings the row back and the host does not read
  lost, the hold stands behind the alarm until a person acts.
- A host whose live entry binds no instance has no row to wait for,
  with an enrolled pair or without, on every volume.
- The named shard's owner is the one that the call's read of that
  shard's record gives, at no version that the write covers.
- A designation that was judged on an older version of the volume's
  record than the call reads could name a host whose enrolled entry
  ended in between; on a volume that names a shard such an entry ends
  by a step of that shard alone, and that end writes the shard's record
  back, which fails a designation still in flight. This is read from
  the code, and no case runs it.
- The takeover's own listing stands behind each of these waits
  (`Takeover::run_vetted`), as the entry of 2026-12-27 says.

The loop's step judges the survey's listing, the tick's point answer
and the survey's read of the records, and the reconciler the newest
listing and the stored records, so the two can answer differently.
Where the newest listing omits an awaited row that the step's listings
showed, or the stored record names a standby that the survey's does not
and the newest listing omits that standby's row, `release_attach`
refuses `Stale`, which reads `Wait(Moved)` and takes one of the tick's
writes.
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
there for the asking shard's own test;
`a_gone_write_under_the_shard_s_own_fence_waits_for_each_enrolled_host_that_its_caller_does_not_read_lost`
there for the asking shard's own fence, with `Reconciler::designate_over`
run inside the call that gives the last listing, and with the lost host
in each of its three places;
`a_gone_write_waits_for_no_row_of_an_enrolled_host_whose_live_entry_binds_no_instance`
and
`a_gone_write_under_another_shard_s_waiting_fence_asks_each_of_its_waits_for_its_own_host`
there, the second with each of the three waits alone and with two
enrolled hosts; the second scene of
`a_gone_mark_the_fence_waits_for_is_held_out_of_the_steps_under_a_contradicting_statement`
(`crates/kestrike/src/failover/zone_loop_tests/survey.rs`) for the
plan; and, in
`crates/kestrike/src/failover/zone_loop_tests/last_mark_foreign.rs`,
`another_shard_s_gone_write_waits_on_a_survey_that_omits_the_named_shard_s_standby`
and
`another_shard_s_gone_write_is_refused_on_a_last_listing_that_omits_the_named_shard_s_standby`,
each under five layouts of the roles, one of which names a standby
whose live attach holds no pair; the two cases
`the_named_shard_s_own_gone_write_waits_on_a_survey_that_omits_a_host_that_a_designation_can_name`
and
`the_named_shard_s_own_gone_write_is_refused_on_a_last_listing_that_omits_a_host_that_a_designation_can_name`;
`the_named_shard_s_own_gone_write_leaves_out_a_lost_host_and_waits_for_a_second_one`
and
`another_shard_s_gone_write_leaves_out_a_lost_host_while_the_named_shard_s_fence_waits_for_nobody`;
`the_owner_s_mark_behind_a_gone_mark_that_left_a_lost_host_out_waits_for_that_host_s_row`
(`reconcile_tests.rs`) for the owner's mark behind the third place of
the end at a lost host;
`a_gone_write_under_another_shard_s_name_takes_the_tick_s_point_answer_where_the_survey_lags`,
which plays the whole plan with both releases; and
`a_lost_standby_of_the_named_shard_holds_another_shard_s_gone_write_and_its_own_release_lands`.
