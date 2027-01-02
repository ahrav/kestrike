# RB-attach-slots: attach-slot stalls

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 64 |
| Status | DRAFT |
| Outcome | The stall's cause is named and removed by the act its section states, and the loop's own reclamation frees the slot; this runbook has no reclaim command. |
| Applies to / excludes | A shard whose standby attach is closed by an attach bound, and the three stalls an operator can act on. Excludes a full census ([RB-census](RB-census.md)). |
| Entry conditions | One of the entry points below. |
| Global abort | A step would detach, end or release an attach by hand while the loop's reclamation can still do it, or edit a volume record. |
| Required access | `{state_dir}`; `{report_viewer}`; `{ec2_read_role}`; `{store_read_role}`, with the scan of `{store_table}` that step K2 runs; `{config}` (the zone's `owner.registrant_max`, `detach_settle_us` and `attach_stuck_us`); `{directory_file}` on `{reconciler_host}` (a host's instance), for step 1's Deviation and for step K2; for step K2 also the host's instance control `{instance_control}` or control of its supervisor. The stop itself: `TBD - BLOCKS EXECUTION`. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` for the read-only steps; `{oncall}` and `{approver}` for the stop of step K2. The recovery acts of step P1 are steps of the owner's runbook ([RB-blocker](RB-blocker.md), [RB-hold-device](RB-hold-device.md)) and are decided as that runbook states. |
| Highest effect and overlays | IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED (step K2, the stop of a registering process: it can turn the host-wide health bit false, which can move each shard the host owns that names a standby on another host and that the host's unhealthy heartbeat leaves out, and no step returns a committed takeover). [RB-blocker](RB-blocker.md) gives the stop of a host's owner process this class in its steps T2 and V2. The recovery acts of step P1 run as steps of the owner's runbook, under the effect classes and approvals of that runbook. |
| Execution ownership | `{oncall}` executes; `{approver}` observes step K2. |
| Verification | By the entry point and the stall, on the named volume's record first ([reading a store record](README.md#reading-a-store-record)). `attach-closed`: the shard row leaves `Closed`, or a `Protected` row reads `closed` null, whether or not it ever read `AttachClosed` and whatever blocker it then reads: a `QuorumUnreachable` or `SelfSuspect` that stands is its own procedure's and says nothing of the record's room. Stall 1 and stall 3: the volume record no longer holds the ended pair, and the pair's entry still reads `Ended` until the loop marks it gone; for stall 3 the owner's `entries.registrants` also stops reading `ended-registrant` once no such registrant is left. Stall 2: the record's entry reads `Gone`, or the record no longer holds it and holds a later attach entry: at a full record the write that records the next standby attach sheds the gone entry in the same write (`standby_successor` in `failover/reconcile.rs`). `attach-failed`: no completed check until a read binds the refused request's target (`TBD - BLOCKS EXECUTION`, step 1); until then the recovery of the refused request stays unverified. A candidate row of step 1 that leaves its phase, `Recorded` for an `Enrolling` row and `Created` for a `Replacing` one, supports the recovery, and a row that stays in it is no deviation: the rows are unbound candidates, and an unrelated shard keeps the phase while its listing is unavailable. The zone counts are supporting evidence only. They sum over every active volume of the zone (`Builder::attaches` in `failover/report/status/build.rs` adds each active volume's record to the zone's one part), and `zones.events.attaches.failed` counts every refusal of the loop since it started, so another volume's enrollment, end or refusal can hide the target's change or keep a count moving after the target recovered: read no deviation from a count alone. In support, the owner's drop of an ended pair lowers `zones.attaches.ended_paired` and `zones.attaches.pairs.used`, and it raises `zones.attaches.ended_unpaired` by one for each host whose latest entry the drop leaves ended with no pair, until the loop marks that entry gone; at the end of stall 2 `zones.attaches.ended_unpaired` falls and `zones.attaches.gone` rises; after `attach-failed`, `zones.events.attaches.failed` stops rising. `status.json` prints the `zones.` counts under `part` ([reading the reconciler status](README.md#reading-the-reconciler-status)). After step K2, the host part's `health` reads `healthy` on a report issued after `RESTART_GRACE_US` has passed since the stop, a second scan of every shard record, issued after `RESTART_GRACE_US` plus `{takeover_wait}`, names for each shard the owner and the `(g, E)` the scan before the stop named and returns no other shard record, and the volume's shard record read after the stop names the host neither owner nor standby, as step K2's target proof read it; for a shard record read after the stop that names the host owner, where the host holds a live attach again under a new entry, the owner passes [the serving check](README.md#the-serving-check) on host reports issued after step K2's roll-forward, and where the host's latest entry reads `Ended`, no report reads the entry `serving` and the escalation of the roll-forward is acknowledged; for one that names the host standby, a host report issued after the roll-forward reads the volume's entry `entries.role` `standby` where the host holds a live attach again under a new entry, and `unrecorded` where its latest entry reads `Ended`, with the escalation of the roll-forward acknowledged. A path that ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation: the volume record reads as before and the escalation is acknowledged. |
| Escalation | `{escalation_provider}` for a detach EC2 does not confirm; `{escalation_owner}` otherwise. |
| Entry points | `attach-closed` (ticket, standby-capacity route), `attach-failed` (ticket, control-plane route), `registrant-ended` (ticket, ownership route; stall 3). A shard row that reads `Protected` with `closed` `EntryCap` under the blocker `QuorumUnreachable` or `SelfSuspect` enters at step 1 with no capacity ticket: `attach-closed` does not count it, while the row's blocker keeps its own alarm and procedure. [Step Q1 of RB-blocker](RB-blocker.md#step-q1-read-the-premise) reads the `closed` of a row under `QuorumUnreachable` and [step N1](RB-blocker.md#step-n1-read-the-suspicion-and-its-reach) that of a row under `SelfSuspect`, and each sends it here. |
| Evidence | The shard rows, the volume record and the EC2 attachment listing, and for step K2 both persons, the shard records of the scans before and after the stop, the records read again right before the stop, and the shard record read after the stop, in `{evidence_store}`. |

## What the code does

A volume holds at most `MAX_ATTACHED` (3) live attaches: the owner and two standbys (`failover/records.rs`). The
loop reclaims slots itself (SLOT-RECLAMATION in `failover/standbys.rs`, `failover/zone_loop/reclaim.rs`): it ends
the attach of a host outside the owner and standby roles that reads lost, draining, retired or stuck, and an attach
whose enrolled pair the record holds only once the record's owner serves (`end_deferred` in
`failover/zone_loop/plan.rs`), since that owner's restart may still have to preempt the pair; the serving
owner drops the ended pair once a Report it submitted past its fencing boundary shows the pair's key absent; the
loop detaches the entry once its latest entry is ended with no pair, and marks it gone after two settled listings
without its instance, `detach_settle_us` (300 s) apart; a full record sheds a gone entry at the next standby
attach. A host whose entry reads gone takes its next one on that volume one tick and `detach_settle_us` behind the
second survey that finds it so (`ZoneLoop::detach_reaches` in `failover/zone_loop/reclaim.rs`): until then its census
slot stands with no entry and holds an enrollment in flight. On a full volume that holds `MAX_ATTACHED` live attaches and reads `Closed`, the plan also ends one
reclaimable attach outside the owner and standby roles so that a chosen candidate can attach (`Zone::crowded` in
`failover/zone_loop/plan.rs`). That end passes over the attach of a host that reads live while DEPOSED-WAITS
holds the host back, and takes the next such attach in entry order; once that host reads other than live, the
end takes its attach as any other. Where the shard's current census entry names a host under a move outside the
deploy gate, or the loop reads every host as under a move ([RB-wave](RB-wave.md), What the code does), the plan
withholds that end and gives the entry to no other host: the entry host takes no step of its enrollment until
the move ends, so the shard stays `Closed` with its attaches as they stand. The plan withholds that end as well
where that entry host's last report holds the device-failure hold on the shard's active volume, since the
enrollment gives a host under that hold no step. A held restart's diagnostic entry whose
`entries.recovery.check` reads `bump`, `coverage` or `confirm` is no such hold and withholds no end (`holds_at_device` in
`failover/zone_loop/plan.rs`). It withholds that end while that entry host's last accepted
report holds an entry for the shard and its active volume whose `entries.serving` reads `pre-boundary`,
`recovering` or `serving` (DEPOSED-WAITS in `failover/zone_loop/plan.rs`), since the enrollment gives a host
that shows such a serving machine no step: the shard record names another owner, and the plan holds the end
until an accepted report of that host holds no such entry. It withholds that end too while the entry's slot waits for
an in-flight unit under `enroll_inflight_max`, since a waiting slot takes no attach record. The plan also withholds that end
while `holds.operator` or `holds.zone_host` reads true
in `status.json`, since either hold withholds the new attach the end serves: [RB-zone-hold](RB-zone-hold.md) for
the operator hold, and the `fresh-held-zone-host` row of [RB-route-standby-capacity](RB-route-standby-capacity.md)
for the zone host hold. That end waits for no owner's service, but it counts the place of the ended pair only where
the owner serves, since no other owner drops a pair. So at the pair cap, beside an owner that does not serve, the plan
ends no attach and the shard stays `Closed` until the owner serves ([stall 1](#stall-1-the-pair-cap-is-reached)).
The tickets `no-standby-past-target` and `attach-closed` fire for it, with `shard-silent` where the owner's report
holds no entry for the shard, and `shard-unserved` pages once nobody has served the shard for longer than its bound ([RB-shard-unserved](RB-shard-unserved.md)). The loop's other ends, and its detach and release of an ended entry, read no hold and
run under both (`Zone::ends`, `Zone::unwinds`). While `holds.warm_up` reads true the plan holds no step, so none
of them is planned (`plan`). Either end takes an attach that `end_ready` admits (`failover/reconcile.rs`):
the host's latest event is an attach bound to an instance, and the pair the record pins to it, if any, carries
its own entry's key or a spent key. The end of a stuck entry also takes an attach that binds no instance, where
the directory lists an instance for its host that no attach or ended entry of the record binds (`end_binds`):
the write that ends the entry binds that instance to it (`Reconciler::end_attach_bound`), so the detach and
the gone mark that follow have the instance they are judged against. Where the directory lists no entry for
the host, the instance is bound, or the volume's listing refuses the directory's rows, the plan holds no end
for the entry and names its host instead
(`Zone::ends` and `Plan::refused` in `failover/zone_loop/plan.rs`): on every tick outside warm-up
whose survey read the zone, the census and the shard's records, the outcomes read `Alarm(Binding)` on an `End` of that host
(`ZoneLoop::actuate` in `failover/zone_loop/actuate.rs`). While a planned transfer of the shard to another host is in flight, the
plan keeps that end back and names it in neither `Plan::refused` nor `Plan::mismatched`, so those ticks read
no alarm on it. No step runs for that line, so it takes no store write, and the shard's
other steps run as they do without it. While the plan refuses the end of the host that holds the shard's
census slot, that slot holds no in-flight unit and takes no attach step. The listing refuses the rows in
two cases (BIND-LISTED, `end_refused` in `failover/reconcile.rs`): it shows an instance that no attach or
ended entry binds and that no row gives a host whose newest entry is an attach or ended entry that binds
none; or the rows give the instance of the entry that ends to another such host, or a gone entry of
another host binds that instance and the listing shows it. A host whose newest entry is gone is no such
host. In the first case the listed
instance may be the host's own attachment under a wrong row, or another host's. An instance that the
listing omits refuses nothing, whichever entry binds it. The listing shows
a contradiction with the rows and does not prove which host an instance belongs to: rows that exchange the
instances of two hosts pass while the listing shows both, and so do two wrong rows that name only listed
or unattached instances. A fresh report of the host that states another instance than its row, or of
another host that states the row's instance, refuses the end as well (BIND-STATED, `misstated` in
`failover/reconcile.rs`): the plan names the host in `Plan::mismatched`, and the
outcomes read `Alarm(RowMismatch)` on the `End`, apart from the `Alarm(Binding)` of the other causes. A
report refuses a row and admits none, and a host with no fresh report that states an instance is judged
by the listing alone. An end step that meets the report's refusal over a record that moved behind its
survey alarms `RowMismatch` and writes nothing. The end's write asks the same function of the
record it reads (`Reconciler::end_attach_bound`), so an end step that meets that state over a record that
moved behind its survey alarms `Binding` as well and writes nothing. The takeover fence's end of an owner's
entry that binds no instance asks the second case of the instance the directory lists for the owner
(`Zone::fences` in `failover/zone_loop/plan.rs`, `Reconciler::end_deposed`): where the rows give that
instance to another such host, or a gone entry of another host binds it and the listing shows it, the plan
names the owner's `End` in `Plan::refused`, the outcomes read `Alarm(Binding)` on it and nothing is written,
so the owner's entry stays live and no detach goes to the listed instance. A fenced end step that meets
that state over a record that moved behind its survey alarms `Binding` the same way. The fence waits
behind that alarm, and with it the takeover of the nominated standby, until the listed instance detaches
or the directory's row for the owner is corrected. On a tick with no listing of the
volume the end step of an entry that binds no instance, and each fenced end, waits `Unlisted` and writes nothing. That wait
follows the volume's own row of the listing: `complete.volumes` reads false in `status.json` where the
zone's listing failed, and true where that one row is absent or holds an unreadable attachment. Under warm-up the plan withholds every line, this one included, and
`status.json` shows `holds.warm_up`. A spent key is the key of an entry number below the record's next number
that no live attach holds and no retained detach or force-detach event carries (`VolumeRecord::spent_key`). A
shard whose candidates all read closed reads `Closed` with the blocker `AttachClosed` and the bound in `closed`:
`LiveCap`, `EntryCap`, `PairCap`, `OwnEntry` or `KeyTaken` (`Closed` in `failover/standbys.rs`). A shard whose
active volume's record admits no census reservation reads `Closed` with that blocker and no bound (`reservable`
in `failover/reconcile.rs`).

The figures this runbook states for `detach_settle_us` (300 s) and `attach_stuck_us` (900 s) are the defaults.
`owner.registrant_max` has no default: the configuration file must set it, and the pair cap is
`min(owner.registrant_max, 8)` (`Bounds::pair_cap`), so only a value below 8 lowers it. Before a step judges a
pair cap, a settle time or a stuck attach, read the zone's values from `{config}` and use them: a zone that
overrides a timer reaches that bound earlier or later than the default says.

On this tree neither half of the reclamation runs in a production process. The reconciler service runs no reclaim
step: it surveys, and the loop's actuation takes a `StandbyGate`. The owner's pair drop runs in the owner's duties
on the host, after each poll that read the volume record (`Volume::owner_reclaim` in `storage/volume/authority.rs`,
called from `host/duties.rs`), and it takes the same gate. Only test builds, and a lab build under the lab cfg
`kestrike_lab`, which no shipped binary is, construct a `StandbyGate`
(`failover/reconcile.rs`), and no owner process ships on this tree. The expected invariants of steps E1, P1 and K2
hold once the gate opens; until then each reads `TBD - BLOCKS EXECUTION`.

### Step 1: Name the bound

- **Effect:** READ-ONLY
- **Precondition:** `attach-closed` fired, or a shard row reads `Closed`, or reads `Protected` with the blocker
  `AttachClosed`, or reads `Protected` with `closed` `EntryCap` under the blocker `SelfSuspect` or
  `QuorumUnreachable`: where the owner reads lost and its standby's possible probers span fewer partitions than
  a quorum counts, the row keeps that blocker, `zones.blockers.attach-closed` counts nothing for it and no
  ticket opens, so the row's `closed` alone brings it here.
- **Target proof:** the shard row and the shard record's active volume.
- **Action:** read `closed` of the row ([reading the reconciler status](README.md#reading-the-reconciler-status)),
  the volume record (`volume#<volume id>`, [reading a store record](README.md#reading-a-store-record)) and the
  volume's attachments: `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`.
  The row `attach-closed` fires once, at the first status outside warm-up whose `zones.blockers.attach-closed`
  counts a shard, and fires no second time while each later status counts one, so one status is its whole
  window; the row fires again once a status has ended the firing, as one outside warm-up that counts none and
  reads `zones.flags.store` true does (`run` of the reference evaluator in `failover/report/alarm_tests/mod.rs`).
