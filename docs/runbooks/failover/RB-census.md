# RB-census: census full and the standby cap

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 72 |
| Status | DRAFT |
| Outcome | A shard that needs only a standby keeps serving without one, in a named state. For a fresh need the loop counts the owner as lost; the need does not show whether the shard is served. The census admits each once the cap is raised or an entry is released by its recorded rule; no entry is evicted. A shard whose candidates fail another of the planner's checks then reads that blocker, which the full census had masked, and the procedure the Verification row names for that blocker takes it from there. A shard whose enrollment names no blocker shows its host-side blocker where it has one, which the full census had masked as well, and the procedure step 3's Deviation opens for that blocker takes it from there. A shard whose owner reads lost and that the raise leaves `Protected` with `QuorumUnreachable` goes by the procedure step 3's Deviation opens for that blocker. |
| Applies to / excludes | A zone whose standby census lists `population_cap` shards; a cap below the zone's shard count, configured or left there by a shard that an edit added behind the unit's start; and a census that is full under a cap at or above the directory's shard count, where `cap_below` reads null because entries of shards the directory does not list hold places (step 3). Excludes a shard with a slot that cannot attach ([RB-attach-slots](RB-attach-slots.md)). |
| Entry conditions | One of the entry points below. |
| Global abort | A step would remove a census entry by hand or edit the census record. |
| Required access | `{state_dir}`, `{config}` and control of the unit `kestrike-reconciler` on `{reconciler_host}`; for step 3 the zone's directory lock `{directory_lock}`, write access to `{hold_file}`, the unit's lock and the record of its holds, and `{directory_file}`, its `zone` and its `version` for the target proof; `{store_read_role}` (the census read of step 1 and the shard and volume records of step 2); `{report_viewer}` (the owner entries of step 2); for step 3's read of the planner's other checks, what the capacity proof of [RB-host-replacement](RB-host-replacement.md#the-capacity-proof-of-step-4) reads: the content of `{directory_file}`, `{store_read_role}` for the shard, volume and census records and the replacement receipts, `{report_viewer}` for the candidates' reports, and `{ec2_read_role}` for its instance and attachment reads; for step 3's check that no deploy work is in flight, the read of each command's decision and of the gate's unreleased actions, as [RB-wave](RB-wave.md)'s row names it, and of the installed release's color order and its colors done: `TBD - BLOCKS EXECUTION`; and where that check passes on a non-null `gate`, the controller's stop of the zone's deploy dispatch, `{controller_stop}`, and its resume, and the read of whether that dispatch is already stopped and of the procedure that stopped it: `TBD - BLOCKS EXECUTION`; and on a non-null `gate` the read of the controller's action log for each `Abandon` it sent for the zone, as [RB-emergency-stop](RB-emergency-stop.md) step 1 reads it: `TBD - BLOCKS EXECUTION`; for the running-file record that step 3 takes behind a start, the access that the status reader entry of [RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares) states for that record. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` reads; `{oncall}` and `{approver}` change the cap. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED (step 3) |
| Execution ownership | `{oncall}` executes. |
| Verification | By the branch taken. A cap raise (step 3): `census-refused-full` and `census-cap-below-shards` stop; the shard rows move from `NoCandidate` with `CensusFull` to `Enrolling` or `Protected`, or to another blocker that the full census had masked, which is that blocker's reading and no failure of the raise. The plan names two kinds of blocker once the census no longer stops the shard. The enrollment names one of its own: `Placement`, `Headroom`, `DeviceFailureHold`, `PerHostCap`, `AttachClosed`, `ControlPlaneUnavailable` or `NoEligibleHost` (`Zone::enroll` and `Zone::choose` in `failover/zone_loop/plan.rs`). Each goes to its own procedure: `AttachClosed` to [RB-attach-slots](RB-attach-slots.md), `DeviceFailureHold` to [RB-hold-device](RB-hold-device.md#step-d1-read-the-hold), `ControlPlaneUnavailable` to [RB-control-plane](RB-control-plane.md), and every other one is an observation, recorded as the `no-standby-past-target` row of the standby-capacity guide reads it ([RB-route-standby-capacity](RB-route-standby-capacity.md)). Over a volume whose record names another shard, `ForeignVolume` takes the place of `Placement`, `Headroom`, `PerHostCap`, `AttachClosed` and `NoEligibleHost` (`ShardPlan::name_foreign`), is no observation and goes to [RB-shard-unserved step 3](RB-shard-unserved.md#step-3-read-a-volume-record-that-names-another-shard). A row that reads `Enrolling` with no blocker of the enrollment's own, or `Protected`, can show the shard's host-side blocker, which `CensusFull` stood ahead of: `RestartHeld`, `RecordedHolderHold`, `DeviceFailureHold` or `SelfSuspect` (`Zone::assess` and `Zone::host_side`). None of the four is an observation: `RestartHeld` goes to [RB-unknown-write](RB-unknown-write.md), `DeviceFailureHold` to RB-hold-device as above, and `RecordedHolderHold` and `SelfSuspect` each to the procedure step 3's Deviation opens for it. A `Protected` row whose owner reads lost while its named standby is short of a quorum reads that standby's `SelfSuspect` or else `QuorumUnreachable` in place of the host-side blocker (`Zone::protected_blocker`); `QuorumUnreachable` is no observation either and goes to the procedure step 3's Deviation opens for it. A cap kept below the shard count by choice (step 4): the recorded decision, `cap_below` reading non-null, which shows that the cap still stands below the shard count and shows no firing of `census-cap-below-shards`, and each shard past the cap reading a named state with its owner entry passing step 2's serving check unless its need is fresh. |
| Escalation | `{escalation_owner}` |
| Entry points | `census-refused-full`, `census-cap-below-shards`, `census-near-cap` (ticket). |
| Evidence | `status.json` before and after, the configuration versions, in `{evidence_store}`. |

## What the code does

- POPULATION-CAP: the census of a zone lists at most `population_cap` shards (and at most `MAX_SLOTS`, 4096)
  whenever it adds one; every reconciler reserves by an exact-version write of the one census record, so
  concurrent reconcilers share the cap (`failover/standbys.rs`). The cap is exact: `Population::admit` refuses
  `Refusal::Full` for an unlisted shard once the census holds the cap.
- No entry is evicted. An entry leaves only by `Census::released`: the census lists it, the shard record names no
  standby, the record holds another `(g, owner, E)` than the entry, and the entry's host is the owner or has no
  live attach of the active volume (CENSUS-COVERS). An entry beside a shard record of single reach
  (`Reach::Instance` or `Reach::Attached`) is kept and holds its place under the cap: the plan releases none
  for such a shard (`Zone::releasing`), and `Reconciler::release` refuses it with `SingleReach`.
- `population_cap` defaults to the directory's shard count when the service starts. A lower configured cap is
  accepted and reported as `cap_below`; a census that already lists more than a lowered cap keeps its entries.
  A directory that the running loop admits later moves no cap. A shard that an edit adds leaves a default cap below
  the shard count: `cap_below` reads non-null under a `{config}` that holds no `population_cap`, the run names the
  cap on that tick, as `tick 8: the directory lists 5 shards and the census cap stays 4`, and the unit's next start
  takes the directory's count.
- The cap counts every entry of the census, the entries of shards the directory does not list among them. A
  later directory may leave a shard out: the loop admits a successor by its zone, its version and its hosts
  (`Directory::succeeds`) and compares no shard. The survey reads the records of listed shards alone, so the
  plan judges such an entry by no record. Each tick that plans steps gives one of them a release, as the plan's
  last step, the entries taking turns in shard order by the tick number (DIRECTORY-SCOPE,
  `Zone::release_outside` in `failover/zone_loop/plan.rs`). The loop runs that release behind the steps of the
  listed shards and the retirement of displaced volumes, on a write they leave (`ZoneLoop::actuate` in
  `failover/zone_loop/actuate.rs`), so a tick whose writes they spend releases none. For a shard record of
  shared reach the release drops the entry
  exactly where `Census::released` does. The census keeps it otherwise: beside a shard record of single reach
  (`Reach::Instance` or `Reach::Attached`), which `Reconciler::release` refuses with `SingleReach`, and, beside
  a record of shared reach, while its shard's record names a standby
  or holds the entry's `(g, owner, E)`, or while its host, another host than the owner, holds a live attach of
  the record's active volume and does not read lost. On this tree the release takes `StandbyGate`, so no process
  runs it (`TBD - BLOCKS EXECUTION`). So a shard the directory lists reads `CensusFull` under a cap at or above
  the directory's shard count only while such entries hold places, and `cap_below` then reads null. On a document
  with no `Unobserved` row they number `census` less the shard rows that print a `target`.
- A shard with no slot reads `NoCandidate` with the blocker `CensusFull`, past the in-flight limit as with a unit
  free and ahead of a hold or the start window: the plan counts the places that the tick's earlier reservations
  take. On a tick whose plan also releases an entry, the release can leave a place for that start, so the row can
  print `CensusFull` on one document and not on the next, and `census-refused-full` can open its ticket on the one:
  keep both documents and raise no cap for it. A shard whose named standby the loop reads silent keeps the row of
  that standby where the census refuses its successor's start (`Zone::name_silent` in
  `failover/zone_loop/plan.rs`), at each `enroll_inflight_max`: beside an owner that does not read lost it prints
  the blocker `StandbySilent` and no `CensusFull`, in state `StandbySilent`, or `StandbyUnhealthy` where the
  standby's live host stands at three unhealthy reports. FRESH-FIRST may withhold a standby
  re-reservation so a fresh need takes the freed place, and that shard reads `CensusFull` too
  (`failover/zone_loop/plan.rs`). So does a standby re-reservation that the tick leaves out because that fresh
  need took the in-flight unit or the start credit it needed, when the tick releases its entry. Both read
  `Enrolling` in phase `Unreserved` with `CensusFull`, ahead of the shard's host-side blocker. A re-reservation
  past the in-flight limit whose new attach the operator hold, the zone host hold or the full start window would
  stop anyway waits for that hold or window: under a hold it reads no `CensusFull`, and under the full window it
  reads `CensusFull` only when the fresh need took a start credit.
