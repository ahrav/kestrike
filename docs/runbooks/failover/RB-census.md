# RB-census: census full and the standby cap

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 39 |
| Status | DRAFT |
| Outcome | A shard that needs only a standby keeps serving without one, in a named state. For a fresh need the loop counts the owner as lost; the need does not show whether the shard is served. The census admits each once the cap is raised or an entry is released by its recorded rule; no entry is evicted. A shard whose candidates fail another of the planner's checks then reads that blocker, which the full census had masked, and the procedure the Verification row names for that blocker takes it from there. A shard whose enrollment names no blocker shows its host-side blocker where it has one, which the full census had masked as well, and the procedure step 3's Deviation opens for that blocker takes it from there. A shard whose owner reads lost and that the raise leaves `Protected` with `QuorumUnreachable` goes by the procedure step 3's Deviation opens for that blocker. |
| Applies to / excludes | A zone whose standby census lists `population_cap` shards; a configured cap below the zone's shard count; and a census that is full under a cap at or above the directory's shard count, where `cap_below` reads null because entries of shards the directory does not list hold places (step 3). Excludes a shard with a slot that cannot attach ([RB-attach-slots](RB-attach-slots.md)). |
| Entry conditions | One of the entry points below. |
| Global abort | A step would remove a census entry by hand or edit the census record. |
| Required access | `{state_dir}`, `{config}` and control of the unit `kestrike-reconciler` on `{reconciler_host}`; for step 3 the zone's directory lock `{directory_lock}`, write access to `{hold_file}`, the unit's lock and the record of its holds, and `{directory_file}`, its modification time and its `version` for the target proof; `{store_read_role}` (the census read of step 1 and the shard and volume records of step 2); `{report_viewer}` (the owner entries of step 2); for step 3's read of the planner's other checks, what the capacity proof of [RB-host-replacement](RB-host-replacement.md#the-capacity-proof-of-step-4) reads: the content of `{directory_file}`, `{store_read_role}` for the shard, volume and census records and the replacement receipts, `{report_viewer}` for the candidates' reports, and `{ec2_read_role}` for its instance and attachment reads; for step 3's check that no deploy work is in flight, the read of each command's decision and of the gate's unreleased actions, as [RB-wave](RB-wave.md)'s row names it, and of the installed release's color order and its colors done: `TBD - BLOCKS EXECUTION`; and where that check passes on a non-null `gate`, the controller's stop of the zone's deploy dispatch, `{controller_stop}`, and its resume, and the read of whether that dispatch is already stopped and of the procedure that stopped it: `TBD - BLOCKS EXECUTION`; and on a non-null `gate` the read of the controller's action log for each `Abandon` it sent for the zone, as [RB-emergency-stop](RB-emergency-stop.md) step 1 reads it: `TBD - BLOCKS EXECUTION`; for the running-file record that step 3 takes behind a start, the access that the status reader entry of [RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares) states for that record. |
| Decision authority | `{oncall}` reads; `{oncall}` and `{approver}` change the cap. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED (step 3) |
| Execution ownership | `{oncall}` executes. |
| Verification | By the branch taken. A cap raise (step 3): `census-refused-full` and `census-cap-below-shards` stop; the shard rows move from `NoCandidate` with `CensusFull` to `Enrolling` or `Protected`, or to another blocker that the full census had masked, which is that blocker's reading and no failure of the raise. The plan names two kinds of blocker once the census no longer stops the shard. The enrollment names one of its own: `Placement`, `Headroom`, `DeviceFailureHold`, `PerHostCap`, `AttachClosed`, `ControlPlaneUnavailable` or `NoEligibleHost` (`Zone::enroll` and `Zone::choose` in `failover/zone_loop/plan.rs`). Each goes to its own procedure: `AttachClosed` to [RB-attach-slots](RB-attach-slots.md), `DeviceFailureHold` to [RB-hold-device](RB-hold-device.md#step-d1-read-the-hold), `ControlPlaneUnavailable` to [RB-control-plane](RB-control-plane.md), and every other one is an observation, recorded as the `no-standby-past-target` row of the standby-capacity guide reads it ([RB-route-standby-capacity](RB-route-standby-capacity.md)). A row that reads `Enrolling` with no blocker of the enrollment's own, or `Protected`, can show the shard's host-side blocker, which `CensusFull` stood ahead of: `RestartHeld`, `RecordedHolderHold`, `DeviceFailureHold` or `SelfSuspect` (`Zone::assess` and `Zone::host_side`). None of the four is an observation: `RestartHeld` goes to [RB-unknown-write](RB-unknown-write.md), `DeviceFailureHold` to RB-hold-device as above, and `RecordedHolderHold` and `SelfSuspect` each to the procedure step 3's Deviation opens for it. A `Protected` row whose owner reads lost while its named standby is short of a quorum reads that standby's `SelfSuspect` or else `QuorumUnreachable` in place of the host-side blocker (`Zone::protected_blocker`); `QuorumUnreachable` is no observation either and goes to the procedure step 3's Deviation opens for it. A cap kept below the shard count by choice (step 4): the recorded decision, `cap_below` reading non-null, which shows that the cap still stands below the shard count and shows no firing of `census-cap-below-shards`, and each shard past the cap reading a named state with its owner entry passing step 2's serving check unless its need is fresh. |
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
- A shard with no slot reads `NoCandidate` with the blocker `CensusFull`; FRESH-FIRST may withhold a standby
  re-reservation so a fresh need takes the freed place, and that shard reads `CensusFull` too
  (`failover/zone_loop/plan.rs`). So does a standby re-reservation that the tick leaves out because that fresh
  need took the in-flight unit or the start credit it needed, when the tick releases its entry. Both read
  `Enrolling` in phase `Unreserved` with `CensusFull`, ahead of the shard's host-side blocker. A re-reservation
  past the in-flight limit whose new attach the operator hold, the zone host hold or the full start window would
  stop anyway waits for that hold or window: under a hold it reads no `CensusFull`, and under the full window it
  reads `CensusFull` only when the fresh need took a start credit.
- A row prints one blocker: the enrollment's own or, where the enrollment names none, the shard's host-side
  blocker (`blocker.or(host_side)` in `Zone::assess`, `failover/zone_loop/plan.rs`). The row of a shard whose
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
  is at least K while `attach_window_us` stays as long as `standby_target_us`. An operator changes either field
  in `{config}`, and the service takes the file at its next start. The limits are members of `status.json` and
  of the status line alone: `status.sealed` holds neither, and the alarm rows read neither.

### Step 1: Read the census

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the zone `{zone_name}`.
- **Action:** read `census`, `cap`, `cap_below` and `inflight`, and the shard rows whose `blocker` is
  `CensusFull` ([reading the reconciler status](README.md#reading-the-reconciler-status)). Read the census record
  `standbys#<zone number>` if its entries are needed ([reading a store record](README.md#reading-a-store-record)).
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
  attempt count. The owner serves where that entry passes the serving check, which reads three of its fields:
  `entries.serving` reads `serving`, `entries.withheld` reads false and `entries.refusal` reads null.
  The three fields are a sample taken when the entry was built, and each of them can change inside one tenure.
  So take the entry from a report observed to advance when the step decides: read the host's report twice then, two
  sealing periods apart (`report_period_us` in the reconciler's configuration), and take the entry from the
  later read where it shows the same `writer.boot` as the earlier one and a `sequence` higher than any already
  read for that host and boot in this pass. This orders the seals; it does not date them to the read interval.
  For the first round and the pending round, qualify the spaced pair once per owner host and use the later read
  for that host's shards in that round. Keep the high-water per host and boot; do not reuse an earlier round's pair.
  Share the extra first-round read where due.
  After the deciding report read, on the first pair as on a retry, refresh each shard separately: reread the
  shard record and the record of the active volume it names, both strongly consistent, and reread the row as below.
  Match the writer host, shard, active volume and `(g, 2E)` against the reread shard record. If the writer is
  not the owner now named, regroup under that owner: use its qualified report for this round followed by the
  refresh. Without such a report a required check stays pending within the same per-shard bound.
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
  report once more, two sealing periods on. Where the owner's report still does not advance, or none can be
  read, whether
  the owner serves stays pending: such a report passes no check, and it does not show that the owner does not
  serve.
  One host's report can hold an entry of an earlier
  tenure of the shard beside it, on another volume, and that entry can still read `serving` (the `stale-serving`
  row of [RB-route-ownership](RB-route-ownership.md)); it does not show that the record's owner serves. A
  report from the recorded owner whose entry for the shard and active volume stands above the tenure read
  before it does not show a missing entry: read the shard record again, the record of the active
  volume it now names even if the volume is unchanged, and the row. Apply the target rule below and take
  the need again for a shard still in scope. Use the reread owner's report and take the entry at the active volume
  the shard record now names. Judge it only at the tenure it now names; an entry still above that tenure
  leaves the serving check undecided.
  An entry below the record's tenure is of an earlier tenure: read a later report, and where the entry of
  the then-named owner and active volume stays below, that report holds no entry at that volume and tenure. Where the
  report holds no entry at the record's volume and tenure, or that entry reads another state, read the owner as
  not serving. Where that entry reads `serving` with `entries.withheld` true, or with a label in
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
  by the rule above for an entry above or below that tenure, and judge all three fields of the check on that
  entry. The wait ends as a pass only on an entry that passes the whole check. An entry that then reads
  another state, or a report that then holds no entry at that volume and tenure, reads the owner as not
  serving, as above, and the Deviation applies by the need taken again. The later reads have a bound: for each
  pending shard, one further pair of reads of its owner's report
  in this pass. A shard still pending behind them, on a withhold, on a label or on a report that does not
  advance, closes this pass as pending. A pending close is no pass and opens no RB-blocker: the kept-cap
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
  check's three fields are three of the readings that the rollout gate's grade asks of a serving host. The check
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
  whose shard record cannot be read names no owner: where the commands print `read failed`, follow
  [RB-store-degraded](RB-store-degraded.md) and return here when reads succeed; where they print `key refused`
  or `no decoder`, the record is unread: correct the key or the decoder's build, and read again; where they print `no item` or
  `item unreadable`, or the decoder ends with another status than 0, record the printed lines, the `ver:` and
  `val:` lines among them where the decoder refused the value, and the decoder's message, take no owner from it, and
  follow [the store guide's record that does not decode](RB-route-store.md#a-record-that-does-not-decode). An
  owner entry that reads `serving` and has not passed the check on `entries.withheld` or `entries.refusal`, or
  whose report does not advance, is not this deviation: whether its owner serves stays pending, and this step
  opens no RB-blocker for it meanwhile, nor at a pending close of the pass.
- **Retry or reconcile:** a read made again after its fault is corrected, as the Deviation states, twice at
  most for one record; where the third read leaves the record unread, whatever it prints, record the row undecided and escalate to
  `{escalation_owner}` with the printed lines; and the later reads that the Action states for an owner entry pending on the
  serving check, within their bound; record each readable report's `writer.boot` and `sequence` and the entry
  and the two fields as read, where present. Record where the reads showed no advance or a report could not be read.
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
  frees the action's slot and cancels no request ([RB-emergency-stop](RB-emergency-stop.md) step 1). So the check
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
  the gate already holds: the gate accepts a `Start` or `Rollback` of the installed release under the installed
  authorization, or of an earlier color of that release, and changes nothing, and it answers a repeated `Handoff`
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
  does not show it, since the file stays after the service stops. The directory on disk is the one the loop
  admitted: under `{directory_lock}`, held until the first document after the restart, the latest `status.json`
  comes from a tick whose `observed_at_us` is later than the last modification of `{directory_file}`, its
  `directory_version` is non-null and equals the file's `version`, `{directory_file}` is the path that the
  running unit loaded, and no shard reads `Unobserved` with source
  `Succession` or `Directory`. Hold the times as counts of whole seconds since the Unix epoch, which read the
  same in every time zone. `observed_at_us` counts microseconds since that epoch, and
  `jq -r '.tick, (.observed_at_us / 1000000 | floor, todate)'` prints a document's `tick`, its whole seconds
  and its time in UTC, a line each. Take those lines from the read of the document that gives the proof's
  other parts, since a second read can meet a later tick's document. `stat -c '%F %Y' -- {directory_file}` and
  `stat -L -c %Y -- {directory_file}` print the last modification of the name and of the file it resolves
  to. The tick is later only where its whole seconds read above both counts. The three counts are readings
  of one clock, the wall clock of `{reconciler_host}`, where that host's kernel stamped each file time at a
  write: a time that a tool set or a file server stamped is no such reading and shows no order. Neither do counts
  between which the wall clock stepped: where a step cannot be ruled out, this proof is unmet until the rule
  for that case in [editing the directory file](README.md#editing-the-directory-file) is met. Record each
  count with its time in UTC, which `date -u -d @<seconds>` prints for a count of `stat`. The version
  comparison binds the document to the file. Without it the two other
  checks pass on a file written before a tick and renamed into place after it, since a rename keeps the write's
  modification time and that tick read the file it replaced, and on the document of a run that has admitted no
  directory, which prints a null `directory_version` and no shard row. A restart starts the directory succession
  chain again from the file on disk ([the reconciler guide](../../agents/reconciler.md#commands)), so it admits a
  file the running loop refuses. The path is shown where `{directory_file}` is the `directory` that `{config}`
  names and `{config}` has not changed since the unit's start, by the comparison that
  [RB-control-plane step 2](RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage)
  makes: each tick rereads the directory file at the path that the unit loaded at its start
  ([the reconciler guide](../../agents/reconciler.md#commands)), and `status.json` prints no path. Take the
  unit's state, `InvocationID` and start in one reply first, as that step takes them, read the `directory` of
  `{config}` behind it, the two change times of `{config}` behind the value, and the same reply again last,
  behind the read of the document that gives the proof's other parts, and take no earlier reading of the
  value or of the times: a change of `{config}` between a reading of the times and the read of the value
  passes the comparison, and so does a change with a restart between the read of the value and the first
  reading of the start. Where `{config}` changed since
  the start, or the change or the resolution of its path cannot be shown as that step asks, stop.
- **Action:** under the unit's lock, taken ahead of this write as stated below, set `population_cap` in the configuration file to the new value, or remove it so the service takes
  the directory's shard count at its start; then `sudo systemctl restart kestrike-reconciler`. The service reads
  its configuration once, at its start ([the reconciler guide](../../agents/reconciler.md#configuration-file)).
  The restart starts the file that the unit's `ExecStart=` names as it stands on disk and waits for no reader
  check: the status reader entry of
  [RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares)
  gates an install and holds no start. The same holds for each further start that this step issues, the start
  behind an exit 2 with the previous file restored and the restart that returns the previous value among them.
  Take the unit's lock and read its holds, by the rule of
  [RB-store-degraded](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore) step R1,
  ahead of the write of the new value to `{config}`, behind `{directory_lock}`, and keep the lock through
  the write, the restart and each restore of the previous file. Under the lock and ahead of the write, read
  the unit's state and `InvocationID` once more and compare them with the target proof's reply: where they
  differ, write nothing and stop. Take the lock the same way ahead of each later start of this step and keep
  it through that start. The lock excludes its holders alone: the service manager's automatic restart takes
  none. Where the lock is not taken, write nothing to `{config}`, restart nothing and start nothing. Where a
  hold stands by that rule, restore the previous file under the lock where one is owed,
  restart nothing and start nothing, and escalate a unit whose file cannot be read to `{escalation_owner}`.
  Ahead of the write of the new value none is owed, and `{config}` stays as it was.
  No restart is made there, so no first document follows one: behind the restore of the previous file, or at
  once where none is owed, `{oncall}` releases `{directory_lock}` and resumes the deploy dispatch from the stop
  that this step set, as each stop of this step ahead of the restart does (the Deviation), and records both
  with their times.
  Behind each start, read the run's `status_schema=` line and take the running-file record where none names the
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
  document reads it.
- **Timeout:** two ticks after the restart.
- **Deviation:** the unit is inactive or failed before the restart: do not restart it here; a `restart` starts a
  stopped unit, and [RB-control-plane](RB-control-plane.md) step 3 decides by its exit status whether it may start.
  The directory proof fails: stop. Every stop of this step ahead of the restart resumes the deploy dispatch
  from the stop that this step set. With `{directory_lock}` held, and behind a rename of the file where the
  operator made one, read the baseline first: the unit's `InvocationID`, which
  `systemctl show -p InvocationID --value kestrike-reconciler` prints, and the `tick` of the document in place.
  `tick` is the loop's count of its ticks in one run, from 1, so it orders two documents of one run on no
  clock. The document's whole seconds and the two counts that the target proof takes from `stat` are readings
  of the wall clock, which can step: record them, and order no refusal by them. Where a document's `tick`
  reads less than two above the baseline `tick`, it says nothing of the file on disk, whatever its
  `directory_version` and its shard rows read: change nothing, and read the proof again on the next tick's
  document. One whose `tick` reads below the baseline's shows that an earlier run wrote the baseline's
  document: take that lower `tick` as the baseline. Read the `InvocationID` and the document together at each
  reading. Under another `InvocationID`
  the unit has started again and counts its ticks from 1: take a new baseline under that run and read the
  proof again from it. A refusal is one of this file only on a document whose `tick` reads two or more above
  the baseline `tick`, read under the baseline `InvocationID`, since no rename follows the baseline under the
  lock, the tick one above it can have read the file ahead of the baseline, and each later tick reads the
  file behind the document of the tick before it. Where such a document reads `directory_version` null, or a shard
  `Unobserved` with source `Succession` or `Directory`, read the journal's line for that tick, which names
  the cause, since the document reads the same for a file that the loop could not read: where the line names
  a failed read, or cannot be read, keep the file as it is and escalate to `{escalation_owner}`. The line
  counts for that document only where the three things that
  [editing the directory file](README.md#editing-the-directory-file) asks are shown: the unit reads `active`
  under one `InvocationID` ahead of the journal's read and ahead of the restore, the line's path is
  `{directory_file}`, and the line stands at the place of the document's tick in the journal read by that ID. Where one of them is not shown, change
  nothing and escalate to `{escalation_owner}`, with the line where one was read. Follow that rule for a
  refused file only where a line that meets the three names a check that this file failed. The wait for a later document ends three
  tick periods behind the baseline: then release `{directory_lock}`, change nothing, and escalate to `{escalation_owner}` with the baseline, the counts and
  the last document. Where a document
  two or more above the baseline reads another `directory_version` than the file's `version`, the
  next tick rereads the file: read the proof again on its document. The service exits 2 after the restart: read
  the program's line ahead of that exit in the journal, which stands behind the path of `{config}`, and make
  no read of `status.json` or of any other name in `{state_dir}` behind that exit, as
  [RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service) rules. An exit
  2 is the refusal of any check of the load, so, under the unit's lock and behind the read of the unit's
  holds that the Action states, restore the previous `{config}` and start
  it, only where the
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
  fail, as a `directory file: ...` line, a line on another field and a line on an input that stands in the
  state directory do. For such a line, where no line can be read, and where the restored file's start exits 2
  as well, restore nothing more and start nothing: keep the unit stopped and go to RB-control-plane step 3
  with the exit status. Keep `{directory_lock}` held in this shell through that step, whose repair of the
  directory file runs as a caller that holds the lock, and keep the deploy dispatch stopped, since a stopped
  unit decides no command. Release the lock and resume the dispatch from the stop this step set behind the
  first document of the run that step starts. Where that step ends with the unit stopped, release the lock,
  leave the dispatch stopped and hand both to `{escalation_owner}` with this step's record. After the raise a row that reads `Enrolling` or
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
  admitted stays listed under the lower cap until `Census::released` frees it by its own rule. While a hold of
  [RB-store-degraded](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore) step R1 stands for
  the unit, read under the unit's lock by that step's rule, this undo restores the file under that lock and starts nothing. It makes no
  restart, so no first document follows one: where the undo holds `{directory_lock}` or a stop of the deploy
  dispatch that this step set, `{oncall}` releases the lock and resumes the dispatch behind the restore of the
  file, and records both with their times. The restored value takes effect at the unit's next start, which
  waits for the end of step R1's hold. A restart resets
  the service's process memory: follow [RB-control-plane](RB-control-plane.md) step 4 after it.
- **Evidence:** both configuration values.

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
- **Deviation:** none.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** step 3.
- **Evidence:** the decision.
