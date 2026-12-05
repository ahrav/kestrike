# RB-route-device: investigation guide for the device route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 4 |
| Status | DRAFT |
| Outcome | The operator knows whether the volume is lost or its reads fail checks, and has opened the procedure its row names, or has recorded an observation. |
| Applies to / excludes | Every alarm row whose `route` is `device` and whose `runbook` is this guide. `hold-device` and `hold-recorded-holder` name [RB-hold-device](RB-hold-device.md) directly. |
| Entry conditions | A device alarm fired. |
| Global abort | A step would act: every action is a step of the procedure the table names. |
| Required access | `{report_viewer}`; `{state_dir}`; `{ec2_read_role}`. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` |
| Verification | The procedure the table names is open, or the observation is recorded. |
| Escalation | `{escalation_provider}` |
| Entry points | `volume-lost` (page); `read-defect` (ticket). |
| Evidence | The alarm record and the fields read, in `{evidence_store}`. |

An alarm confers no authority. A page never licenses a takeover, a replacement, a retirement or a hold release.

## Decision table

| Alarm | Severity | Means | Read first | Procedure |
| --- | --- | --- | --- | --- |
| `volume-lost` | page | The loop reads an active volume lost: EC2 state `error` on `loss_ticks` (2) consecutive complete observations. A loss alone provisions a replacement while the shard's generation is below the last one a replacement can activate, and none at that generation; a loss beside another impaired or lost volume holds it. The alarm reads a zone count (`zones.volumes.lost`), which counts all three cases, and names no volume. The count takes the active volume of every shard the tick read by that volume's health, whatever state the shard's row reads (`Builder::shard` in `failover/report/status/build.rs`), and the plan reads a retirement request ahead of the receipt and of the volume's health (`assess` in `failover/zone_loop/plan.rs`). So a lost volume whose owner's entry requests retirement counts here while its row reads `RetirementRequested`, and while the row reads so the plan advances no replacement for the shard (`replacements` in the same file). | the shard rows' `state` (`Replacing`, `ReplacementHeld`, `LossUnconfirmed`, `ReplacementExhausted`, or `RetirementRequested` in front of a lost volume); the zone's volumes in state `error` (step G1) | A row that reads `Replacing` or `LossUnconfirmed`: [RB-correlated-hold](RB-correlated-hold.md#a-volume-lost-alone). A row that reads `ReplacementHeld`: [RB-correlated-hold](RB-correlated-hold.md), from its step 1. A row that reads `ReplacementExhausted`, which `replacement-exhausted` pages as well: [RB-correlated-hold](RB-correlated-hold.md#an-exhausted-generation). A row that reads `RetirementRequested`: the lost volume can be its active volume, and no replacement advances while the request stands, so [RB-retirement](RB-retirement.md) serves the request, which its Entry conditions admit by the row's state. Step 1 of [RB-correlated-hold](RB-correlated-hold.md) lists the row with the zone's impaired and lost volumes and reads `replacement#<shard>` behind it: with two or more volumes in that list, or with a receipt that reads `held: true`, that procedure goes on from its step 1 beside the retirement. Behind the `RetirementRequested` row its steps 1 to 3, which write nothing, run as they stand, and [its step 4](RB-correlated-hold.md#step-4-release-the-hold), the release, runs for every held receipt one generation above the shard record once its step 3 found the volume lost: the retirement takes no exit over a held receipt until that release, and where no diagnosis found the volume lost the hold stays and the request goes to that procedure's escalation. With the row's volume alone in the list and no held receipt, step 1's invariant of two volumes does not hold and its Deviation, which speaks of a held replacement, does not apply: record the list, stop that procedure there and follow [RB-retirement](RB-retirement.md) alone. |
| `read-defect` | ticket | A read of the tenure failed its header or chunk check, apart from a first extent's key mismatch. | `entries.read_defects` | Observation; escalate to `{escalation_provider}` with the volume when the count keeps rising. A shard row that reads `VolumeImpaired`: [RB-hold-device](RB-hold-device.md#an-impaired-volume). |