- A row prints one blocker: the enrollment's own or, where the enrollment names none, the shard's host-side
  blocker (`blocker.or(host_side)` in `Zone::assess`, `failover/zone_loop/plan.rs`). Where neither stands and the
  zone host hold alone stops a standby need's new attach, the row prints `NoEligibleHost` (`Zone::admit`), and
  `holds.zone_host` names the cause. The row of a shard whose
  named standby the loop reads silent prints `StandbySilent` in place of both (`ShardPlan::name_silent`). The host-side blocker is
  `RestartHeld` for a held restart, else `RecordedHolderHold` or `DeviceFailureHold` by the owner's entry, else
  the named standby's `SelfSuspect` (`Zone::host_side`). `CensusFull` is the enrollment's own, so a full census
  hides the host-side blocker of each shard it stops, and the row shows it once the enrollment goes on with no
  blocker of its own. A `Protected` row prints it as well, unless the owner reads lost with the standby short of
  a quorum: that row reads the standby's `SelfSuspect` or `QuorumUnreachable` (`Zone::protected_blocker`).
- A start waits behind two limits of `{config}` that the census cap leaves alone. The start window admits
  `attach_starts_per_window` starts that open a new attach inside `attach_window_us` (16 within 600 s by
  default), and `enroll_inflight_max` enrollments are in flight at once (4 by default). The row of a shard that
  waits behind one of them prints it as `limit`, `AttachStartsPerWindow` or `EnrollInflightMax`, beside the state
  and the blocker it has, and `unit_holders` lists the shard and host of each unit the tick's admission counted
  ([reading the reconciler status](README.md#reading-the-reconciler-status)). The line `times in force` that the
  service prints at its start states both values in force behind `limits:`. With the defaults the window serves
  16 shards inside `standby_target_us`: to hold the target for a wave of K shards, `attach_starts_per_window`
  is at least K while `attach_window_us` stays as long as `standby_target_us`. The shards whose named standby
  the loop reads silent share half of the window, rounded up (`Zone::admit` in `failover/zone_loop/plan.rs`):
  a wave of K such shards needs `attach_starts_per_window` of at least 2K-1, and the row of a shard that waits
  behind that half alone, with the window short of `attach_starts_per_window` starts, prints `limit` as
  `null`. A start for a shard that no host serves waits behind a full window as every other start that opens a
  new attach does: the plan's order, fresh first, ranks the new starts of one tick, and a window that earlier
  ticks filled stops a fresh start too (`Bar::Window` in `Zone::admit`). The first enrollment of a zone is a
  wave of all its shards, since each starts with no standby, and a host that is lost while that wave fills the window
  meets a full one. In 1,692 runs of the owners' fleet, each with one lost host among twelve hosts in six partitions
  of two and 24 shards, under a start window of 100 detector windows that admits 16 starts, the fresh host of
  such a shard was named at most 105 detector windows behind the loss, against 43 where the window admits 64
  starts. Until that enrollment has ended, hold `attach_starts_per_window` to the zone's count of shards with room for
  the shards that one lost host starts again. The runs read 16 and 64 starts for 24 shards and no count between
  the two. An operator changes either field in `{config}`, and the service takes the file at its next start. The limits are members
  of `status.json` and of the status line alone: `status.sealed` holds neither, and the alarm rows read neither.

### Step 1: Read the census

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the zone `{zone_name}`.
- **Action:** read `census`, `cap`, `cap_below` and `inflight`, and the shard rows whose `blocker` is
  `CensusFull` ([reading the reconciler status](README.md#reading-the-reconciler-status)). Read the census record
  `standbys#<zone number>` if its entries are needed ([reading a store record](README.md#reading-a-store-record)).
  The row `census-refused-full` fires once, at the first status outside warm-up whose
  `zones.blockers.census-full` counts a shard, and fires no second time while each later status counts one, so
  one status is its whole window; the row fires again once a status has ended the firing, as one outside
  warm-up that counts none and reads `zones.flags.store` true does (`run` of the reference evaluator in
  `failover/report/alarm_tests/mod.rs`). A non-null `cap_below` beside no `CensusFull` row goes on to step 4 where
  the owner chose the cap and to step 3 where nobody did. `{config}` tells the two apart, by holding
  `population_cap` or not, and the run's line of the tick at which `cap_below` turned non-null says the same: it
  reads `the census cap stays` where `{config}` holds no `population_cap`, and
  ``above the configuration's `population_cap` `` where it holds one.
- **Expected invariant:** `census` at most `cap`, unless the cap was lowered under it.
- **Timeout:** none.
- **Deviation:** `census` reads null: the census was unread; read the store guide `RB-route-store`.
- **Retry or reconcile:** read again; the counts change as tenures move.
- **Rollback or roll-forward:** none.
- **Evidence:** the document.

### Step 2: Confirm each shard still serves

- **Effect:** READ-ONLY
- **Precondition:** step 1.
- **Target proof:** the shards with `CensusFull`.
- **Action:** for each row read the shard record `shard#<shard>` and the record of its active volume
  ([reading a store record](README.md#reading-a-store-record)): `kestrike-record 'shard#<shard>'` prints the
  owner in its `owner:` line and the active volume in its `active:` line, and
  `kestrike-record 'volume#<volume id>'` of that volume prints its attachment events in its `event:` lines. The
  shard record names the owner; the row does not. A `NoCandidate` row prints
  a null `target` and no `need`: the plan names `CensusFull` there only for a shard with no census entry, and
  `target` is the entry's (`Zone::assess`, `Zone::enroll` and `Zone::admit` in `failover/zone_loop/plan.rs`). An
  `Enrolling` row with `CensusFull` prints `need` `Standby`, and its `target` is the entry the tick releases, which
  holds another tenure than the record's and can name an earlier owner (`Census::released` in
  `failover/standbys.rs`). Take a `NoCandidate` row's need from the two records as the `need-fresh` row of
  [RB-route-standby-capacity](RB-route-standby-capacity.md) takes it, as far as the records give it. Then read the
  owner entry of the owner the record names ([reading a host report](README.md#reading-a-host-report)). A report
  holds one entry for each volume, so take the entry whose `entries.shard` is the shard, whose `entries.volume` is
  the record's active volume and whose `entries.tenure` reads the record's `(g, 2E)`, its generation and twice its
  attempt count. The owner serves where that entry passes [the serving check](README.md#the-serving-check), which reads four of its fields:
  `entries.serving` reads `serving`, `entries.withheld` reads false, `entries.refusal` reads null and `entries.phase`
  neither `held` nor `parked`: an entry of either phase can keep the serving state of the tenure that ended.
  The four fields are a sample taken when the entry was built, and each of them can change inside one tenure.
  So take the entry from a report observed to advance when the step decides: read the host's report twice then, spaced
  and from the host's current writer as step 2 of that check asks, and take the entry from the
  later read where it shows the same `writer.boot` as the earlier one and a `sequence` higher than any already
  read for that host and boot in this pass, and higher than the earlier one by as many seals as that step asks. The earlier read's entry passes the four fields at the same tenure as
  well, since one fresh report can carry the last status of a tenure that ended. This orders the seals; it does not date them to the read interval.
  For the first round and the pending round, qualify the spaced pair once per owner host and use the later read
  for that host's shards in that round. Keep the high-water per host and boot; do not reuse an earlier round's pair.
  Share the extra first-round read where due.
  After the deciding report read, on the first pair as on a retry, refresh each shard separately: reread the
  shard record and the record of the active volume it names, both strongly consistent, and reread the row as below.
  Match the writer host, shard, active volume and `(g, 2E)` against the reread shard record. Where the record now
  names another owner, active volume, `g` or `E` than the pair was read for, as behind a restart on the same host,
  regroup under the owner named now: take a new pair of its reports behind this read of the record, and then the
  refresh. A pair read ahead of it says nothing of that tenure. Without such a pair a required check stays pending within the same per-shard bound.
  Before judging service or nonservice, identify the deciding report by writer host, boot and sequence. For its
  host verdict on a nonretired host with usable instance evidence and a stamped advance, the loop compares time
  since the last such stamp at intake with its fresh window (`report_period_us` times `fresh_periods`).
  That window is not a census limit on time since seal or sampling.
  A trusted elapsed-time bound would have to cover the time from seal or sampling to decision, including delay
  before intake. The writer's wall stamp, a recent poll or a recent receipt alone does not give that bound.
  This check's maximum age and the viewer read that bounds the age are unspecified: the shared stops for an
  unknown threshold and viewer apply. Record what was read. With those prerequisites supplied, if recency is
  unverified for that report or any entry judged, keep a required check pending. If still pending at the bound,
  it closes as pending without a pass or RB-blocker. A pass is a matched snapshot, not a guarantee that ownership
  or read admission stays as read.
  A read that
  shows another `writer.boot` is no advance by itself: a boot is a nonce with no order, and `sequence` starts
  again with each boot. Begin the comparison again from that read, and take no entry from a boot that an
  earlier read of this pass showed before another boot. Where the first pair of reads shows no advance, read the
  report once more, the same span on. Where the owner's report still does not advance, or none can be
  read, whether
  the owner serves stays pending: such a report passes no check, and it does not show that the owner does not
  serve.
  One host's report can hold an entry of an earlier
  tenure of the shard beside it, on another volume, and that entry can still read `serving` (the `stale-serving`
  row of [RB-route-ownership](RB-route-ownership.md)); it does not show that the record's owner serves. A
  report from the recorded owner whose entry for the shard and active volume stands above the tenure read
  before it does not show a missing entry: read the shard record again, the record of the active
  volume it now names even if the volume is unchanged, and the row. Apply the target rule below and take
  the need again for a shard still in scope. Where that read names another owner, active volume or tenure than the pair was read for, take
  a new pair behind it, as above. Take the entry at the active volume
  the shard record now names. Judge it only at the tenure it now names; an entry still above that tenure
  leaves the serving check undecided.
  An entry below the record's tenure is of an earlier tenure: read a later report, and where the entry of
  the then-named owner and active volume stays below, that report holds no entry at that volume and tenure. Where the
  report holds no entry at the record's volume and tenure, whether the owner serves stays pending, as [an entry that a
  report leaves out](README.md#an-entry-that-a-report-leaves-out) is unknown. Where that entry reads another state or `entries.phase` `held` or
  `parked`, read the owner as not serving. Where that entry reads `serving` with `entries.withheld` true, or with a label in
  `entries.refusal`, it has not passed the check: whether the owner serves stays pending until a later report
  reads `entries.withheld` false and `entries.refusal` null. With each later report read the shard record
  again, and the record of the active volume that it names then. Read the row again.
  Even on an unreadable or nonadvancing report, refresh those records and the row before using the need to close
  a check.
  Where a usable row no longer reads `CensusFull`, record the reads, state and blocker. End this shard's census
  check without a pass and follow the route for its state and blocker where one is named. A missing or `Unobserved`
  row does not show that exit. If the row or a required record is unusable, leave the check unverified; do not
  substitute an earlier need or record. The decoder stop still applies. With usable reads, where the row still reads
  `CensusFull`, take its printed need for `Enrolling`, or a `NoCandidate` row's need as far as the two
  records give it. Use this need for the fresh exception and the Deviation; record it as undecided if the
  current reads leave it so. For a required check, an entry still above the reread tenure is pending. If the
  check is still pending at the bound, it closes as pending, without a pass or RB-blocker.
  Take the entry at the owner, active volume and tenure that the record names then,
  by the rule above for an entry above or below that tenure, and judge all four fields of the check on that
  entry. The wait ends as a pass only on an entry that passes the whole check. An entry that then reads
  another state or either phase reads the owner as not
  serving, as above, and the Deviation applies by the need taken again. A report that then holds no entry at that volume
  and tenure leaves the check pending. The later reads have a bound: for each
  pending shard, one further pair of reads of its owner's report
  in this pass. A shard still pending behind them, on a withhold, on a label, on a report with no entry at that volume and
  tenure or on a report that does not advance, closes this pass as pending. A pending close is no pass and opens no RB-blocker: the kept-cap
  verification stays open for that shard unless its need is fresh. A later pass starts again at this step's reads.
  The pending reading and its later reads apply to a shard whose need is not known to be fresh, a row recorded undecided
  included. A shard whose need is fresh has an owner that counts as lost for that shard; its host's report may
  advance, show no advance or be unreadable. Record what the first reads show and make no later pending
  serving-check read for it in this pass. Such a shard closes no pass as pending, since the kept-cap verification asks the serving check of no
  shard whose need is fresh.
  `entries.withheld` reads true while the owner's
  serving gate answers each GET that reaches it as a miss. A label in `entries.refusal` names the last recorded
  cause, or reads `admission`
  where none is recorded, and shows that the owner's read gate would refuse a read when the entry was built. The
  check's four fields are four of the readings that the rollout gate's grade asks of a serving host. The check
  does not ask the entry's served count `entries.served`: the count is of the tenure's completed reads, so no
  traffic since the tenure began is no failed probe. A hit that an operator observed is no reading of the
  entry: record it apart from the check, which it neither passes nor fails.
- **Expected invariant:** a full census changes no owner. A shard that needs only a standby runs without one and
  its exposure clock runs (`no-standby-past-target` after `standby_target_us`, 600 s); a shard with a fresh need has
  an owner the loop counts as lost. That need does not show whether an owner serves the shard.
- **Timeout:** none for the first reads. The Action bounds the number of later reads of a pending owner entry,
  not the time they take; if the shard is still pending after those reads, the pass closes for it as pending.
- **Deviation:** an owner does not serve and the shard's need is not fresh: open [RB-blocker](RB-blocker.md). A
  row the records leave undecided between the two needs is recorded undecided, as that guide's row states, and so
  is a row whose volume record alone cannot be read or decoded, with the lines its read printed and the
  decoder's message; it
  shows no fresh need, so where its owner does not serve, open [RB-blocker](RB-blocker.md) for it as well. A row
  whose shard record cannot be read names no owner: where the commands print `read failed` and the AWS CLI's
  message on standard error names the store or the read's deadline and refuses no right, follow
  [RB-store-degraded](RB-store-degraded.md) and return here when reads succeed; where they print `read failed`
  with any other message, the fault is of the operator's side, a profile that does not resolve, credentials
  that have expired or a role that may not read the table among them, and where they print `key refused`
  or `no decoder`, the record is unread: correct the fault, the key or the decoder's build, and read again; where they print `no item` or
  `item unreadable`, or end behind the `ver:` line with another status than 0, the decoder's or the conversion's, record the printed lines, the `ver:` and
  `val:` lines among them where the commands printed them, and the decoder's message, take no owner from it, and
  follow [the store guide's record that does not decode](RB-route-store.md#a-record-that-does-not-decode). An
  owner entry that reads `serving` and has not passed the check on `entries.withheld` or `entries.refusal`, an owner
  whose report holds no entry at the record's volume and tenure, or one whose report does not advance, is not this
  deviation: whether its owner serves stays pending, and this step
  opens no RB-blocker for it meanwhile, nor at a pending close of the pass.
- **Retry or reconcile:** a read made again after its fault is corrected, as the Deviation states, twice at
  most for one record; where the third read leaves the record unread, whatever it prints, record the row undecided and escalate to
  `{escalation_owner}` with the printed lines; and the later reads that the Action states for an owner entry pending on the
  serving check, within their bound; record each readable report's `writer.boot` and `sequence` and the entry
  and the check's four fields as read, where present. Record where the reads showed no advance or a report could not be read.
- **Rollback or roll-forward:** none.
- **Evidence:** the records and the entries, with each readable report's `writer.boot` and `sequence` at each
  of the reads that the advance is judged by, even where it holds no matching entry; and, apart from the
  serving check, each hit an operator observed, with its key and its time.

### Step 3: Raise the cap

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** the cap is below the directory's shard count, which `cap_below` shows by reading non-null
  (`ZoneBounds::cap_below_shards` in `failover/zone_loop/config.rs`), or `census` reads at least `cap` and a shard
  row reads `CensusFull`; `{approver}` agrees to the new value, its load and the census entries it admits, which can
  be one for every shard the directory lists (Action) and which a later lower cap leaves listed.
  The plan names `CensusFull` before it tries a candidate, so the row does not show whether a candidate passes the
  planner's other checks; since the raise is irreversible, read them first for each shard row that reads
  `CensusFull`, as the capacity proof of [RB-host-replacement](RB-host-replacement.md#the-capacity-proof-of-step-4)
  lists them. That list is written for a standby need, its incumbent included, and it reads otherwise in one case
  here (`Zone::choose` in `failover/zone_loop/plan.rs`). Item 4 holds for a standby need alone: for a shard whose
  need is fresh, count a candidate in any partition and color. And where the record of a shard with no census
  entry names a standby that holds a live attach of the active volume, that host is the shard's one candidate
  until the loop reads it lost, as the incumbent that list names (`Zone::incumbent`, same file): count no other
  host for it, and prove it as that list proves an incumbent that the shard record names standby. A shard with no
  such candidate stays without a standby after the raise, under its own blocker.
  No fence is in flight: the restart of this step starts each one again, 620 s from the new run's first survey at
  the default configuration, and the lost owner's shards stay down for that time. Read `part.owners_ended` in a
  `status.json` whose `part.flags.store` reads `true`, and wait where it is above 0;
  [what a restart costs](RB-control-plane.md#what-the-code-does) states what such a count asks on a tree whose
  reconciler takes no step of a fence.
  Read it again at each new document. A fence that does not end is the page of its own alarm, `fence-overdue`
  ([RB-retirement](RB-retirement.md)), and this step waits for it. Read the count once more directly ahead of the
  restart: where it stands above 0 there, make no restart. Where this pass renamed no file, release what this step
  took and return to this line. Behind a rename, restore the previous file under the locks as the Rollback does
  beside a standing hold, release what this step took behind the shown restore and escalate to
  `{escalation_owner}` with the count: that
  rename fails the Target proof of every new pass until the unit runs under another `InvocationID`.
  No deploy work is in flight in the zone. `status.json` prints `gate` as null while the loop holds no deploy
  phase, which this service never opens, and otherwise as `gate.state` and `gate.reason` under their variant names
  ([the reconciler guide](../../agents/reconciler.md#status-output)). The check passes on `gate` null; on
  `gate.state` `Idle`, which the gate gives only while no wave is installed and no action is unreleased
  (`Gate::advance`); and on `gate.state` `Done` where the controller's record shows the installed color to be the
  last of its release's color order and no action is unreleased. On each, every command the controller sent has
  its decision read. On a non-null `gate` the check asks one thing more: no emergency stop of the zone waits at
  its accounts ([RB-emergency-stop](RB-emergency-stop.md) step 4). The gate's state does not show that:
  `Gate::unreleased` leaves out an abandoned action, so the gate reads `Idle` or `Done` while a request of that
  action can still withdraw its owner, and that runbook keeps the zone's dispatch stopped until each abandoned
  action is accounted for. An `Abandon` needs no emergency stop: the controller can send one by itself, and it
  ends the action and cancels no request ([RB-emergency-stop](RB-emergency-stop.md) step 1). So the check
  also reads the controller's action log for every `Abandon` it sent for the zone: `TBD - BLOCKS EXECUTION`, as
  that step reads it. Each is accounted for where the evidence of a run of RB-emergency-stop step 4 holds a proof
  for its action, where the evidence of [RB-wave](RB-wave.md) step 7 holds the target proof it was sent under, or
  where one of the three proofs of RB-emergency-stop step 4's Action shows for its action now. One that is not is
  an abandoned action whose request can still withdraw its owner: stop here and return once such a proof shows.
  That read holds for its tick alone. A `gate` that reads null needs no more: the loop then holds
  no deploy phase and refuses every command. While `gate` reads non-null the loop accepts a controller's command at
  any time and decides it on a later tick (`ZoneLoop::command`), so a `Start` sent after the read is either
  discarded undecided by the restart, or decided first, and the restart then finds a wave in flight. Where the
  check passes on a non-null `gate`, read first whether the zone's dispatch is already stopped and which
  procedure stopped it: `TBD - BLOCKS EXECUTION` (the read is the controller's, whose contract
  [RB-emergency-stop](RB-emergency-stop.md)'s Required access leaves open). Where another procedure stopped it,
  stop here and leave it stopped: that procedure resumes the dispatch by its own rule, as RB-emergency-stop does
  only after its step 4's accounts. Otherwise stop the zone's deploy dispatch at the controller with
  `{controller_stop}`, as [RB-emergency-stop](RB-emergency-stop.md) step 1 names it, and take the check again on
  a document that follows the deploy phase which decided the last command sent before the stop, with the decision
  read of every command sent before the stop. A document's `gate` is the outcome of the last deploy phase that ran
  before its tick (`fn status` in `failover/zone_loop/deploy.rs`), so the document of the tick whose deploy phase
  decides a command still shows the gate from before it, and a tick after the stop is not enough. An accepted
  `Start`, `Rollback` or `Handoff` among those decisions fails the second check, whatever the document reads.
  The decision reads the same where the command installed a wave or admitted a transfer and where it repeats one
  the gate already holds: the gate answers a copy of the highest `Start` or `Rollback` that it decided by that command's first answer, accepts one of an earlier color of the installed release, and changes nothing, and it answers a repeated `Handoff`
  with the action its first copy admitted (`Gate::start`, `Gate::command`). `status.json` prints neither the
  release nor the color, so this step does not tell a repeat from an install and fails on both. An accepted
  `Abandon` among those decisions is one of that read, and the second check passes only where it is accounted
  for. Keep the
  dispatch stopped through the restart and resume the dispatch from the stop this step set after the first
  document that follows. Where the second check does not pass, a command went out ahead of the stop: this step has
  sent no `Abandon`, so resume the dispatch from the stop this step set, stop here and return as the end of this
  paragraph states. A repeat leaves the
  gate as the first check read it, so behind one that return is due at once and the repeat costs one more pass of
  this step. A gate that installed a wave keeps one installed and never reads `Idle` again in that
  process: once the installed color settles it reads `Done`, after an earlier color as after the last, unless a
  latched halt or a hold input reads first, and `status.json` prints neither the release nor the color. The
  restart discards the loop's command queue and starts a new gate, which rebuilds the admitted actions from the
  action log and restores no wave, halt or verification state. After a `Done` of an earlier color the new gate
  holds neither the colors recorded done nor the restarts it verified, so it refuses the `Start` of the next
  color, with `Order` where no earlier check refuses it, until it again holds full evidence for every shard a host
  of each earlier color owns (`Gate::start`, `Gate::color_done`), as a second run of those colors' restarts gives
  it. So a `Done` of a release with a color left is a wave in flight, as is `Admitting` or `Verifying`; `Held` and
  `Halted` do not show whether a wave is installed, and the restart drops a latched halt. On any of these stop
  here, and return once `gate.state` reads `Idle`, or `Done` for the release's last color.
- **Target proof:** the service's configuration `{config}` for `{zone_name}`. The unit runs:
  `systemctl status kestrike-reconciler` reads active and new documents keep arriving; a `status.json` alone
  does not show it, since the file stays after the service stops. If publication is known to have stopped since this
  proof, clear holds and a matching state and `InvocationID` do not suffice for the raise. The directory on disk is
  the one the loop admitted: under `{directory_lock}`, held until the first document after the restart, the target
  proof of [editing the directory file](README.md#editing-the-directory-file) holds, by that section's reading,
  baseline
  and deadline and by no file time. A restart starts the directory succession chain again from the file on disk
  ([the reconciler guide](../../agents/reconciler.md#commands)), so it admits a file with no comparison, but for the bytes that the run ahead of it refused by succession. The
  document shows what the running process loaded and nothing of what the restart
  loads, which is `{config}` as it stands. So ahead of this step's edit, between the two replies that bracket
  the document, show that `{config}` is unchanged since the unit's start, by the comparison that
  [RB-control-plane step 2](RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage)
  makes, and that its `directory` reads `{directory_file}`, and keep a copy of the file as checked: record
  `sudo stat -c '%U %G %a' -- {config}` ahead of the edit and make the copy with `sudo cp -p -- {config} COPY`,
  which keeps the owner, the group and the mode, where a plain `cp` by root makes a file of root's whose mode
  root's umask cuts. A restart that
  returns the previous value under this lock, and a start behind an exit 2, load that copy, put back with the
  recorded owner, group and mode. A new pass of this step takes this whole proof again, the loaded file and the full
  path included. A rename over `{config}` and a put-back within one invocation fail it, even where the bytes are equal
  again. Removing a proposed file that was never renamed did not replace `{config}`; on a file system other than xfs
  and ext4 the change of its directory counts too. Make the copy ahead of the comparison's last readings: behind that
  step's readings ahead of a read, make the copy, read `directory` from the copy, show by `sudo cmp -- {config} COPY`,
  which exits 0, that `{config}` equals it, and then take the two change times and the resolution of the path once
  more. A file
  put at `{config}` ahead of the copy shows in those last readings, and one put there behind the copy in the
  `cmp` or in them. Where one of these is
  not shown, or the comparison of the proposed file that the Action makes does not hold, `{config}` stays as it
  stands: remove the proposed file, release `{directory_lock}` and resume the deploy dispatch from the stop that
  this step set.
- **Action:** write the proposed configuration into a new file of mode 0600 beside `{config}`, which no start
  reads: the copy with `population_cap` set to the approved cap, or with the member removed so the service takes
  the directory's shard count at its start. Compare the proposed file with the copy and with the approved cap: the
  two files differ in `population_cap` alone, that change is the approved one, and `{config}` still equals the copy.
  Where `{config}` holds no `population_cap` and `cap_below` reads non-null, a shard was added behind the unit's
  start and the member is absent already. Where removing the field is enough by the rule below, write no proposed
  file and change no name: the comparison is that `{config}` still equals the copy, `{approver}` agrees to the
  directory's shard count as the new value, and the restart of this Action alone takes that count, under the
  unit's lock, behind the read of its holds and behind the wait, which counts from the changes of `{config}` and
  of its parent directories as they stand. Where removing the field is not enough, the proposed file sets the explicit
  value. In each form, once this comparison holds and while `{directory_lock}` is held, note two settings of
  `population_cap`: the one that stands in `{config}`, from the Target proof's copy, and the approved one, each as a
  value or as the member's absence. Take the note ahead of any removal, rename or release; each record of a stop uses
  it and reads neither setting again. If new documents are known to have stopped arriving since the Target proof, do
  not give the raise's restart, even where the holds are clear and the state and `InvocationID` match. Before the
  rename, remove the proposed file if one was made. After the rename, identify this pass's install, put the kept copy back under the unit's lock and show
  `{config}` equal to it. If that cannot be shown, escalate to `{escalation_owner}` and do not call the raise
  withdrawn. After the releases that the Deviation names, go to
  [RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service) with the cap record
  where an entry point of that runbook fired, and otherwise escalate the stopped publication to
  `{escalation_owner}`. For a referral under that entry condition, if the next start would change the cap or its
  effective cap is unknown, refer for diagnosis only, keep a stopped unit stopped and escalate to
  `{escalation_owner}`. The rename itself
  waits for the comparison of the proposed file with the copy and with the approved cap.
  Only behind that comparison, and under the unit's lock taken ahead of the rename as stated below, give the
  proposed file the owner and the mode of `{config}` and rename it over `{config}`. The unit's next start, whoever
  makes it, loads what stands at that name. Before the rename, after setting the proposed file's owner and mode,
  record its device and inode, digest, owner, group and mode. Before every restore this step owes, show under the
  locks that `{config}` still names the recorded device and inode with the recorded bytes, owner, group and mode. This
  applies to a stopped unit, a failed clock wait and a standing hold as well as to the restore for a positive final
  fence count. If any part differs or cannot be checked, overwrite nothing and issue no start or restart. Record the
  withheld restore and escalate to `{escalation_owner}`. The Target proof's copy stands in a directory that is no
  parent directory of `{config}`. Then wait until `date -u +%s` on `{reconciler_host}` reads 2 or more above the
  changes of `{config}` and of each parent directory of its path (`sudo stat -c '%Z' --` on each), and give no restart
  yet. The wait keeps the edit two whole
  seconds below the new run's start, which the comparison of
  [RB-control-plane step 2](RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage)
  asks of a change that it counts as ahead of the start. After the wait, with or without a rename, keep the unit's
  lock held from the clear read of its holds. Read the state, `Job` and `InvocationID` first. Restart
  only on `active`, an empty `Job` and the selected `InvocationID`, all in one reply. In this Action use this pass's
  proved invocation. For an undo under the original directory lock use the invocation that loaded the
  raise. If the unit reply bars restart, follow its branch without reading a count; wait for no new document and do not
  return to the Precondition. Otherwise read and record the count once, directly ahead of the restart:
  `part.owners_ended` in the standing `status.json` with `part.flags.store` reading `true`. Above zero follow the
  Precondition. If unread, record that and take the branch below for a state reply that cannot be read, with its
  put-back, its releases and its escalation. For
  `active` under another `InvocationID`, give no restart and escalate to `{escalation_owner}`. A start after a rename
  may have loaded the edit; in the no-proposal form a start may already have taken the directory's current shard count
  from the unchanged configuration. Do not treat the different active run as stopped or the raise as withdrawn. Where
  that reply reads `inactive` or `failed`, with or without a rename, give no restart and no start here: take the
  Deviation's case that opens "The unit is inactive or failed before the restart", which holds the put-back, the
  releases, the record and the referral. Only behind the matching `active` reply, and a count that reads 0 with
  `part.flags.store` `true`, give the restart: `sudo systemctl --job-mode=fail try-restart kestrike-reconciler`. Where
  the service manager finds the unit `inactive` or `failed`, the command does nothing and can still report success.
  Where a conflicting job is queued, as a stop is, the command is refused: it exits above 0 with an error that reads
  `is destructive`, and the queued job stands. It compares no `InvocationID`: a unit that ended and came back under
  another one between the read and the command is restarted. Time the command's start and its return, record its exit
  status and what it printed, then at once read and time
  `systemctl show --all -p ActiveState -p SubState -p Job -p InvocationID kestrike-reconciler`, and take one branch by
  that reply. Behind a refusal nothing was restarted, and this step gives no second try: it is a stop ahead of the
  restart. Take the reply as the state reply ahead of the command, and the selected `InvocationID` beside `active` as
  the proved run with a `Job` that is not empty, also where that job is gone. Another `InvocationID` than the selected
  one beside `active`, behind a command that succeeded: follow the Expected invariant, the Timeout and the Deviation
  for that invocation, which this command need not have started. Note the `cap` of its document as that run's, and as
  this restart's only where the journal shows this restart as its start. Where that run ends ahead of its first
  document, or the reply shows a different nonempty `InvocationID` beside `inactive` or `failed` behind such a command,
  read the unit's journal. Where it shows exit 2 for that invocation, take the Deviation's case of an exit 2 at once and
  wait for no document; for every other ending take its branch for a run that ends ahead of its first document. This
  command's restart is shown as the start of that invocation only where the selected run's `Stopped` line and the
  invocation's `Started` line carry the same `JOB_ID` in the journal, both inside the command's time:
  `journalctl _PID=1 UNIT=kestrike-reconciler.service --no-pager -o json --output-fields=MESSAGE,INVOCATION_ID,JOB_ID`.
  Another job's restart inside that time can pass as this one, and the put-back holds there too: its run read the file
  that this step had put in place, and its own exit names the check. Where the numbers differ or one of the two lines is
  not read, as in a journal that does not reach back, it is not
  shown: overwrite nothing and start nothing. A later start time does not identify the restart. The selected one
  beside `inactive` or `failed`, behind a command that succeeded: no restart was made, so take the Deviation's case
  that opens "The unit is inactive or failed before the restart". An empty `InvocationID` beside one of the two behind
  such a command goes by the journal: with a `Started` line behind the selected run's by the branch of another
  `InvocationID`, with none by this one, and where the selected run's own `Started` line is not read, as a restart that
  is not shown. Every other result, an empty `InvocationID` beside any other state, a command that failed with another
  error or has not returned at 600 s, a missing property, a failed read and a unit between two states among them: give
  no second restart and no start, overwrite nothing, keep each lock that is held and the dispatch stop that this step
  set, and hand them to `{escalation_owner}` with the record. A report hands over no lock: wherever this step hands one
  over, `{oncall}` stays with the shell that holds it and names in the hand-over the person, the host, the shell and
  each of descriptors 8 and 9 that is open. Where the renamed file is shown neither as loaded nor as taken back, its
  put-back goes over as owed until one of the two is shown, with the kept copy, its digest and the installed file's
  recorded identity, for the comparison ahead of it. With that contact `{oncall}` closes each descriptor there by its
  own event and at no word alone: 8 at the return of a command that was still out, else behind the put-back that is
  owed; 9 behind that put-back and, where a start was given or a restart that was not refused, also behind the first
  document of a run of the unit that began behind that command, where the unit is shown stopped, or by the Timeout's
  case. Each start behind the previous file put back takes the same wait, ahead of its read of the unit's holds. Where
  the clock does not read so behind `sleep 10`, put the previous file back, start nothing and escalate to
  `{escalation_owner}`. A file that is back already is not put back again. If the state reply ahead of the command
  cannot be read, shows the proved run `active` with a `Job` that is not empty, or shows a state other than `active`,
  `inactive` and `failed`, as for a unit between two runs, give no restart and no start. Before the rename, remove the
  proposed file if one was made. After the rename, first
  identify this pass's install under the unit's lock. If it differs or cannot be read, overwrite nothing. Otherwise
  put the kept copy back and show `{config}` equal to it. If the restore cannot be shown, record that and escalate to
  `{escalation_owner}`. Behind the shown restore, or at once where none is owed, release the unit's lock and
  `{directory_lock}` and resume the dispatch from the stop this step set. In each of these cases send the reply as
  read to `{escalation_owner}`, and do not treat it as the exit status of a stopped unit. The service reads
  its configuration once, at its start ([the reconciler guide](../../agents/reconciler.md#configuration-file)).
  The restart starts the file that the unit's `ExecStart=` names as it stands on disk and waits for no reader
  check: the status reader entry of
  [RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares)
  gates an install and holds no start. The same holds for each further start that this step issues, the start
  behind an exit 2 with the previous file restored and the restart that returns the previous value among them.
  Time every read of the unit's holds, starting with the read before the rename, whether clear, standing or unread. If
  the lock is not taken, time the last try instead; it is not a read of the holds. Take the unit's lock and read its
  holds, by the rule of [RB-store-degraded](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore) step
  R1, ahead of the rename over `{config}`, behind `{directory_lock}`, and keep the lock through
  the rename and the restart. Under the lock and ahead of the rename, read
  the unit's state and `InvocationID` once more and compare them with the target proof's reply: where they
  differ, rename nothing, remove the proposed file and stop. Release it, `exec 8<&-`, once the restart's command has
  returned, behind an exit 2 as well. `{directory_lock}` goes back behind the
  first document that follows or where the Deviation says so. Even the state and invocation sampled after the wait can
  change before the restart; the unit's lock does not keep the service manager from starting another run. Take the lock
  the same way ahead of each later restore of the previous file and each later start of this step, and keep it through
  both: under `{directory_lock}`, with the holds read again ahead of the first act, since step R1 can have lodged one in
  between. Give the start of the restored file as `sudo systemctl --job-mode=fail start kestrike-reconciler`, which is
  refused where a stop is queued. Release the lock once that command has returned; every outcome of it but 0, a refusal
  among them, goes by the branch that opens "Every other result", with no second try. The lock excludes its holders
  alone: the service manager's automatic restart takes none. The holder of a lock that is not taken is found by the
  listing of [step R1's Action](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore), which goes into
  the record of the stop. Where the lock is not taken, rename nothing over `{config}`,
  restart nothing and start nothing, and ahead of the rename remove the proposed file. Where a hold stands by that
  rule, first take the two unit words and the time as the paragraph "Where the hold was read" asks, if the hold was
  read, while the unit's lock is held. Then, also where the hold's file could not be read, restore the previous file
  under the lock where one is owed, restart nothing and start nothing, and escalate a unit whose file cannot be read
  to `{escalation_owner}`. Ahead of the rename none is owed: remove the proposed file, and `{config}` stays as it was.
  No restart is made there, so no first document follows one: behind the restore of the previous file, or at
  once where none is owed, `{oncall}` closes descriptor 8 where it is open (`exec 8<&-`), which releases the unit's
  lock where this shell holds it, then releases `{directory_lock}` and resumes the deploy dispatch from the stop that
  this step set, as the Deviation rules for a stop of this step ahead of the restart, and records each of them with
  its time. Where the hold was read, read the unit's `systemctl is-active kestrike-reconciler` and
  `systemctl is-enabled kestrike-reconciler` words, each by a command of its own, and the time directly behind that read,
  ahead of any put-back and of the release of the unit's lock; keep each word that is printed, also where its command
  exits above 0. Where the first
  reads `active`, `activating`, `reloading` or `deactivating`, also send `{escalation_owner}` the hold's lines, both words
  and the time of the read.
  [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) says how that contact reaches the
  restore's run; the unit is not referred there. This read stops no unit: a unit in one of those four states may run on
  until a run of [step R1](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore) or the restore's
  contacts act.
  Where this step stops at the unit's lock or at the read of its holds, ahead of the rename over `{config}`,
  `{oncall}` puts the record of that stop into `{evidence_store}` with both settings of `population_cap`, as noted at
  the comparison: the one that stood in `{config}`, from the Target proof's copy, and the approved one, whether or not
  a proposed file was written, each as a value or as the member's absence. If the state or `InvocationID` differs at
  the comparison before rename, `{oncall}` records in `{evidence_store}` the Target proof's reply and the comparison
  reply as read, with their times; the standing and the approved `population_cap` settings, as noted at the
  comparison, each as a value or an absence; and removal of the proposal without a rename or restart. If no proposal
  was written, do not claim a removal. After discarding a proposal or putting the file back without a start, do not
  restart to make the proof pass. A new pass takes the Target proof again, including the loaded-file and path
  comparison; equality after put-back does not
  undo the rename in that invocation. Behind each start, read the run's `status_schema=` line and take the
  running-file record where none names the
  file that runs: that entry states the record with its access, its evidence and its unread outcome.
  Whatever `cap_below` reads, the new value is at least the directory's shard count plus the entries of shards the
  directory does not list that the census keeps. The cap counts every entry, those among them (What the code
  does). On a document with no `Unobserved` row, `census` less the shard rows that print a `target` is the number
  of all unlisted entries, those the census's own rule frees included: it bounds the kept ones from above and
  does not count them. An `Unobserved` row prints a null `target` whatever entry its shard holds (`plan` in
  `failover/zone_loop/plan.rs`), and this step's target proof admits one of source `Store`: there the difference
  reads above that number by one for each such row whose shard holds an entry, so on such a document take the
  number from the census record's read below alone. An unlisted
  entry beside a shard record of shared reach that the rule frees is no reason for a raise. Each tick that plans steps gives one unlisted entry a
  release step, and the turns run over every unlisted entry in shard order, the kept ones included: over an
  unchanged census, `n` such ticks in a row give each of `n` unlisted entries one turn (`Zone::release_outside`
  in `failover/zone_loop/plan.rs`). A turn on an entry of a shared-reach shard that the rule frees drops it, on a write the listed shards
  leave, and its place then admits a listed shard; a turn on a kept entry releases none, and a turn on an entry
  beside a shard record of single reach is refused `SingleReach` (`Reconciler::release`
  in `failover/reconcile.rs`, which the loop's `Step::Release` calls in `failover/zone_loop/actuate.rs`). Read
  the census record and, for each unlisted entry, its shard record and that record's active volume record, and
  count the entries the rule keeps (What the code does); an unlisted entry beside a shard record of single reach
  counts as kept. On this tree no process runs the release: until the gate opens every unlisted entry
  stays, and the count is all of them. Under that value every shard the directory lists can hold an entry once
  the entries the rule frees have left, so no order of admission and no later need leaves one of them refused.
  Where the cap is at or above the directory's shard count and the rule frees every unlisted entry, do not raise
  it: once the gate opens, read step 1 again after the releases, one a tick at most. Removing the field is enough
  only where no such entry stands. Where one does, the shard count falls short by their number. Under a non-null
  `cap_below` a raise to the shard count leaves up to that many listed shards reading `CensusFull`. Where
  `cap_below` reads null and the census is full, removing the field gives the directory's shard count again and
  leaves the census full. Set the explicit value in both cases.
  A kept entry stays until its shard's record changes or, where its host's live attach of the record's active
  volume is what keeps it, until that attach ends or the loop reads the host lost: the release counts a host it
  reads lost as holding no live attach (`Reconciler::release`, with the loss evidence of `Tick::lost` in
  `failover/zone_loop/actuate.rs`). No operator act of this runbook moves any of the three, so the part of this
  raise that passes a kept entry stands as long: this raise is irreversible as every raise of this step is.
  An entry kept beside a shard record of single reach stays whatever its host reads, since the release refuses
  it on every turn, and no operator act of this runbook moves it.
  This step takes no smaller value, because the operator cannot fix which shards a smaller one admits. Each tick
  the plan takes the shards that have no census entry in its own order: a fresh need first, then the longer
  `exposure_us`, then the owner with more shards past `E = 0` that lack a live named standby whose pair is
  enrolled, then the lower shard number. The owner's count takes its shards past `E = 0` that `Zone::protected`
  reads unprotected, which leaves out every shard of `Instance` or `Attached` reach.
  Each one whose candidate passes the planner's other checks takes a place, until the census reaches the cap
  (`plan` and `Zone::admit` in `failover/zone_loop/plan.rs`). A shard that comes to need a standby between the
  approver's read and the restart, or after it, takes its turn in that order, a fresh need ahead of every row read
  before. And the order holds no place for a start that opens a new attach: in a tick where the attach window is
  spent (`attach_starts_per_window` new starts within `attach_window_us`, 16 within 600 s by default), or where
  `holds.operator` or `holds.zone_host` reads true, the plan passes that start over and counts no place for it,
  and a later row whose candidate holds a live attach of its active volume takes the place. The row of a start
  that the full window passes over prints `limit` as `AttachStartsPerWindow`. A smaller value can so admit an
  entry nobody agreed to and leave an intended shard refused, with
  `census-refused-full` still firing. A cap the owner keeps below the shard count is step 4's.
  A census holds at most 4096 entries, and the service refuses a `population_cap` above 4096: it exits 2 at its
  start, and the unit starts it again after no exit of 2, so the zone has no reconciler until the previous file is
  back (`MAX_SLOTS` in `failover/standbys.rs`, `ZoneConfig::validate`;
  [the reconciler guide](../../agents/reconciler.md#deployment)). Where the value this step needs is above 4096,
  as it is once the directory's shard count and the unlisted entries the census keeps pass it together, stop
  before the edit and escalate to `{escalation_owner}`: no cap then admits every listed shard until one of those
  entries leaves by the census's own rule.
- **Expected invariant:** the new value is above 0 and at most 4096 (`ZoneConfig::validate`); `cap` in the next
  document reads it. Behind a returned file `cap` reads what that file gives: its `population_cap`, or without one the
  directory's shard count. Each resumption of the dispatch behind a document waits for that read of `cap`.
- **Timeout:** ten tick periods (`tick_us`, default 10 s) after the restart. No later start moves that deadline; where
  it has passed ahead of the restored file's start or the undo's restart, ten more count from that command. The first
  document comes within two where the first tick does not run over
  ([the reconciler guide](../../agents/reconciler.md#a-tick-that-runs-over)).
- **Deviation:** the unit reads `active` at the Timeout's end and no document of the new run stands: that is no
  failure of the raise. Restart nothing, stop nothing and take no Rollback. Release `{directory_lock}`, leave
  the deploy dispatch stopped, and go to
  [RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service), which the ticket
  `status-absent` opens as well. Behind the first document of the new run read `cap` and resume the dispatch
  from the stop this step set. With no document, no shown end of the run and no `active` reply at the Timeout's end,
  as where the undo's state is still unread or in a transition, keep `{directory_lock}` and the dispatch stop and hand
  both to `{escalation_owner}` in the watched shell, as the Action hands over a lock. The unit is inactive or failed
  before the restart, or behind a restart's command that did nothing: do not restart it here; a `restart` starts a
  stopped unit. Do not start it here. If this pass owes a put-back, `{oncall}` identifies its install at `{config}`,
  restores the Target proof's copy with its recorded owner, group and mode, and shows equality. If the undo put it
  back, use its comparison; do not restore twice. With no rename, report no put-back; in the no-proposal form show
  `{config}` still equals the copy. Keep the unit's lock from the clear hold read through comparison. If released
  before restore, retake it and reread the holds. On a hold follow the Action for a hold without referral; without the
  lock do not restore. After a shown restore, or when a restore is not owed, `{oncall}` releases the unit's lock
  (`exec 8<&-`) and `{directory_lock}` where held and resumes dispatch from any stop this step set, without waiting
  for a document. In `{evidence_store}` record `{oncall}`, `{approver}`, both `population_cap` settings as noted at
  the comparison (value or absence), state and `InvocationID` and hold read with their times, fence count if read,
  file disposition and comparison, release and resumption times, and whether the restart's command was given. Where it
  was, record its exit status and the reply behind it, and that no further start or restart was given; else record
  that this exit gave neither. If a start may have read the edit, record that doubt and escalate to
  `{escalation_owner}`; do not call the raise withdrawn. Record an absent cap
  in the copy: a start of it takes the directory's shard count. An unshown restore or a start that would change the
  cap clears no start: record that. Refer a pass that renamed a proposed file only after the shown restore, the
  releases and the record. Unless a hold stops it, refer every other stopped unit too, after the releases and the
  record. For each unit referred, pass the cap record with the referral. If the next start would change the cap or its
  effective cap is unknown, refer for diagnosis only, keep the unit stopped and escalate to `{escalation_owner}`.
  Otherwise [RB-control-plane](RB-control-plane.md) step 3 decides by its exit status whether it
  may start. For a transition, another non-active state outside `inactive` and `failed`, or an unreadable reply, do
  not restart or start. Ahead of the restart's command, if this pass installed a proposal, first identify that install
  under the lock, restore the previous `{config}` from the kept copy and show equality. If the install differs or is
  unreadable, overwrite nothing; escalate any restore not shown. Behind that command the Action's branch that opens
  "Every other result" hands the put-back over. Send the state or failed read to `{escalation_owner}`, not to the
  stopped-unit referral on an assumed exit. The directory proof fails: stop. Every stop of this step ahead of the
  restart releases the unit's lock and `{directory_lock}`, where held, behind its shown restore or at once where none
  is owed, and resumes the deploy dispatch from the stop that this step set. At such a stop, where a restore is owed
  and not shown, keep each of the two locks that is held and that dispatch stop, and hand them to `{escalation_owner}`
  with the record. Where, at such a stop, a run under another `InvocationID` is `active` behind this pass's rename,
  that alone owes no restore: release each lock that is held, unless a restore owed for another cause is not shown,
  record which file stands at `{config}`, where that is shown, and that the run may have loaded it, and leave the
  dispatch stop to `{escalation_owner}`. The proof's baseline is the first document
  read under `{directory_lock}` whose
  `run.invocation` equals the `InvocationID` of the `active` reply. One deadline holds for each later reading of
  this proof: three tick periods behind the read of that baseline. At it, and where the unit has started again under
  another `InvocationID`, release `{directory_lock}`, change nothing, and escalate to `{escalation_owner}` with the
  baseline and the last document. Under a `run.directory` that reads another path than `{directory_file}`, or
  `null`, attribute no refusal to `{directory_file}`: change nothing and escalate at once to `{escalation_owner}`
  with the path printed. A document less than two ticks above the baseline says nothing of the file on disk, and one
  that admits another `version` than the file's decides nothing: read the next tick's. On a document two or more
  above, act on `directory_read` alone. `unread`: keep the file as it is and escalate to `{escalation_owner}`.
  `refused`, where this step's operator wrote the file: make that section's repair of a refused edit. `refused`,
  where the operator wrote no directory file: no edit's previous content stands to restore, so change nothing and
  escalate to `{escalation_owner}` with the document and its `check` or `succession`. The journal's line of that
  `tick` is evidence of the cause and decides nothing. The service exits 2 after the restart: read
  the program's line ahead of that exit in the journal, which stands behind the path of `{config}`, and make
  no read of `status.json` or of any other name in `{state_dir}` behind that exit, as
  [RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service) rules. Where the run
  that exited read the returned file, behind the undo's restart or the start of the restored file, no restore is owed:
  make no comparison and take the branch below for such a run. Before the exit-2 restore, identify `{config}` under
  the lock as this pass's installed file by the Action's comparison. If it differs or cannot be identified, overwrite
  nothing and start nothing; record that refusal and escalate. An exit 2 is the refusal of any check of the load, so,
  under the unit's lock and behind the read of the unit's holds that the Action states, restore the previous
  `{config}` and start
  it behind the Action's wait, only where the
  line names a check that this edit failed: `zone configuration refused: Zero(PopulationCap)`, a cap of 0 or
  a removed `population_cap` over a directory file that lists no shard;
  `zone configuration refused: PopulationCap`, a cap above 4096; a `configuration file: ...` line that names
  a line and a column, a syntax or field error of the edited file; or
  `configuration file: it belongs to a user other than root and this process's user`,
  `configuration file: its group or others may write it` or
  `configuration file: the reopen of the checked file through /proc/thread-self/fd: Permission denied (os error 13)`,
  where the edit's write changed the file's owner or
  mode. An executable that prints the reopen line prints `Permission denied (os error 13)` directly behind
  `configuration file: ` only for a directory of the path that its user cannot search, which this edit's
  write does not change. An executable of an earlier build prints that shorter line for a file its user
  cannot read as well, and the line does not tell the two apart. So behind the shorter line read the owner,
  the group and the mode of `{config}` and of the previous file as this step kept it,
  `sudo stat -c '%U %G %a' -- FILE` on each: where the two readings differ and the reading of `{config}`
  denies the service's user the read, the line names a check that this edit failed. Where the readings are
  equal, where one of them is not at hand, or where `{config}` grants that user the read, it names none. The read shows the owner, the group and the mode bits alone: an access list on the file that denies the service's user is in none of the three and is not seen by it. Record a `configuration file: ...` line that names a line and a column by the exit status and its
  opening words alone, and copy no word of it, as
  [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) rules: a line that an
  earlier build wrote can quote a value of the file. Every other line names a check that this edit did not
  fail, as a `directory file: ...` line, a line on another field and a line on an input that stands in the state
  directory do. For such a line, where no line can be read, where this command's restart is not shown as the start of
  that run, where the wait ahead of the restored file's start fails, where that start or the undo's restart exits 2 as
  well, and where a run behind the restart, the undo's restart or that start ends ahead of its first document in any
  other way than by exit 2, which ends the wait, restore nothing more and start nothing: keep a stopped unit stopped,
  release its lock where held and go to RB-control-plane step 3 with the run's exit and the cap record, also where
  another run is live by then. Behind a failed wait that referral is for diagnosis only, and the unit stays stopped.
  Keep `{directory_lock}` held in this shell through that step, whose repair of the directory file runs as a caller that
  holds the lock, and keep the deploy dispatch stopped, since a stopped unit decides no command. Release the lock and
  resume the dispatch from the stop this step set behind the first document of the run that step starts. A run that the
  service manager starts by itself meanwhile counts as that run. Read `cap` in that document ahead of both. Where that
  step ends with the unit stopped, release the lock, leave the dispatch stopped and hand the unit and that stop to
  `{escalation_owner}` with this step's record. Where it ends with no such document and the unit not stopped, the
  Timeout's case takes a unit that reads `active`, no earlier than at the Timeout's end; in every other state hand the
  lock and that stop to `{escalation_owner}` in the watched shell. An exit 2 whose line names
  a check this edit failed can meet two stops. Ahead of the restore, if the unit's lock is not taken, this step leaves
  `{config}` untouched and starts nothing; report the edit as still installed only if shown. If the lock is taken and a
  hold stands by step R1's rule, identify this pass's install, put the kept copy back under the lock, show equality and
  start nothing. The second stop is after the put-back and the wait, at the locked hold read immediately ahead of
  the start. If a hold stands, the lock is not taken, or a return of step R1 for this unit on this host is outstanding
  by the whole rule of [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service)'s Action, an
  `end` line marked `left`, an owed boot setting and an unread record among them, or that Action's start rule does not
  permit this start, also where its read of the unit's journal fails or prints no `Started` line, this step leaves the
  returned file untouched and gives no
  start. After either stop, once every hold has ended and no restore is owed, if the unit is still stopped, go to
  [RB-control-plane](RB-control-plane.md) step 3 by exit status. Before a start it calls for, that step must obtain
  `Table.TableId` matching the recorded `TableId` for each outstanding `left` run where due. An unidentified run, a
  missing ID or a failed read does not clear the start. The final locked read immediately ahead of the start must show
  clear holds, no unchecked outstanding `left` run and the same recorded `TableId` for each run checked. At either of
  those stops record what the locked read showed, or what could not be read, the restore made, withheld or not owed,
  which file was left as far as shown, and that no start followed. After a shown restore, or at once if a restore is
  not owed, `{oncall}` releases the locks this step holds, including `{directory_lock}`, and resumes the dispatch from
  the stop this step set; record both dispositions and their times in `{evidence_store}`. If the unit's lock was not
  taken or the comparison failed while a restore is still owed, do not treat it as completed: hand the unresolved
  restore, each lock that this step still holds, the unit's lock and `{directory_lock}` alike, and this step's dispatch
  stop, as applicable, to `{escalation_owner}` and record
  that handoff. After the raise a row that reads `Enrolling` or
  `Protected` can carry a host-side blocker (What the code does). A row with no blocker is the met reading and
  opens no procedure: a shard with no held restart, no hold on its owner's entry and no standby that suspects
  itself has none (`Zone::host_side`). A row that carries one of the blockers below shows that blocker's reading,
  no failure of the raise and no observation: open its procedure. `RestartHeld`, a restart of the shard held on an
  attempt bump of unknown outcome: [RB-unknown-write](RB-unknown-write.md), whose entry conditions name the blocker.
  `RecordedHolderHold`, an owner entry that withdrew for a recorded holder or holds on a restart refused
  `recorded-holder` outside its lineage arm, or `unfenced`: [a recorded-holder hold](RB-blocker.md#a-recorded-holder-hold).
  `SelfSuspect`, a named standby that suspects itself while the owner reads other than live or reports itself
  unhealthy: [a host that suspects itself](RB-blocker.md#a-host-that-suspects-itself). `DeviceFailureHold`, an
  owner entry held on its device: [RB-hold-device](RB-hold-device.md#step-d1-read-the-hold). `QuorumUnreachable`
  on a `Protected` row, which stands there in place of the host-side blocker: the loop reads the owner lost, and
  the shard's named standby, which can be the host the raise admitted, can draw probers from fewer than two
  partitions (`Zone::protected_blocker`, which reads that standby's `SelfSuspect` ahead of it):
  [a lost owner whose standby cannot gather a quorum](RB-blocker.md#a-lost-owner-whose-standby-cannot-gather-a-quorum).
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none for the census: from the first entry the raised cap admits, the step cannot
  be returned. The previous file and a restart return the configured value alone; each entry the raised cap
  admitted stays listed under the lower cap until `Census::released` frees it by its own rule. If the kept copy omits
  `population_cap`, a start from it takes the directory's shard count at that start, not necessarily the earlier
  number. Behind the form with
  no proposed file the previous file holds no `population_cap`, so the earlier cap comes back only as an explicit
  `population_cap`. Behind the release of
  `{directory_lock}` the return of the cap is an edit of its own, since `{config}` and the directory file can have
  changed: under a new lock take the Precondition's deploy checks, the Target proof with a new copy, and the Action
  from the proposed file to the restart, with the previous value as the approved one. Before an owed restore under the
  original lock, including a file-only undo, compare `{config}` to this pass's installed file as in the Action. If it
  differs or cannot be identified, withhold overwrite and start, record the file as read and escalate, with each lock
  that is held and the dispatch stop as the Deviation hands them over. While a hold of
  [RB-store-degraded](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore) step R1 stands for
  the unit, read under the unit's lock by that step's rule, this undo restores the file under that lock and starts nothing. It makes no
  restart, so no first document follows one: behind the shown restore `{oncall}` closes the unit's lock (`exec 8<&-`),
  releases `{directory_lock}` where held, resumes the dispatch where this step stopped it, and records each of them
  with its time. The restored value takes effect at the unit's next start, which waits for the end of step R1's hold.
  The service manager's automatic restart waits for none. For this file-only undo record the `population_cap` value or
  absence left on disk separately from the cap last shown loaded; mark the latter unknown if not shown. Returning the
  file without a start does not show that the service loaded it.
  If the undo cannot take the unit's lock while a restore is owed, withhold the restore and the start. Record the time
  of the last lock attempt; it gives no verdict on a hold. Record which file was left as far as shown. Hand the
  outstanding restore to `{escalation_owner}`, with `{directory_lock}` if still held and any dispatch stop this step
  set. Record that unresolved handoff. If the copy is back already and a hold or a lock not taken blocks the start,
  leave the copy in place and give no start. Record release and resumption times where due; do not call that stop a
  withheld restore. Where the read of the unit's holds shows none standing, read the unit's state ahead of the restart
  that returns the previous value while this step still holds `{directory_lock}`, under the unit's lock that the
  Action takes ahead of each later start: take `Job` and `InvocationID` from the same reply. If the state is
  unreadable, reads `active` and fails the Action's condition for a restart, or falls outside `active`, `inactive` and
  `failed`, including between runs, leave the returned file in place, start and restart nothing and escalate with the
  reply as read. Do the same where the Action's wait fails. Close the unit's lock; `{directory_lock}` and the dispatch
  stop go as behind the raise's restart, by its first document, the Timeout's end or the run's end, each as the
  Deviation says. Where it reads inactive or failed, do not restart the unit here, show that `{config}` already equals
  the Target proof's kept copy without restoring it again, and leave it to
  the Deviation's case that opens "The unit is inactive or failed before the restart". Even a final reply with the
  state and `InvocationID` read together under the original lock cannot show that they will stay the same until the
  undo's restart. So the undo gives the Action's command,
  `sudo systemctl --job-mode=fail try-restart kestrike-reconciler`, with the read behind it and that read's branches,
  where the selected `InvocationID` is the one of the invocation that loaded the raise. A restart resets
  the service's process memory: follow [RB-control-plane](RB-control-plane.md) step 4 after it.
- **Evidence:** both configuration values, each with the file or the approval it came from, by the note at the
  comparison where one was made, or "unknown", only beside the reason why its evidence is not there; each restart's
  command with its time, its exit status, what it printed and the reply behind it, and behind an exit 2 the two journal
  lines with their `JOB_ID`, or why there is no such pair, as behind a plain start or in a journal that does not reach
  back; for a file-only undo, the setting left on disk (value or absence) and, separately, the cap last shown
  loaded, marked unknown if not shown; the readings of the target proof and of the baseline, each as read: the unit's
  replies. Record each document's `.tick` as read. Identify the baseline by its
  tick and its `.run.invocation` matching the `InvocationID` of the `active` reply. If a document decides the proof,
  identify it by its own tick. Where the shell's `date -u +%s` count was taken, record it with its UTC time,
  separately from document time. For each document, even if it decides nothing, record what the read returned of
  these: its `run` and `directory_read` members
  and its whole seconds with their time in UTC ([the recipe](README.md#reading-the-reconciler-status)). At a stop
  before the exit-2 restore or its following start, or when a lock or hold read stops the undo, record a standing hold
  or readable blocking condition as read; an unreadable `{hold_file}` blocks as a hold but leaves its lines unknown,
  and a lock not taken gives no hold verdict. State whether the restore was made and shown, withheld or not owed,
  which file was left (unknown if unshown), and that start was withheld. For the unit's lock, `{directory_lock}` and this step's
  dispatch stop record release and resumption times as applicable, or their unresolved disposition and handoff to
  `{escalation_owner}`. Record the time and outcome of every hold read: the first read even when clear, the reads
  before the exit-2 restore and before its start, and the undo's read. Distinguish clear holds, standing lines or a
  readable condition that blocks start, and a file that could not be read. Where the lock was not taken record the
  time of the last try and give no verdict on the holds. For a stop at the unit's lock or at the read of its holds
  ahead of the rename over `{config}`:
  the time of the read, or of the last try at the lock where it was not taken; any readable file condition
  that stood as a hold; the words that in this step no rename over `{config}`
  and no restart followed, and "no proposal written" or that the proposed file was removed, whichever happened; each
  `hold` line that stands, as read, or
  the words that `{hold_file}` could not be read or that the lock was not taken, with the holder listing from step
  R1's Action; and the escalation where
  this step makes one. For the pre-rename state or `InvocationID` mismatch: both replies as read with their times, the
  standing and proposed settings (value or absence), removal if a proposal was made, and that no rename or restart
  followed.

### Step 4: A cap below the shard count by choice

- **Effect:** READ-ONLY
- **Precondition:** the owner keeps a cap below the shard count.
- **Target proof:** `cap_below` in the document, which reads non-null and names the cap and the shard count.
- **Action:** record the decision. The row `census-cap-below-shards` fires once, at the first status whose
  `zones.flags.cap-below` reads true, and fires no second time while each later status reads it true, so the one
  firing stands for as long as the cap stays below the shard count; the row fires again once a status has ended
  the firing, as one that reads the flag false does (`run` of the reference evaluator in
  `failover/report/alarm_tests/mod.rs`). `census-near-cap` fires once the census reaches 90 % of the cap.
- **Expected invariant:** the shards past the cap run without a standby, in a named state.
- **Timeout:** none.
- **Deviation:** `{config}` holds no `population_cap`: nobody chose this cap. A shard was added behind the unit's
  start, and step 3 applies. To keep that cap, write it as `population_cap` under step 3's approval, by the copy,
  the proposed file, the locks and the rename of step 3, with no restart, ahead of the unit's next start, which
  takes the directory's count otherwise.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** step 3.
- **Evidence:** the decision.