- **Expected invariant:** the record's live attaches, entries and pairs match the bound named; a row whose
  `closed` reads null names no bound: go on to step 2, which routes it by its blocker. A row that reads
  `Protected` with `closed` `EntryCap`, under `AttachClosed` or under a kept `SelfSuspect` or `QuorumUnreachable`, says that a standby stands by and that the owner could
  not be fenced now, so a loss of the owner waits until the record has room: go on to the last `EntryCap` case of
  step 2, which reads what fills the record.
- **Timeout:** none.
- **Deviation:** `attach-failed` fired instead: a rise in `zones.events.attaches.failed`, an attach request EC2
  refused (`AttachRefusal` `State`, `Limit` or `Other` in `failover/zone_loop/sources.rs`), not a `Closed` shard.
  The loop retries by itself; do not retry the attach by hand. The status holds one zone-wide count of
  refusals, `zones.events.attaches.failed`, which `status.json` prints as `part.events.attaches.failed`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)), and no class, volume or
  instance: `ZoneLoop::count` counts a refusal and drops its `AttachRefusal` (`failover/zone_loop/actuate.rs`),
  and the class stays in the step's verdict, which no status field holds. A read of a refused request's class
  and target: `TBD - BLOCKS EXECUTION`. A shard row of `status.json` that reads `Enrolling` in phase `Recorded`
  names a host whose attach the volume record holds while the volume's listing does not show its instance or
  was not read (`EnrollPhase` in `failover/zone_loop/status.rs`). The phase is no mark of a refusal. The plan
  gives it by the record and the listing alone (`Zone::enroll` in `failover/zone_loop/plan.rs`): a shard reads
  it from the write that records its attach, before the loop has sent an attach request for it, then whatever
  EC2 answered a request, until a listing shows the instance, and for as long as the volume's listing is
  unavailable. Several shards can read it on one tick. A replacement's attach counts in the same field: the loop
  sends it for a shard row that reads `Replacing` in phase `Created`
  (`attach_replacement` in `failover/zone_loop/replace.rs`), and `ZoneLoop::count` counts its refusal on the line
  that counts an enrollment's. Such a row prints the replacement volume as `volume` and no host
  ([the reconciler guide](../../agents/reconciler.md#status-output)). The request names that volume and the
  instance `{directory_file}` gives for the host of the first entry of that volume's record, an attach entry
  (`ZoneLoop::replace`); a record that holds no entry has had no request. That phase is no mark of a refusal
  either: the row reads it from the receipt that records the created volume (`Zone::assess` in
  `failover/zone_loop/plan.rs`), before the loop has sent the request and whatever EC2 answered one. Collect every
  row of both kinds of the zone, and for each one the attachment listings of its volume and of its host's
  instance: for an `Enrolling` row the shard record's active volume and the row's `host`, for a `Replacing` row
  the row's `volume` and the host of its record's first entry. These rows are the candidates of the refused
  requests. The count names none of them, so attribute the refusal to no one of them, and name no single volume
  and instance to `{escalation_provider}` as the refused request. While the count keeps rising, escalate to
  `{escalation_provider}` with every candidate.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the row, the record and the listing.

### Step 2: Choose the stall

- **Effect:** READ-ONLY
- **Precondition:** step 1.
- **Target proof:** the volume record.
- **Action:** match the record to a stall. Try the bullets in the order listed; the first that fits names the
  stall. The row's `closed` names the first check that fails for the one host the plan judged. A row whose
  `closed` reads null and whose blocker reads `ForeignVolume` stands over a volume whose record names another
  shard, and the plan drops the bound with the blocker it replaces (`ShardPlan::name_foreign` in
  `failover/zone_loop/plan.rs`): go to
  [RB-shard-unserved step 3](RB-shard-unserved.md#step-3-read-a-volume-record-that-names-another-shard), and take
  no bullet below. A row whose `closed` reads null under the blocker `AttachClosed`
  judged no host: the active volume's record admits no census reservation, because its
  state is neither fresh nor active, or its origin is no longer intact (`reservable` in
  `failover/reconcile.rs`, which `Zone::enroll` reads ahead of `Closed::of`). No stall of this runbook fits
  such a row and no bullet below applies: read the record's state, creation source, lineage, modification and
  layout, and escalate to `{escalation_owner}` with the row and the record. Nothing in the product sets the
  record's modification mark: provisioning writes it absent and each later write keeps it as read
  (`failover/reconcile.rs`, `failover/records.rs`), so a set mark is the work of a writer outside the product. For a host with
  no live attach the checks run in the order `OwnEntry`, `LiveCap`, `EntryCap` for a full entry list, the next
  entry's key (`EntryCap` or `KeyTaken`), `PairCap` (`Closed::of` in `failover/standbys.rs`), and behind them the
  room for the marks still owed (`EntryCap`, `Zone::closed` in `failover/zone_loop/plan.rs`). An earlier bound
  can therefore stand in front of a full pair set, so match on the record's entries and pairs, not on the bound
  alone:
  - an `Ended` entry whose pair the record still holds, because its host keeps registering under its key (a
    serving owner's `entries.registrants` reads `ended-registrant`):
    [stall 3](#stall-3-a-host-keeps-registering-after-its-attach-ended). This check comes first: such an entry
    also reads `OwnEntry` for its host, and its detach cannot begin before the owner drops the pair.
  - the record's pairs, counted with its live attaches that hold no pair, reach the pair cap
    `min(owner.registrant_max, 8)` with ended pairs recorded, while the owner does not serve past its fencing
    boundary, whatever bound `closed` names: [stall 1](#stall-1-the-pair-cap-is-reached). The row reads
    `PairCap` only where no earlier check fails; `OwnEntry`, `LiveCap`, `EntryCap` or `KeyTaken` on the row can
    stand in front of it. Where the recorded pairs alone stay below the cap, the cap is reached only with the
    live attaches that await enrollment. A new attach is refused then, but `Closed::of` gives a live attach
    with no enrolled pair `PairCap` only at a full set of recorded pairs, and `VolumeRecord::enroll` refuses
    `Full` only there (`failover/records.rs`), so each of those attaches can still enroll its pair, unless a
    recorded pair holds its own entry's key: that attach reads `KeyTaken`, `VolumeRecord::enroll` refuses it
    `Shared`, and its host counts as not enrolled. Let them
    enroll before step P1 judges that no host has an enrolled pair: a host whose pair is enrolled is the
    takeover candidate that step names. The enrollment is the host's own step and takes `StandbyGate`
    (`enroll_standby` in `failover/reconcile.rs`). On this tree no process runs it
    (`TBD - BLOCKS EXECUTION`): do not wait for it, and go on to step P1 with those hosts counted as not
    enrolled.
  - the same pair count with ended pairs recorded, while the owner serves past its fencing boundary and its
    `entries.registrants` does not read `ended-registrant`: no host registers under an ended key, and the drop
    is the owner's own next step, after a Report it submitted shows each ended pair's key absent
    (`Volume::owner_reclaim` in `storage/volume/authority.rs`). No operator act brings it nearer, and
    step P1 has no owner to recover. Once the gate opens, wait `{recovery_wait}` for the drop and escalate if
    the pairs stay. On this tree the drop stands behind `StandbyGate` (`TBD - BLOCKS EXECUTION`): escalate to
    `{escalation_owner}` with the record and the owner's reports.
  - `EntryCap` with an `Ended` entry with no pair, or `OwnEntry` with a retained `Ended` entry of that host that
    has no pair, for longer than two settle times and two ticks of the loop:
    [stall 2](#stall-2-an-ended-entry-waits-for-its-detach). An unpaired `Ended` entry frees the judged host by
    these two bounds alone: once it is gone the record can shed it under `EntryCap` (`removable_gone` in
    `failover/records.rs`), and it no longer closes its own host (`own_entry_closed` in
    `failover/standbys.rs`). Under `EntryCap` only an entry the record can shed once it is gone counts: it
    binds an instance, and it is the judged host's own, or the record holds no older attach, ended entry or
    force-detach of its host and it is not that host's last event directly behind a detach or force-detach. Another
    host's entry behind such an older entry or such an event stays in the record when it is gone, since its removal
    would give that host's readings back to the older event. No writer of this tree leaves a gone entry behind
    an older attach or ended entry of its host. That entry, like another host's stale entry under `OwnEntry`
    or any such entry under `LiveCap`, `PairCap` or `KeyTaken`, is not this row's stall: go on to the bullets
    below.
  - `OwnEntry` with a retained `Ended` entry of that host whose pair is still recorded, while no host registers
    under its key (the owner's `entries.registrants` does not read `ended-registrant`, or the owner submits no
    Report): `Closed::of` names `OwnEntry` ahead of both caps, so this record stands at any pair count and
    entry count, and the entry frees its host only after the owner drops the pair. Where the owner does not
    serve past its fencing boundary, follow [step P1](#step-p1-recover-the-owner). Where the owner serves past
    it, the drop is the owner's own next step, after a Report it submitted shows the key absent: once the gate
    opens, wait `{recovery_wait}` for it and escalate if the pair stays; on this tree the drop stands behind
    `StandbyGate` (`TBD - BLOCKS EXECUTION`): escalate to `{escalation_owner}` with the record and the owner's
    reports.
  - `OwnEntry` where the record holds no `Ended` entry of that host and the host's latest event is a detach or
    force-detach (`Closed::of` in `failover/standbys.rs`): a format-2 detach or force-detach, or a takeover
    fence's mark whose gone entry the record no longer holds. Only an `Ended` entry turns gone, so no reclaim
    frees that host and stall 2 has no entry to read. A detach that binds no instance, a mark among them,
    leaves the record by one write alone: a takeover fence's mark, written on a record of `MAX_EVENTS` (16)
    entries, removes the oldest event of the record's leading run (`VolumeRecord::leading_run` in
    `failover/records.rs`; the `KeyTaken` bullet below states the run and what ends it) and each such detach right
    behind it. The detach leaves with one of those writes once every event ahead of it in the record is a gone entry
    of the run or another such detach; the host then holds no
    event of the record and reads as a host with no entry. A force-detach joins no run and stays. No operator
    act frees the host on this tree; escalate to `{escalation_owner}` with the record. The loop moves a census
    entry off such a host to another candidate, so a shard reads this bound only while no other candidate takes
    a new attach.
  - `EntryCap` with no gone entry the record can shed, where the record holds an `Ended` entry whose pair is
    still recorded, whether or not its pairs reach the pair cap: that entry turns gone, and the record sheds
    it, only after the owner drops its pair, and the drop asks for an ended pair and a serving owner and for no
    bound (`VolumeRecord::dropped` in `failover/records.rs`). This bullet fits only where the record can shed the
    entry once it is gone, by the conditions of the stall 2 bullet above (`removable_gone` in
    `failover/records.rs`). An entry that stays in the record when it is gone frees no entry space by the
    owner's drop: it matches the bullet below. Where the owner does not serve past its fencing
    boundary, follow [step P1](#step-p1-recover-the-owner). Where the owner serves past it and its
    `entries.registrants` does not read `ended-registrant`, step P1 has no owner to recover: the drop is the
    owner's own next step, as for a full pair set under a serving owner above. Once the gate opens, wait
    `{recovery_wait}` for the drop and escalate if the pair stays; on this tree the drop stands behind
    `StandbyGate` (`TBD - BLOCKS EXECUTION`): escalate to `{escalation_owner}` with the record and the owner's
    reports. A record that reads `EntryCap` with ended pairs at the pair cap matched one of the two bullets for
    a full pair set above. After the owner's drop the entry still waits for the loop's detach, gone mark and
    shed (`failover/zone_loop/reclaim.rs`), which stand behind `StandbyGate` on this tree.
  - `KeyTaken`, or `EntryCap` with no gone entry the record can shed and no `Ended` entry whose pair is still
    recorded and that the record can shed once it is gone: the volume record's entry space blocks the attach;
    no operator act frees it on this tree; escalate to `{escalation_owner}` with the record. Read what fills
    the record first, and name it in the escalation. Each takeover fence leaves a mark in the record for each
    host it fenced, a detach of that host that binds no instance, behind the host's ended entry
    (`Reconciler::mark_deposed` in `failover/reconcile.rs`), and each standby that follows leaves one attach entry, so a volume that takes
    fenced takeovers fills with marks as well as with entries. A standby attach sheds the fewest gone entries
    that leave each owed mark its row, one at least on a full record, and no
    mark. A mark leaves with the record's leading run alone. The next fence's mark, written on a record of
    `MAX_EVENTS` entries, removes the oldest event of that run and each detach that binds no instance right behind it,
    and leaves the rest of the run to later marks (`mark_drops` in `failover/reconcile.rs`), so at most one entry that
    binds an instance goes for each mark. The run (`VolumeRecord::leading_run` in `failover/records.rs`) stands from
    the record's first event on, each gone entry that binds the fenced host's instance or an instance that
    both listings of that mark omit, and each detach that binds no instance, up to the first other event. With
    an empty run that write removes one gone entry the record can shed under the same listings, and with no
    such entry either it refuses and writes nothing. While another mark is owed and the record has fewer free rows than
    marks owed, a mark first removes, under the same listings, a gone entry of its own host that only that host's
    write can shed (`removable_alone` in `failover/records.rs`), and it refuses where a mark still owed would find no
    place behind it (`mark_successor` in `failover/reconcile.rs`). The run ends at the first attach, live or behind its
    host's detach, at a force-detach, at an `Ended` entry, at a gone entry that binds no instance and at a
    gone entry whose instance a listing shows; every mark behind that event stays. The plan judges the room
    for every mark the fence owes ahead of its first End: it writes each of them in turn into a copy of the
    record, by the same removal under the survey's one listing (`mark_room` in `failover/reconcile.rs`): a gone
    entry on the instance of a host that owes a mark or holds one counts, listed or not, and any other gone entry also
    stays while an attach or ended entry of a host that owes no mark binds its instance. Where one of the marks finds
    no place, the plan refuses each End of the fence while the standby's nomination stands (`Plan::capped` in
    `failover/zone_loop/plan.rs`): on every tick outside warm-up whose survey read the zone, the
    census and the shard's records, the outcomes read `Alarm(EntryCap)` on an `End` of the owner, the owner's attach stays live, and the named standby's takeover refuses `Unfenced` and
    waits. Where another host holds the owner's instance as well, that `End` reads `Alarm(Binding)` in place of
    `Alarm(EntryCap)`; with no nomination the plan holds no `End` of the owner, and the outcomes read neither.
    The status counts no `Alarm(EntryCap)` (`ZoneLoop::count` in
    `failover/zone_loop/actuate.rs` counts `Alarm(Foreign)` and `Alarm(Fence)` alone). The shard's row carries
    the state ahead of the nomination: while the owner's attach is live, each survey that reads the volume's
    listing and finds no place for an owed mark reads the row `Protected` with the blocker `AttachClosed` and
    `closed` `EntryCap` (`Zone::fence_capped` in `failover/zone_loop/plan.rs`), which `attach-closed` tickets;
    the row names that blocker ahead of an owner's hold (`RestartHeld`, `RecordedHolderHold` or
    `DeviceFailureHold`) and of the standby's `SelfSuspect`, so read the owner's entry for a hold beside it
    ([RB-blocker](RB-blocker.md)), and where the owner reads lost and its standby's possible probers span
    fewer partitions than a quorum counts, the row keeps `SelfSuspect` or `QuorumUnreachable` with `closed`
    `EntryCap`, which `attach-closed` neither counts nor tickets (step 1 takes such a row by its `closed`);
    a survey with no listing of the volume names nothing. So for the first
    `FENCE_PERIODS` (3) detach settle times, 900 s at the default, the stop shows in that row and in the volume
    record,
    which holds `MAX_EVENTS` entries, or fewer free rows than hosts that owe a mark, while the owner's attach stays
    live under a named standby: with two displaced hosts a record of 15 entries can stop the fence. From that bound
    on, counted from the first survey the loop actuated that held the standby's nomination over the owner's live
    entry, the loop also alarms `Fence` for that End on every tick on which the nomination stands
    (`ZoneLoop::overdue_steps` in `failover/zone_loop/reclaim.rs`), and `fence-overdue` pages:
    [RB-retirement step F1](RB-retirement.md#step-f1-find-what-stops-the-fence). While the owner holds no live
    attach the same rule closes a new attach: the row reads `EntryCap` where the record that the attach would
    leave has no place for each mark still owed (`mark_reserved` in `failover/standbys.rs`). A gone entry on the
    attaching host's own instance gives no place there. A pending replacement receipt is the second cause, also
    while the owner's attach is live: the flip that the receipt owes writes a mark for each displaced host, and the
    plan closes a new attach that would take one of those rows (`Zone::closed` in `failover/zone_loop/plan.rs`, by
    `attach_crowds`). It shows on a row where the receipt reads `held: false`, the active volume reads available and
    the record names no spare of the receipt; every other pending receipt gives a `Replacing` or `ReplacementHeld`
    row with `closed` null. Read `replacement#<shard>` beside the volume's record to tell the two causes apart.
  - `LiveCap`: the record holds `MAX_ATTACHED` live attaches, each of another host than the one the row judged.
    A shard record names one owner and at most one standby, so at least one of the three belongs to a host the
    record names in neither role. Read the latest event of each such host and the pair the record pins to it:
    - one of them is an attach bound to an instance, and its pair, if the record holds one, carries its own
      entry's key or a spent key (`end_ready` in `failover/reconcile.rs`): the loop ends that attach once the
      gate opens. Where the host reads lost, is draining or retired, or holds a stuck entry, the end runs under
      both holds (`Zone::ends`), once the record's owner serves where the record holds that attach's enrolled pair. Where it does not, the plan ends the attach only to free the slot for a
      candidate's new attach (`Zone::crowded`): it ends it only while `holds.operator` and `holds.zone_host`
      read false in `status.json` ([RB-zone-hold](RB-zone-hold.md) for the operator hold), the tick judged the
      volume's health, and a candidate would take a new attach on the record with that attach ended, and it
      passes over an attach whose host reads live while DEPOSED-WAITS holds that host back. Neither
      end runs while `holds.warm_up` reads true: a plan under warm-up holds no step (`plan` in
      `failover/zone_loop/plan.rs`). On this tree both ends are behind `StandbyGate`
      (`TBD - BLOCKS EXECUTION`) and no process runs them: do not wait for the end, and escalate to
      `{escalation_owner}` with the record.
    - none of them is: each binds no instance, or its pair carries another key that is not spent. An attach
      with no enrolled pair that binds no instance is ended once it is in the planner's stuck set
      ([RB-host-replacement](RB-host-replacement.md) states when an entry enters it), with the instance the
      directory lists for its host bound to it. Until then no step of the shard is planned for that attach,
      and the shard shows its `LiveCap` row alone. Only where that host holds the shard's census slot, which
      is no shard that reads `LiveCap`, its attach step alarms `Binding` on every tick outside warm-up
      whose survey read the zone, the census and the shard's records. Under the operator's hold, and while the
      slot waits for a unit, the step is not planned and no alarm reads.
      Where the directory lists no entry for that host, another attach or ended entry of the record binds
      the instance it lists, or the volume's listing refuses the directory's rows (BIND-LISTED, the two
      cases above), the end is refused: the plan holds no step for it
      (`Zone::ends`), on every tick outside warm-up whose survey read the zone, the census and the shard's records the
      outcomes read `Alarm(Binding)` on an `End` of the host (`Plan::refused`), and the attach stays live. Under warm-up the plan withholds every line, this one included, and `status.json`
      shows `holds.warm_up`. While a planned transfer of the shard to another host is in flight, the plan
      names no line for that end, for a `Detach` that a report holds or for a parked first record of a
      host other than the transfer's target, so the alarm is absent on those ticks and stands again behind
      the transfer. The refusal holds back no other step of the shard: the detach and the release of
      another host's ended entry, the shard's reservation and the capacity end run as they do without it. No
      field of `status.json` names a refused end or its cause. Tell the three causes apart in this order,
      from the volume record, `{directory_file}` and the volume's attachment listing under
      `{ec2_read_role}`: the directory lists no entry for the host; else an attach or ended entry of the
      record binds the instance the directory lists for it; else the listing refuses the rows. An `End`
      that reads `Alarm(RowMismatch)` has a fourth cause, which the outcome names: a fresh report
      contradicts the host's row (BIND-STATED). Read the `instance` of the host's report and of each
      other reporting host of the zone under `{report_viewer}`, beside `{directory_file}`: the row
      names another instance than the host's own report states, or another host's report states the
      row's instance. Either the row is wrong, or the report key of the host whose report disagrees
      stands on another machine, whose agent seals reports under that host's name. Which of the two
      machines is the host is read on the control plane under `{ec2_read_role}`. The refusal ends with
      the host's next report that agrees with the row, or once the report that disagrees is older than
      the fresh window, which each read that the report source answers counts, a read whose bytes the
      reader refuses included; the row's correction with its restart and the removal of a key from a machine
      that is not its host: `TBD - BLOCKS EXECUTION`; escalate to `{escalation_owner}` with the record,
      the rows and the reports. While a report contradicts the row of the host that would take the
      shard's next attach, or a row that fills a live entry of the record that binds no instance, the
      plan plans no capacity end for the shard either (`Zone::crowded`), whether or not the listing
      refuses that host's first record. An `End` or a `ReleaseAttach` of the shard's owner that reads
      `Alarm(RowMismatch)` is the takeover fence's: a report contradicts the owner's own row where
      the end would bind it, or the volume's listing shows an instance that only the row of a host
      whose newest entry binds no instance accounts for, and a report contradicts that row
      (`fence_misstated` in `failover/reconcile.rs`). The fence then writes
      neither its end nor its mark, and from the fence's bound on the owner's `End`, or the waits of
      its `ReleaseAttach`, read `Alarm(Fence)` as well;
      the reads and the escalation are those of the fourth cause. A `ReleaseAttach` of another
      host that reads `Alarm(RowMismatch)` is the takeover fence's as well: the fence waits for
      that host's end or mark, the listing omits the instance of the host's ended entry, and a
      report contradicts a row that alone accounts for a listed instance (`Zone::unwinds` in
      `failover/zone_loop/plan.rs`); the reads and the escalation are the same. The owner in that test
      is the one that the survey's read of the step's own shard record names. A `ReleaseAttach` over a
      volume whose record names another shard reads `Alarm(RowMismatch)` under the same listing and
      report whether or not a fence of the step's shard waits for the host: the step is the exit of
      that shard's own candidate, and its gone mark can be the last write of the takeover fence of the
      shard that the volume's record names. The plan asks the volume's record for that name and reads
      no owner of the named shard; the owner whose fence that alarm guards stands in the named shard's
      record
      ([RB-shard-unserved step 3](RB-shard-unserved.md#step-3-read-a-volume-record-that-names-another-shard)).
      The reads and the escalation are the same, over that volume. An `End` of the owner reads
      `Alarm(RowMismatch)` as well where the standby's entry binds no instance and the standby's own
      report states another instance than its row: the row then proves no attachment of the standby
      (`standby_listed`), and the fence ends no owner until the listing shows the instance that the
      standby states or the report agrees with the row. A `Replace` of the shard that
      reads `Alarm(RowMismatch)` is the loss flip's: a report contradicts a row that the flip
      would act on. There are three such rows. The first is the row of a host whose live attach
      entry of the displaced volume's record binds no instance, which the flip's mark would write
      (`Reconciler::displacement`). The second is the row of a host whose ended entry of that record
      binds no instance, while a listing of the displaced volume shows the row's instance. The
      third is the row of the host that attaches the replacement. The step then sends no attach
      request, no detach and no flip. Under the first two and under the third for a named spare the
      loss fence stands with its clock: the step reads the displaced volume's listing on every
      tick, writes the barrier for an instance it sights, and from the bound of the loss stage or
      of the fence on reads `Alarm(Fence)` beside `Alarm(RowMismatch)`, which raises the fence's
      page. The alarm ends when the report states the row's instance, when the listed instance of
      an ended entry's row detaches, or when the report is older than the fresh window; the reads
      and the escalation are those of the fourth cause. That cause's read takes the `instance` of
      each reporting host of the zone, which this refusal needs: it reads the report of every host
      of the zone, and a report of a host with no entry that states a
      row's instance contradicts that row as well. While the alarm stands the shard's `Replace`
      keeps its unit of `replacements_inflight_max`, so at the default of one no other shard's
      replacement starts. An `Attach` of a slot's host that reads
      `Alarm(RowMismatch)` is a recorded standby whose report came to contradict its row: the
      loop sends no attach request for the row's instance while the report stands, ends the
      entry `attach_stuck_us` behind the first survey that read the contradiction, and gives the
      slot to another host. A
      `RecordAttach` of a slot's host
      that reads `Alarm(Binding)` or `Alarm(RowMismatch)` on every tick outside warm-up whose survey
      read the zone, the census and the shard's records is a first
      standby record that the plan parks (`Plan::parked`, `Plan::mismatched` in
      `failover/zone_loop/plan.rs`): the shard row reads `Enrolling` in phase `Reserved` with no
      blocker, and the shard gets no standby while the alarm stands. The row carries `closed` `EntryCap`
      where the record that the first record would leave holds no row for the ended owner's mark and no
      earlier cause parks it (`Parked::Capped`). `Alarm(RowMismatch)` has the
      fourth cause, for the slot host's row or for the row of a live entry that binds no instance.
      A slot whose host's report contradicts its row keeps that host until the slot's clock passes
      `attach_stuck_us`, when the plan passes that host over for the shard (`ZoneLoop::slots`) and
      gives the slot to another host that passes its checks, where the zone holds one. Until then the shard
      gets no other host, and its shard row reads the blocker `NoEligibleHost` beside the
      alarm, which the published status carries. Where the listing refuses the record as well, the
      line reads `Alarm(Binding)` and the row no blocker.
      `Alarm(Binding)` is the listing's refusal of the rows, or an entry that binds the slot host's
      instance. One state behind it ends by no loop step: a live entry of the record binds no
      instance, the directory's row for its host names an instance that a gone entry of another host
      binds, and the listing shows that instance. The first record refuses the row as another
      host's, and the row holds the detach of the listed instance. Read the `instance` of that
      host's report under `{report_viewer}`. Where it states the row's instance, the loop binds the
      entry on its next survey and the alarm ends. Where it states another instance, the loop
      detaches the listed instance as the gone entry's, and the alarm reads `RowMismatch` until the
      row is corrected. A report of another host of the record, live or paired, that states
      the listed instance holds that detach: the instance is then that host's attachment by its
      own report. The hold reads that host's last report, whatever its age, and no row. It ends
      when a later report of that host states another instance or none, when the directory lists
      that host retired, or when that host is no longer live or paired in the record. While it
      stands, each tick reads `Alarm(Binding)` on a `Detach` of the host whose ended or gone entry
      binds the instance, or on the owner's `End` or `Detach` where the instance is the owner's
      own, and the held `Detach` of an ended owner reads `Alarm(Fence)` as well from the fence's
      bound on. Read the `instance` of each live or paired host's report under `{report_viewer}`
      to find the host that states the instance. Where the report states no instance or the host does not report, both
      refusals stand: read on the control plane under `{ec2_read_role}` which machine is the host.
      The acts that end that state, a restart of the host's agent on a build whose report states
      its instance, and the row's correction with its restart: `TBD - BLOCKS EXECUTION`; escalate
      to `{escalation_owner}` with the record, the row, the listing and the report. No loop step
      ends an attach whose end is refused for the first or the second cause, or an attach whose pair
      carries another key that is not spent, while the record stands so, and no operator act frees it on
      this tree; escalate to `{escalation_owner}` with the record, the directory rows of the record's
      hosts and the listing. An end that the listing refuses is planned again once the listing admits the
      rows: the listed instance that no entry binds detaches, or a restarted process that runs the gated
      actuation admits a directory whose row names the attached instance
      ([the reconciler guide](../../agents/reconciler.md) states which instance a row names and how a
      corrected row is admitted). No process on this tree runs that end. The read that shows whose
      attachment a listed instance is, which the `instance` of a host's fresh report states under
      `{report_viewer}` for a host that reports and no read states for a host that does not, and the
      row correction with its restart: `TBD - BLOCKS EXECUTION`; escalate to `{escalation_owner}` with
      the same three reads. This build writes neither form: `record_standby` binds an instance
      to every live entry in the write that records a standby attach, and `VolumeRecord::enroll` admits a pair
      only under its entry's key. A record retained from format 2 can hold an attach with no instance
      (`failover/records.rs`).
- **Expected invariant:** one stall per shard.
- **Timeout:** none.
- **Deviation:** none of these: escalate.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the match.

## Stall 1: the pair cap is reached

Ended pairs leave only by the owner's drop, so successors that each enroll and end with no owner past its fencing
boundary fill the pair cap `min(owner.registrant_max, 8)`, and the next attach refuses `PairCap`. The detach waits
too, since it needs the entry ended with no pair.

### Step P1: Recover the owner

- **Effect:** REVERSIBLE
- **Precondition:** stall 1, or the `EntryCap` branch of step 2 or its `OwnEntry` branch for an `Ended` entry
  whose pair is still recorded below the pair cap, in each case while the owner does not serve past its fencing
  boundary.
- **Target proof:** the shard record's owner and its entry.
- **Action:** read why the owner does not serve past its fencing boundary, and recover it by its runbook
  ([RB-blocker](RB-blocker.md), [RB-hold-device](RB-hold-device.md)); or, once the gate opens, a host that already
  holds a live attach of the volume with its pair enrolled is designated and takes over
  (`TBD - BLOCKS EXECUTION` on this tree). At `PairCap` the record refuses a new attach, fresh or standby, for
  every other host. A live attach with no enrolled pair reads `PairCap` too where the recorded pairs alone
  reach the pair cap, since its enrollment would be refused at the full pair set (`Closed::of`). Below that it
  can still enroll, unless a recorded pair holds its entry's key (`KeyTaken`), by the host's own step
  (`enroll_standby` in `failover/reconcile.rs`): once the gate opens,
  wait for it before judging that no host's pair is enrolled. On this tree that step takes `StandbyGate` and
  no process runs it (`TBD - BLOCKS EXECUTION`): do not wait, and count such a host as not enrolled. With no
  host whose pair is enrolled or can still enroll, and no way to recover the owner, escalate to
  `{escalation_owner}`.
- **Expected invariant:** once an owner serves past its fencing boundary, it drops each ended pair after a Report
  it submitted shows the pair's key absent, and the loop's detach follows. On this tree:
  `TBD - BLOCKS EXECUTION`. The owner's drop and the loop's detach both stand behind `StandbyGate`, so no
  process runs either; do not wait `{recovery_wait}` for them.
- **Timeout:** `{recovery_wait}` once the gate opens. On this tree no wait applies: the invariant reads
  `TBD - BLOCKS EXECUTION`.
- **Deviation:** the owner serves and the pairs stay. Where its `entries.registrants` reads `ended-registrant`:
  see stall 3. Where it does not, no host registers under an ended key, and the drop is the owner's own next
  step, after a Report it submitted shows each key absent (`Volume::owner_reclaim`). Once the gate opens, wait
  `{recovery_wait}` for it and escalate if the pairs stay; on this tree the drop stands behind `StandbyGate`
  (`TBD - BLOCKS EXECUTION`), so a serving owner leaves the pairs recorded: escalate to `{escalation_owner}`
  with the record and the owner's reports.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the record's pairs before and after.

## Stall 2: an ended entry waits for its detach

The loop marks an entry gone only after two settled listings omit its instance. While EC2 keeps listing the
instance attached, or the listings fail, or, behind an owner's ended attach, the listing omits the instance of the
named standby's live entry, or of another host whose live entry holds its enrolled pair, and the omitted host does
not read lost, or that host's live entry holds its enrolled pair and the volume's record names another shard
whose takeover fence waits, the entry stays `Ended`, that host reads
`OwnEntry` for a new attach, and the ended entries count toward `MAX_EVENTS` (16).

Where the volume's record names another shard than the one whose release waits, and the named shard's takeover
fence waits, no reading of a host as lost ends that wait: the listing has to show the instance of the named
shard's standby and of each other host whose live entry holds its enrolled pair, whether that host reads lost or
not. The named shard's own release of the same entry leaves out each host that reads lost and marks the entry gone
where every awaited host whose instance the listing omits reads lost, so read the named shard's record and its row
([RB-shard-unserved step 3](RB-shard-unserved.md#step-3-read-a-volume-record-that-names-another-shard)). A host
that reads live and whose instance the listing keeps omitting holds both releases.

### Step E1: Read EC2's view of the detach

- **Effect:** READ-ONLY
- **Precondition:** stall 2.
- **Target proof:** the volume id and the ended entry's instance.
- **Action:** read the attachment state of the instance in `describe-volumes`; read `zones.attaches.ended_unpaired`
  and the reclaim events (`zones.events.reclaims.detach-requested`, `detach-unknown`) in `status.json`, at
  `part.attaches.ended_unpaired` and under `part.events.reclaims`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)). The counts are the zone's: a rise
  shows that a detach outcome was counted somewhere in the zone, and neither that this volume and instance
  received a request nor when. This attachment's cadence stays unverified, and the EC2 listing is the step's
  deciding read.
- **Expected invariant:** the loop requests the detach at most once per `detach_settle_us`. On this tree:
  `TBD - BLOCKS EXECUTION`. The loop's detach and gone mark run from its actuation, which takes `StandbyGate`
  (`ZoneLoop::actuate` in `failover/zone_loop/actuate.rs`), so no process requests the detach and EC2 keeps
  listing the instance attached; do not wait two settle times for it.
- **Timeout:** two settle times and two ticks once the gate opens. On this tree no wait applies: escalate to
  `{escalation_owner}` with the record and the listing.
- **Deviation:** EC2 lists the attachment `detaching` for longer than `{detach_wait}`: open a case with
  `{escalation_provider}`. Force-detaching: `TBD - BLOCKS EXECUTION` (no production command sends it, O-13).
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the listings.

## Stall 3: a host keeps registering after its attach ended

A registrant under the key of an ended attach keeps the key present in the owner's Reports, so the pair is never
dropped and stalls 1 and 2 follow for that entry. The owner reads such a registrant as `ended-registrant`. One
reading is expected behind a host's detach; whether the detach ends that host's registration is the device's
behavior, unread for a host that holds no reservation beside another attached host
([the row REGISTRATION-END](../../storage-assumptions.md#the-assumptions)). The row `registrant-ended` tickets the
repeat: a serving owner whose `entries.registrants` reads `ended-registrant` over 6 reports (an assumed window).

### Step K1: Find the registering host

- **Effect:** READ-ONLY
- **Precondition:** `registrant-ended`, or an ended entry whose pair stays recorded while its host is no longer
  attached.
- **Target proof:** the entry's host and instance in the volume record.
- **Action:** list every recorded pair of the volume record that pins no live attach, each with its host, the
  kind of the entry it pins, by the pair's `attach` number against the record's events, and the host's latest
  event: these pairs are the candidates. Read the owner's `entries.registrants` over several reports. The label
  is one judgment of the whole Report. It reads `ended-registrant` while any registrant other than the owner's
  pair is a recorded pair that pins no live attach, or an unrecorded pair under a spent key, and it names
  neither the registering pair nor its host (`Registrants` in `failover/report.rs`). With several candidates
  it does not show which one registers, and with one candidate it does not show that the candidate is the
  registrant. The read that binds the registering key to one candidate: `TBD - BLOCKS EXECUTION` (no
  production command lists a device's registrants with their keys and host IDs, or a host's registrations).
  Read the host's own process state for the volume: `TBD - BLOCKS EXECUTION`.
- **Expected invariant:** the binding read names one candidate pair as the registrant; that pair pins an `Ended`
  entry, and its host holds no live attach of the volume. Until that read exists, this step names no host and
  step K2 stays unrun.
- **Timeout:** none.
- **Deviation:** the host holds a live attach again under a new entry: the old pair is still the stall. It stays
  recorded, counts toward the pair cap and keeps `registrant-ended` firing, since the label judges a recorded pair
  with no live attach of its own entry. That pair pins no `Ended` entry: a host that retains an `Ended` entry
  takes no new attach (`OwnEntry`, `Closed::of` in `failover/standbys.rs`), so the pair pins an earlier attach of
  that host, as one that a later format-2 detach or force-detach marks. The owner drops only the pairs of
  `Ended` entries (`VolumeRecord::ended_pairs` and `VolumeRecord::dropped` in `failover/records.rs`), and its
  reclaim step removes no registration under the key of any other recorded pair. A stop of the registration by
  the old entry's key therefore frees nothing, and it ends what the host's process does under its new entry:
  the wait of a host that the shard record names standby or in no role, at the process's next read of the stop
  flag, and the serving tenure of a host that the record names owner, at the end of its turn (`wait_with` and
  `serve` in `host/serve.rs`). Keep
  step K2 unrun, leave the host's new attach as it is, and escalate to `{escalation_owner}` with the volume
  record and the owner's reports. The same holds for every pair that pins no `Ended` entry, whether or not its
  host attached again. The volume record lists no pair
  for the registrant, as where it holds no recorded pair that pins no live attach and the label still reads
  `ended-registrant`: the label's second producer, a registration under the key of an ended attach whose pair
  the record does not hold (`entries.registrants` in `failover/report/contract.json`, `VolumeRecord::registrant`
  in `failover/records.rs`). The owner has dropped the pair, or the record has shed the entry, or the pair was
  never recorded. Where the record still retains the ended or gone entry of the key's number, or the attach entry
  of that number that a later format-2 detach or force-detach marks, which is no live attach and leaves its key
  spent (`VolumeRecord::spent_key` in `failover/records.rs`), that entry names the host, and its instance where
  it binds one; where the record retains no entry of that number it names neither. Either way no pair is left to
  drop, so the registration holds no slot back: an ended entry's detach, gone mark and shed wait for no owner drop.
  The serving owner's reclaim step removes such a registration by its ended-attach Preempt, which admits an
  unrecorded pair that the record classes ended (`EndedPreempt` in `storage/device/reservation.rs`, submitted by
  `Volume::owner_reclaim`); on this tree that step stands behind `StandbyGate`: `TBD - BLOCKS EXECUTION`. The
  key's number shows only in the device's registrants, and the command that lists them with their host IDs reads
  `TBD - BLOCKS EXECUTION`: stop here, keep step K2 unrun, which asks for a recorded pair, and escalate to
  `{escalation_owner}` with the volume, the owner's reports, the volume record, its ended and gone entries that
  hold no pair and its detach-marked attach entries.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the reports.

### Step K2: Stop the host's registrations

- **Effect:** IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step K1 named the host by the read that binds the registering key to its pair, the pair
  pins an `Ended` entry, and the host holds no live attach of the volume; `{approver}`, not the requester,
  agrees.
- **Target proof:** the host and its instance, against `{directory_file}`. The read that binds the stop to one
  run of a process, the volume's newest incarnation and its process id: `TBD - BLOCKS EXECUTION`. A published
  host report cannot give it: its entry for a volume holds neither the process id nor the incarnation of the
  run that produced it (`VolumeEntry` in `failover/report.rs`), so on a host that runs several volume processes,
  or that restarted one, a report does not show which run still registers. A process gives both to the host
  agent in its status (`Status` in `host/link.rs`), and no owner process or supervisor ships on this tree, so no
  command shows an operator that status. Until a supervisor or process-status read binds the volume and the
  incarnation to the process that is stopped, keep this step unrun. A
  shard-record read issued right before the stop
  ([reading a store record](README.md#reading-a-store-record)), of every shard record of the store table. List
  the keys that begin `shard#` from the table itself, to its last page, with the scan of
  [RB-orphan-cleanup step 2](RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records), and not from
  the directory file or from `status.json`. A record names its owner only in its own fields, so no list of the
  shards the host owns exists before the records are read: a directory entry holds a shard, its zone and its
  layout and no owner (`ShardEntry` in `failover/zone_loop/directory.rs`), and `status.json` holds one row for
  each shard of the current directory alone, while the store keeps the record of a shard the directory omits.
  Read each record, then filter the records for the host: the record of the volume's shard names the host
  neither owner nor standby, and no record of the table names the host owner. Run the scan as that step writes
  it and add no option to it. A scan that fails, that ran with an option added, or whose output is cut short (it
  carries `NextToken` or `LastEvaluatedKey`), an incomplete read or an undecodable record proves no role absent:
  the host is not stopped. A host that the read names in a role of the volume's shard, or owner of any
  shard, is not stopped under this step: escalate to `{escalation_owner}` with the records. One owner process
  runs per attached volume and takes its role from the records at each start (`role` in `host/recover.rs`), so
  the process this step stops is the host's owner process of the volume: read the role the shard record names
  the host in, which is none where the scan's rule holds. List the other shards the host owns whose records name a
  standby on another host, from the scan's records: the host-wide health bit can move each of them that the
  host's unhealthy heartbeat leaves out, and all of them once the host's heartbeats stop.
  [RB-blocker](RB-blocker.md) bounds that list in its steps T2 and V2, where it aborts at more than
  `{stall_stop_max}` shards or a shard whose standby is not live. This step is stricter and admits no listed
  shard: the scan's rule stops no host that owns a shard, so both bounds hold at every stop it admits. Each
  record of the scan is current when it is read and no later, so a read of the volume's shard record, by its own
  key, follows the scan right before the stop, and with it a read of the record of every shard that the scan
  read naming the host its standby or the host of its spare. One more read goes with them, of the volume's record by
  its own key: step K1 read the host's attach entries, and a host that took a new live attach of the volume since
  then passes every shard-record read, so the stop needs the host's latest entry of the volume to read `Ended` still. An existing record comes to name a new owner from
  those two fields alone: a takeover and a planned transfer name the record's standby (`taken_over` and
  `transferred` in `failover/flip.rs`), and a flip names the spare's host (`flipped`). Abort when the shard
  record names the host owner of the volume, with or without a standby, or names it standby, and when one of the
  other records read again names the host owner, and when the volume record's latest entry of the host reads other than `Ended`: this step stops no owner process by plan, since with a live
  standby the stop turns the health bit false one grace later, which can move the stopped process's shard and
  each other shard the host owns whose record names a standby on another host and whose tenure the host's
  unhealthy heartbeat leaves out, and with none it ends the owner while no host takes the shard over. It stops no named standby either: a standby
  becomes owner by its own takeover, which a nomination or the takeover fence's mark of the owner starts and which
  the stop does not interrupt once it runs (`stand_by` in `host/recover.rs`), or by the owner's planned transfer while the process is stopped. On
  an abort do not stop; escalate to `{escalation_owner}` with the records. The host agent
  turns the host's health bit false for a process that gives no status, where its last synced record names the host
  owner of the process's volume and a standby on another host. It does so by the silent state of
  [the health bit of a host](RB-blocker.md#the-health-bit-of-a-host): once the role's silence clock is more than
  `RESTART_GRACE_US` (60 s) old, which behind a turned count of starts it is at once, and a last status that is a
  parked or closing one is itself older than `STALE_US` (3 s). A role that the agent marked as taken over is the
  exception: it leaves the bit as it is until the volume serves. The bit is host-wide, and a standby's detector that reads the
  host failed by it nominates each shard the host owns whose tenure the host's unhealthy heartbeat leaves out:
  a shard whose tenure that heartbeat lists on an active volume keeps its owner, and every shard whose
  record names a standby on another host is open once the host's heartbeats stop (`healthy` in `host/agent.rs`,
  `Watch::kept` of the host detector).
  [RB-blocker](RB-blocker.md) carries the stop of an owner process, under its own approvals and under its own
  target proofs (steps T2 and V2). These reads do not rule that case out. The agent judges the stopped process
  by the records of its own last sync (HOST-HEALTH in `host/agent.rs`), which can be older than the records this
  step reads, and the host report holds no field of them. Nor is the scan a snapshot of the table: each record
  is current when it is read and no later, so a record read early can name the host owner by the time of the
  stop, and a shard record written behind the scan's page is not in its output. No step of this runbook holds
  the host's roles fixed from the scan to the stop. Treat every stop of this step as one that can reach it: that
  is why the step carries the class of an owner-process stop and asks for `{approver}`.
- **Action:** stop the process on that host that registers for the volume: `TBD - BLOCKS EXECUTION` (no owner
  process or supervisor ships on this tree). A stop request ends a waiting or parked process at its next read of
  the stop flag and a serving one at the end of its turn (`wait_with` and `serve` in `host/serve.rs`), each
  `Exit::Stopped` with no final status, so the agent keeps the process's last status. While the agent's last
  synced record names the host owner of the volume beside a standby on another host, the health bit reads false
  once the role's silence clock is more than `RESTART_GRACE_US` old and a last status that
  is a parked or closing one is itself older than `STALE_US` (`healthy` in
  `host/agent.rs`; [the health bit of a host](RB-blocker.md#the-health-bit-of-a-host) states what that clock counts from),
  and the standby of each shard
  the host owns by then can take it over as in
  [a held owner on a live host](RB-blocker.md#a-held-owner-on-a-live-host). While the agent's record names the
  host standby or in no role for the volume, or the agent marked the owner's role as taken over and the volume has
  not served since, the stop leaves the health bit as it is.
- **Expected invariant:** the serving owner's reclaim step removes a registration that still stands under the
  ended key, a later Report shows the key absent, and the owner drops the pair (`Volume::owner_reclaim`). On this
  tree: `TBD - BLOCKS EXECUTION`. That step stands behind `StandbyGate`, so no process runs it; do not wait
  `{recovery_wait}` for the drop. The volume stays. A read of the volume's shard record after the stop names the
  host in the role the target proof read, which is none. A `healthy` reading does not show that: a takeover and
  a planned transfer both write the new owner with no standby (`consumed` in `failover/flip.rs`), and the health
  rule judges only a role whose record names this host owner and a standby on another host, and leaves out one
  that the agent marked as taken over (`healthy` in
  `host/agent.rs`), so `health` reads `healthy` past the grace while the shard's owner process is stopped. Once
  `RESTART_GRACE_US` plus `{takeover_wait}` have passed since the stop, a second scan of every shard record, read
  as the target proof reads the first, names for each shard the owner and the `(g, E)` the first scan named, and
  returns no shard record the first did not. One `health` read does not show that either: each sync rebuilds the
  roles the health rule judges from the records it carries (`sync` in `host/agent.rs`), so once a shard has
  moved off the host no record names this host its owner beside a standby on another host, and the bit reads
  `healthy` again.
- **Timeout:** for the drop, `{recovery_wait}` once the gate opens. On this tree no wait applies: the invariant
  reads `TBD - BLOCKS EXECUTION`. `RESTART_GRACE_US` plus `{takeover_wait}` for the host part's `health`, which
  can read `healthy` until the grace has passed and fall after it, and for the second scan of the shard records.
  None for the shard record's read after the stop, which follows the stop at once.
- **Deviation:** the key stays: escalate. The host part's `health` can read `unhealthy` on a report after the
  stop; it does not after every stop.
  Three conditions give it, each for a shard whose last synced record names the host owner beside a standby on
  another host (HOST-HEALTH in `host/agent.rs`): the process of the record's active volume reports a hold, it
  is silent by the two ages the Action states, or the agent holds no status of
  it for longer than the grace. The stop of this step produces the second, and the bit does not say which of
  the three stands. Read it as the case the target proof names, and escalate to `{escalation_owner}` with the
  records and the reports, whose owner entries hold each process's phase and exit label; where no takeover
  follows, follow [RB-blocker](RB-blocker.md#step-h1-read-the-holds-cause-and-the-standbys-readiness) step H1's
  deviation. A report that still reads `healthy` after the grace is the other outcome and no deviation: the
  agent's last sync names the host in no such role for the stopped process's volume, or the agent marked that role
  as taken over and the volume has not served since. The bit does not say which, so it shows no role: the record
  reads below decide. One report shows the
  bit at that report alone. The bit can have read false between the stop and the report and read true again once a later sync dropped the role
  from the agent's view, as after a takeover that committed (`Agent::sync` rebuilds the roles it judges at
  each sync, `host/agent.rs`). Before concluding that no takeover committed, read every shard record again as
  the Target proof does and compare it with the records read before the stop. Those records name the host
  owner of no shard, so the stop can cause a takeover only of a shard the host came to own after its record
  was read. A shard whose owner or `(g, E)` differs from its record read before the stop, and a shard record the
  earlier scan did not return, can be such a shard, whatever `health` reads by then. Compare `g` beside `E`: a
  flip starts `E` again at 0 in the next generation (`flipped` in `failover/flip.rs`), so a record can read the
  same owner and the same `E` at another `g`. The two reads cannot tell
  such a shard from an unrelated restart or takeover, so treat it as a possible committed takeover: take the
  second case of the Rollback, and escalate to `{escalation_owner}` with both reads. A later sync that names
  the host owner of that volume beside a standby on another host still turns the bit false while the process
  stays stopped, by the silence or by the missing status, so read the bit again for as long as the process stays
  stopped.
  The shard record read after the stop names the host owner of this volume, with or without a standby, where the
  target proof read it in no role: the target proof did not hold when the process stopped. No write names this
  step's host owner of the volume behind a target proof that held, while the host's latest entry reads `Ended`:
  a takeover and a planned transfer name only the record's standby (`taken_over` and `transferred` in
  `failover/flip.rs`), and neither commits for such a host. Its own process starts no takeover without its
  enrolled pair on a live attach (`stand_by` in `host/recover.rs`), and the owner's transfer reads the volume
  record behind the shard read its write conditions on and refuses a target with none (ENDED-GRANTS-NOTHING in
  `host/lane.rs`). A flip names the spare's host on the spare volume (`flipped`). No process serves the shard.
  With no standby named, no host takes it over, and the bit falls at
  the next designation: the sync that names a standby on another host turns it false in the agent's turn that
  takes that sync, once the silence clock of the stopped process's role is older than the grace. With a standby on another
  host already named, the bit falls as soon as that clock is older than the grace, with no further write. A role
  that the agent marked as taken over falls in neither way. In
  both cases the false bit can move the stopped process's shard and each other shard the host owns whose record
  names a standby on another host and whose tenure the host's unhealthy heartbeat leaves out
  (`healthy` in `host/agent.rs`): run the roll-forward below at once; do not wait for the key or for the grace.
  A read after the stop that names the host standby is one of two: a target proof that did not hold, or a
  designation computed before the end of the host's attach that committed behind a proof that held. A designation
  tests the host's enrolled pair on a volume record it reads ahead of its shard read and writes by a
  compare-and-swap on the shard record alone (`Reconciler::designate` in `failover/reconcile.rs`), and the end of
  an attach writes the volume record alone (`Reconciler::end_attach`), so an end that commits behind the
  designation's read of the volume record fails no condition of its write. Roll forward by that role in both,
  and record in the evidence the `ver` of the shard record's item as the read right before the stop and the read
  after it returned it: an equal `ver` shows a proof read wrong, since that read already named the host standby,
  and a changed one a write that committed behind the read.
- **Retry or reconcile:** do not repeat the stop on another host.
- **Rollback or roll-forward:** None for a takeover the stop started: a committed takeover names the standby
  owner at `E + 1` with no standby (`taken_over` in `failover/flip.rs`), and restarting the stopped process
  returns none of it. Roll forward by the role the shard record read after the stop names the host in. No role,
  as the target proof read it, has two cases. In the first, where no takeover committed, start the process
  again: its next incarnation takes the role the records give it (`role` in `host/recover.rs`). For the host
  this step targets, which the shard record names neither owner nor standby, that role is `Unnamed`, whose wait
  issues no Register, or for a retired volume `Retired`, which ends the incarnation with `Exit::Retired` and
  parks the process: it holds no device and issues only role reads (`Exit::parks` in `host/exit.rs`, `wait` in
  `host/serve.rs`). Neither registers, so the restart brings back no registration under the ended key. In the
  second, where the stop turned the host's health bit false and a takeover committed, a restart returns nothing
  of it: the next incarnation reads the records the takeover wrote, and a host the record no longer names owner
  takes no tenure. No step returns a committed takeover;
  [RB-blocker](RB-blocker.md#step-v2-stop-the-stale-process) states the roll-forward, which is the one path
  then. Owner: start the process again at once: `TBD - BLOCKS EXECUTION` (no owner process or supervisor ships
  on this tree). The new incarnation reads the record, which names its host owner at `E` above 0, and runs the
  same-host restart (`classify` and `recover` in `host/recover.rs`). What that restart ends in goes by the host's
  latest entry on the volume record, read again after the stop. Where it reads `Ended`, as step K1 read it, the
  restart refuses `Local::Ended` at its first read of the two records, with no flip and no recovery hint, and
  the incarnation ends `Exit::Refused` and parks (`Restart::run` and `disposition` in `failover/restart.rs`,
  `restart_exit` in `host/recover.rs`, `Exit::parks` in `host/exit.rs`): no report reads the volume's entry
  `serving`, and no wait brings it. Another host's takeover recovers the shard: that of a standby the record
  names with its pair enrolled on a live attach, or, with none such, that of a host the loop attaches fresh to
  the retained volume and designates, which `need-fresh` counts. `owner-attach-ended` counts the shard in both
  cases, and the parked owner can turn the host's health bit false once a standby is named
  ([a transfer to an ended target](RB-handoff.md#a-transfer-to-an-ended-target)). The roll-forward ends at the
  escalation: escalate to `{escalation_owner}` with the records and the report. Where the host holds a live
  attach again under a new entry, the restart can serve: its first status replaces the stopped incarnation's row
  of the volume in the agent's table (`receive` in `host/agent.rs`), so the health rule judges the role by the
  running process. The roll-forward ends when the owner passes
  [the serving check](README.md#the-serving-check) on host reports issued after the start; where it does not within
  `{recovery_wait}`, go to
  [RB-blocker](RB-blocker.md) step 1. Standby: start the process again at once: `TBD - BLOCKS EXECUTION`, and do
  not wait for the owner to drop the pair. The owner keeps every pair the volume record holds for a host the
  shard record names owner or standby (NAMED-PAIR-KEPT, `droppable` in `host/duties.rs`), so that drop cannot
  come while this branch applies. The process enters the standby wait, which issues no Register
  (ENROLL-BEFORE-REGISTER in `host/recover.rs`), and what follows goes by the host's latest entry on the volume
  record, as for the owner. Where it reads `Ended`, the process publishes `entries.role` `unrecorded` and starts
  no takeover, since the `standby` role of its status and the takeover both ask for the host's enrolled pair on a
  live attach (`standing` and `stand_by` in `host/recover.rs`): the shard has no standby that can take it over.
  The loop counts a named standby with no live attach of the active volume lost and opens the shard's need for
  another host (`need_of` in `failover/standbys.rs`), and the owner drops the pair only after a designation names
  another host: until then the pair stays, and the stall with it. The roll-forward ends at the escalation:
  escalate to `{escalation_owner}` with the records and the report. Where the host holds a live attach again
  under a new entry, the process takes a nomination once its `standby` status is fresh (`nominate` in
  `host/agent.rs`). Until a host report shows that
  status, start no planned transfer of the shard to this host ([RB-handoff](RB-handoff.md) step 1 reads the
  target's report entry): the transfer's checks read the records and no status of the target's process
  (`transferred` in `failover/flip.rs`), so a planned transfer names the host owner while its process is
  stopped.
- **Evidence:** both persons, the shard records of the scan before the stop and of the scan after it, the
  records read again right before the stop, the shard record read after the stop, the host part's `health` read
  after `RESTART_GRACE_US` has passed since the stop, the reports before and after, and for a roll-forward the
  host report that shows the started process's entry.

## A displaced shard's slot host

When the shard record names a live, attached standby and the census entry names another host, the shard is
displaced (SLOT-HOST in `failover/zone_loop/plan.rs`). Its exposure clock stays closed while the standby is live and
attached with its pair enrolled and the loop does not read it silent, so its status reads `named` or `enrolling`,
never `past`, and no row of its own fires. While the standby's live attach holds no enrolled pair, or the loop reads
the standby silent (SILENT-STANDBY in `failover/zone_loop/plan.rs`), the clock runs. The shard then reads `enrolling`
while the plan reads it `Enrolling` in phase `Reserved` or later, which the entry host's enrollment gives it, or in
phase `Unreserved` with the reservation the tick's plan admitted, and `within`, then `past`, only otherwise, where
`no-standby-past-target` counts it. A shard that reads `enrolling` this way for longer than `attach_stuck_us`
counts in `enrolling-past-stuck-bound`, a row of the standby-capacity guide
([RB-route-standby-capacity](RB-route-standby-capacity.md)). A slot host whose
live, unenrolled entry the loop never requested is stuck after `attach_stuck_us` (900 s) of surveys that read the
shard displaced; the plan ends that entry, and the named standby takes the census entry back where the loop does
not read it silent. A silent named standby is no incumbent and no candidate of the shard's start
(`Zone::incumbent`), so behind that end the entry goes to another host the plan accepts, and the shard reads
`StandbySilent` where it accepts none. A displaced shard
whose named standby's pair is enrolled and does not read silent, and that stays displaced, shows only as its
blocker. Behind a silent standby the entry host is the standby's successor: the row carries the blocker
`StandbySilent`, and the row `standby-silent` of the standby-capacity guide reads it.