### Step G1: Read the alarm's series

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the series the alarm names.
- **Action:** read the field in the table's "Read first" column
  ([reading the reconciler status](README.md#reading-the-reconciler-status),
  [reading a host report](README.md#reading-a-host-report)). For `volume-lost`, which reads a zone count, list the
  zone's volumes in state `error`:
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name} Name=status,Values=error`
  and their status checks with `describe-volume-status` under the same zone filter; a `Replacing` row's `volume`
  names the created replacement, not the lost volume, and matching a shard record's volume id waits for the
  decoder (`TBD - BLOCKS EXECUTION`). For `read-defect`, the alarm's series names the volume:
  `aws ec2 describe-volume-status --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`.
- **Expected invariant:** the field reads the value the row's condition names.
- **Timeout:** none.
- **Deviation:** the field no longer reads it: the condition ended; record it. For `volume-lost` the four loss
  states alone do not show the end. Where no row reads `Replacing`, `ReplacementHeld`, `LossUnconfirmed` or
  `ReplacementExhausted`, look for a row that reads `RetirementRequested` and for a volume the listing still
  shows in state `error`: that volume can be the row's active volume, and the two reads together do not show
  that it is, since the row prints no volume and matching a shard record's volume id waits for the decoder. So
  with both go to step G2 with that row and record the match as unread: step 3 of the row's procedure,
  RB-retirement, applies its rule for a lost active volume only to a request whose volume the zone's list holds
  in state `error`.
  Read `complete.store` and `complete.volumes` ahead of the listing. A status on which either reads false shows
  no end, whatever the listing shows: keep the page open and read the next status. On a record whose store read
  was incomplete and whose count is not above 0, the row's guard on `zones.flags.store` leaves its series as it
  stood (`failover/report/alarms.json`), so the alarm has not ended. A tick whose `complete.volumes` reads false
  holds no whole volume listing and judges no volume's health (`VolumeMemory::health` in
  `failover/zone_loop/evidence.rs`), so it counts none as lost while the volume stands as it was. With both
  true and no volume in state `error` in the listing, record the condition as ended. With both true, a volume in
  state `error` and no such row, a status does not show the end where a row reads `Unobserved` or
  `VolumeImpaired`: keep the page open and read the next status. A shard whose records the tick did not read
  has a row that reads `Unobserved` (`plan` in `failover/zone_loop/plan.rs`), and the count leaves its active
  volume out (`Builder::shard`), so a lost volume behind that row is not counted. The listings behind a tick
  with no whole listing start the volume's run in `error` again, and the volume reads impaired, and its row
  `VolumeImpaired`, until `loss_ticks` complete listings in a row show it in `error` (`volume_health` in
  `failover/zone_loop/evidence.rs`). Nor does a status show the end while a volume the listing shows in state
  `error` has no status value, where its status checks read `insufficient-data` in the `describe-volume-status`
  reply of this step's Action or that reply leaves the volume out: keep the page open and read the next status.
  The loop reads no health for such a volume (`volume_health`) and starts its run in `error` again (`error_run`
  in the same file). Where it is a shard's active volume, the count takes it as unknown, not as lost
  (`Builder::shard`), and the plan passes a volume with no health as it passes an available one (`assess` in
  `failover/zone_loop/plan.rs`), so the shard's row reads none of the states this step names while the volume
  stands in `error`. When a status value returns, the volume reads impaired again, as behind a tick with no whole
  listing, until the run is whole. On a status that reads none of these, where that reply holds status checks
  other than `insufficient-data` for each volume the listing shows in state `error`, record the condition as
  ended.
  `read-defect` fires on a rise of its count: a count that stands still shows no new defect, and the defects it
  counted stand; go to step G2.
- **Retry or reconcile:** read the next report.
- **Rollback or roll-forward:** none.
- **Evidence:** the field and the EC2 reply.

### Step G2: Open the procedure

- **Effect:** READ-ONLY
- **Precondition:** step G1.
- **Target proof:** the table's row of the alarm.
- **Action:** open the procedure the row names.
- **Expected invariant:** every action is that procedure's.
- **Timeout:** none.
- **Deviation:** the row reads "Observation": record the reading and escalate as it says.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the procedure opened.
