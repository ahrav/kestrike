# RB-route-standby-capacity: investigation guide for the standby-capacity route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 10 |
| Status | DRAFT |
| Outcome | The operator knows why a shard lacks a standby and has opened the procedure its row names, or has recorded an observation. |
| Applies to / excludes | Every alarm row whose `route` is `standby-capacity` and whose `runbook` is this guide. The census rows and `attach-closed` name their procedures directly ([RB-census](RB-census.md), [RB-attach-slots](RB-attach-slots.md)). |
| Entry conditions | A standby-capacity alarm fired. |
| Global abort | A step would act: every action is a step of the procedure the table names. |
| Required access | `{state_dir}`; `{report_viewer}`; `{store_read_role}`; for the `fresh-held-zone-host` row, `{directory_file}` on `{reconciler_host}` (its hosts' zones, states and partitions) and `{ec2_read_role}` (the instance read). |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` |
| Verification | The procedure the table names is open, or the observation is recorded. |
| Escalation | `{escalation_owner}` |
| Entry points | `no-standby-past-target`, `need-fresh`, `fresh-held-zone-host`, `fresh-held-operator` (ticket). |
| Evidence | The alarm record and the fields read, in `{evidence_store}`. |

An alarm confers no authority. A page never licenses a takeover, a replacement, a retirement or a hold release.

## Decision table

| Alarm | Severity | Means | Read first | Procedure |
| --- | --- | --- | --- | --- |
| `no-standby-past-target` | ticket | A shard's exposure clock runs past `standby_target_us` (600 s). The clock runs while a `Shared` shard whose row reads another state than `Initial` has no live named standby whose live attach of the active volume holds an enrolled pair: a named standby that reads live and attached with no enrolled pair cannot take over, so the plan counts its shard as needing a standby (`need_of` in `failover/zone_loop/plan.rs`). Such a shard reads `enrolling`, where this alarm does not count it, while the plan reads it `Enrolling` in phase `Reserved` or later, or in phase `Unreserved` with an admitted reservation: the standby's own census entry, a displaced entry host's enrollment and, from the tick that admits its reservation, a named standby with no census entry whose attach has yet to land all read so, for as long as that enrollment lasts and however long the clock has run. It reads `within`, then `past`, only otherwise. A shard whose record states `Instance` or `Attached` reach takes no standby and runs no clock: the survey reads it protected (`Zone::protected` in `failover/zone_loop/plan.rs`) in every state it gives that shard from its record, and its standby state reads `unneeded`, so this alarm never counts it. The clock is kept by shard number, so one that a `Shared` record opened under that number closes at the first survey that assesses the single-reach record, one whose row reads other than `Unobserved`; a row that reads `Unobserved` keeps an open clock as it stood, and the alarm does not count it by that clock: an unread shard's standby state reads `unknown` (`standby` in `failover/report/status/build.rs`), which counts in `zones.standby.unknown` and not in `zones.standby.past`, however long the clock has run. A displaced shard whose named standby's pair is enrolled keeps its clock closed and never reads `past`. A shard past `E = 0` whose named standby holds a live attach of the active volume with its pair enrolled while its host reads unknown or in conflict reads `unknown` and counts in `zones.standby.unknown` until the loop judges that host, under every state the survey gives it but one: an enrollment the survey reads `Enrolling` in phase `Reserved` or later, or in phase `Unreserved` with the reservation the tick's plan admitted, reads `enrolling` and counts in `zones.standby.enrolling`. With no enrolled pair for that standby's live attach, the shard reads `enrolling` under such an enrollment and otherwise by its exposure clock, `within` and then `past`, whatever its standby's host reads. The row guards on `zones.flags.warm-up`, so on the reconciler service of this tree it stays quiet while the warm-up hold stays on (the last paragraph of this guide). | the shard row's `exposure_us`, `overdue`, `state`, `blocker` | The blocker names it: `CensusFull` [RB-census](RB-census.md); `AttachClosed` [RB-attach-slots](RB-attach-slots.md); `DeviceFailureHold` [RB-hold-device](RB-hold-device.md#step-d1-read-the-hold); `ControlPlaneUnavailable` [RB-control-plane](RB-control-plane.md); `RestartHeld` [RB-unknown-write](RB-unknown-write.md); `RecordedHolderHold` [a recorded-holder hold](RB-blocker.md#a-recorded-holder-hold); `SelfSuspect` [a host that suspects itself](RB-blocker.md#a-host-that-suspects-itself); otherwise observation. |
| `need-fresh` | ticket | A shard's owner reads lost (a retired host, host evidence, or an ended attach of the active volume) and its record names no standby, a lost one, or one whose live attach of the active volume holds no enrolled pair. | `zones.needs.fresh`, which only `status.sealed` holds; `status.json` prints no need count, and the read of the sealed status is `TBD - BLOCKS EXECUTION` ([reading the reconciler status](README.md#reading-the-reconciler-status)), and the count is read nowhere else: the alarm record names the row, the series, the time and the severity and carries no count (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`), so record the alarm record and that the field was not read. Then the shard rows' `state` and `blocker`: `Enrolling` with `need` `Fresh`, or `NoCandidate` or `Closed`; a row prints `need` only for `Enrolling`. The count takes every shard the tick read whose need is fresh, whatever state its row reads (`Builder::shard` in `failover/report/status/build.rs`), and `assess` (`failover/zone_loop/plan.rs`) returns `RetirementRequested`, `Replacing`, `ReplacementHeld`, `ReplacementExhausted`, `LossUnconfirmed` and `VolumeImpaired` before it reads the need. So a row in one of those six states can hold a fresh need too: it goes by its own state's procedure, and its need stays undecided until the decoder exists. A `NoCandidate` or `Closed` row can stand for a standby need as well: for each, read the shard record and the record of its active volume ([reading a store record](README.md#reading-a-store-record)) and take the need as `need_of` does (`failover/zone_loop/plan.rs`, which wraps `need_of` of `failover/standbys.rs`), as far as the records give it. The decoder of those records is `TBD - BLOCKS EXECUTION`: until it exists, every `NoCandidate` or `Closed` row stays undecided. It is fresh when `E` is above 0, the owner reads lost or holds no live attach of the active volume, and the record names no standby or one that reads lost, holds no live attach, or holds a live attach that no recorded pair pins. The records give the attaches and not the hosts' verdicts: whether a host reads lost is the loop's judgment (`host_evidence` in `failover/zone_loop/evidence.rs`, from the directory's retirement of the host, its report silence and its instance's EC2 state), `status.json` prints it only as the zone's counts under `verdicts`, and no read of this guide rebuilds it for one host. So the records settle a row as fresh only when its owner holds no live attach of the active volume and its standby is absent, holds none, or holds one that no recorded pair pins. A row whose owner holds a live attach of the active volume, or whose named standby holds one that a recorded pair pins, stays undecided between the two needs, and the count of `zones.needs.fresh`, less the rows already known fresh, is an upper bound on the fresh rows among all the undecided rows, those of the six states included. That bound is unread while the read of the sealed status is blocked: record each undecided row as undecided, and take no number of fresh rows from it | Observation; beside `owner-attach-ended`: [RB-route-recovery](RB-route-recovery.md#reading-owner-attach-ended-beside-need-fresh); during a handoff the operator is running: [RB-handoff](RB-handoff.md#a-transfer-to-an-ended-target). An undecided row is recorded as undecided with its records, and read again by its blocker as the `no-standby-past-target` row reads it: both needs are observations here, and neither read licenses an act. |
| `fresh-held-zone-host` | ticket | A fresh need stands while the zone host hold withholds new attaches: more non-retired hosts read lost or unknown than the largest partition holds, and more than `host_hold` of the active hosts read so. The row guards on `zones.flags.warm-up`, so on the reconciler service of this tree it stays quiet while the warm-up hold stays on (the last paragraph of this guide). | `holds.zone_host`, `verdicts`, `complete.instances` | Observation. `complete.instances` false: the instance listing is incomplete, and every non-retired host then reads unknown whatever its reports show (`host_evidence` in `failover/zone_loop/evidence.rs`), so the hold shows no outage; read the `instances-unread` row of the control-plane guide [RB-route-control-plane](RB-route-control-plane.md). `complete.instances` true: the hold counts hosts that read lost and unknown together (`zone_host_hold` in `failover/zone_loop/plan.rs`). A host in conflict, a fresh report beside an instance that is ended, stopping, stopped or absent from a complete listing, counts in `verdicts.conflict` and in neither test of the hold. `verdicts.unknown` 0 beside `holds.zone_host` true: the lost verdicts alone pass both tests, so they establish a zone outage with no directory read: [RB-zone-return](RB-zone-return.md). `verdicts.unknown` above 0: read `{directory_file}`. The verdicts cover the hosts whose `zone` in that file is the file's own and no host it lists for another zone, and `verdicts.lost` counts the `retired` ones among them as lost; every count below is over those hosts alone. The hold runs two tests over two host sets: the hosts not `retired` (`active` and `draining`) that read lost or unknown against the largest partition's host count, which is the most hosts short of `retired` that share one `partition` (`Directory::largest_partition` in `failover/zone_loop/directory.rs`), and the `active` hosts alone that read lost or unknown against `host_hold` of the active hosts. Take `verdicts.lost` less the hosts listed `retired`: that is the lost hosts listed `active` or `draining`. The status prints no verdict by host, so the lost `active` hosts number between that count less the hosts listed `draining` and that count. Where that count alone exceeds the largest partition's host count, and that count less the `draining` hosts alone exceeds `host_hold` of the active hosts, the lost verdicts establish a zone outage: [RB-zone-return](RB-zone-return.md). Where that count does not exceed the largest partition's host count, or does not exceed `host_hold` of the active hosts, unknown verdicts carry the hold. A host reads unknown beside a complete listing while its report is not fresh and its evidence falls short of a loss: its silence has not passed the silent window (`silent_periods` report periods, 6 by default), a report read went unanswered inside that window, or its instance is not ended and shows no stopped dwell (`stopped_dwell_us`, 300 s by default), no impaired dwell (`impaired_dwell_us`, 180 s) and no absence from `absent_ticks` complete listings in a row (2) (`host_evidence` and `tick_evidence` in `failover/zone_loop/evidence.rs`). So a zone outage reads this way too, lost on some hosts and unknown on the rest, until the silent window and a dwell have passed on each host. Before recording that no outage stands, read `complete.reports` on each document (false: a host's report read went unanswered on that tick, which starts that host's silent window again), read the state and status checks of the hosts' instances (the instance listing of [RB-control-plane](RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage)), and read `verdicts` again once the silent window and the stopped dwell have passed. A host whose instance reads stopping, stopped, ended or impaired, or is left out of the listing, reads lost once its windows have passed while it stays silent: read `verdicts` on later documents until it does, and take the counts again. Unknown verdicts that outlast the windows beside instances that read running with their checks unimpaired are silent hosts, which no zone return repairs: read the telemetry guide [RB-route-telemetry](RB-route-telemetry.md) for them and the control-plane guide [RB-route-control-plane](RB-route-control-plane.md) for the listings. Where the second test passes only with the `draining` hosts counted, or the directory's zones, partitions, retired hosts or draining hosts cannot be read, the reading stays undecided: record it and escalate to `{escalation_owner}`. |
| `fresh-held-operator` | ticket | A fresh need stands while the operator zone hold withholds new attaches. The row guards on `zones.flags.warm-up`, so on the reconciler service of this tree it stays quiet while the warm-up hold stays on (the last paragraph of this guide). | `holds.operator` | [RB-zone-hold](RB-zone-hold.md) |

### Step G1: Read the shard rows

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the zone part the alarm names.
- **Action:** read the field in the table's "Read first" column
  ([reading the reconciler status](README.md#reading-the-reconciler-status)).
- **Expected invariant:** the guide's reads move no ownership. A shard that lacks only a standby keeps its owner
  and serves. A fresh need shows that the reconciler's evidence reads the owner lost (a retired host, host evidence,
  or an ended attach of the active volume). That evidence fences nothing: the record names that owner until a
  takeover commits its compare-and-swap, and a silent owner whose instance reads impaired can still serve. Read the
  shard record ([reading a store record](README.md#reading-a-store-record)) and the owner's last host report before
  concluding that no owner serves the shard.
- **Timeout:** none.
- **Deviation:** the field no longer reads it: record it.
- **Retry or reconcile:** read the next document.
- **Rollback or roll-forward:** none.
- **Evidence:** the rows.

### Step G2: Open the procedure

- **Effect:** READ-ONLY
- **Precondition:** step G1.
- **Target proof:** the table's row of the alarm.
- **Action:** open the procedure the row names.
- **Expected invariant:** every action is that procedure's.
- **Timeout:** none.
- **Deviation:** the row reads "Observation": record it and escalate.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the procedure opened.

## Reading `need-fresh` beside `owner-attach-ended`

When the named owner's attach of the active volume has ended, whichever write named it owner, the owner parks
and publishes no status; no row names it. `need-fresh` fires for its shard, beside `owner-attach-ended` from the
recovery route, while `E` is above 0 and the record names no standby, one the loop reads lost (its host's verdict
reads lost, or it holds no live attach of the active volume), or one whose live attach of the active volume holds
no enrolled pair (`need` in `failover/standbys.rs`, under `need_of`); the shard waits for a fresh host's attach
and takeover, a reconciler step behind `StandbyGate` on this tree. A named standby with a live attach and an
enrolled pair gives no need whatever its host reads, live, unknown or in conflict: `need-fresh` stays quiet for
the shard, and of the two rows only `owner-attach-ended` fires. Where no other rule of the plan decides the
row's state it reads `Protected` or `StandbyUnknown`. At `E = 0` `need` returns no need either: the shard counts
in `owner-attach-ended`, its row reads `Initial` unless an earlier rule of the plan decides its state, and this
guide's reads name no recovery for it: escalate to `{escalation_owner}` with the alarm record of
`owner-attach-ended` and the `Initial` rows.
The records do not show whether a planned transfer or a takeover named the owner
([RB-route-recovery](RB-route-recovery.md#reading-owner-attach-ended-beside-need-fresh)); for a handoff the
operator is running, [RB-handoff](RB-handoff.md#a-transfer-to-an-ended-target) states the case. A shard whose
record states single reach (`Reach::Instance` or `Reach::Attached`) is given no standby need by `need_of`, is
retained by the volume-loss decision and is refused by the flip with `SingleReach`: it counts in
`owner-attach-ended` and never in `need-fresh`, and no fresh host or takeover is planned for it.

On the reconciler service of this tree the report source answers `Unreachable` for every host, so every active or
draining host reads `Unknown`. The zone host hold (`holds.zone_host`) then reads on whenever the zone's hosts that the
directory does not list `retired` outnumber the largest partition's host count and the zone has an active host:
every active host reads unknown, which is more than `host_hold` of them (`zone_host_hold` in
`failover/zone_loop/plan.rs`). `fresh-held-zone-host` stays quiet all the same. Its catalog row guards on
`zones.flags.warm-up`, and a guard on a hold flag keeps every record it matches out of the row's series. On this
tree the warm-up hold stays on for a run whose every admitted directory listed a host in the zone (`survey` in
`failover/zone_loop/plan.rs`), so `warm-up-unended` of the control-plane guide fires in its place
([RB-route-control-plane](RB-route-control-plane.md)). `no-standby-past-target` and `fresh-held-operator` carry the
same warm-up guard and stay quiet the same way. A row of the three fires on this tree only in a run that admitted
a directory with no host in the zone at some tick. The survey's flag for the reports latches on that tick
(`survey` in `failover/zone_loop/plan.rs`), so the hold can end and then stays ended for the rest of the run,
also under a later directory that lists a host
([RB-activation](RB-activation.md#step-4-the-service-has-a-report-source)).
