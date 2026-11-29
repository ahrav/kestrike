# RB-route-device: investigation guide for the device route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 1 |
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
| `volume-lost` | page | The loop reads an active volume lost: EC2 state `error` on `loss_ticks` (2) consecutive complete observations. A loss alone provisions a replacement while the shard's generation is below the last one a replacement can activate, and none at that generation; a loss beside another impaired or lost volume holds it. The alarm reads a zone count (`zones.volumes.lost`), which counts all three cases, and names no volume. | the shard rows' `state` (`Replacing`, `ReplacementHeld`, `LossUnconfirmed`, `ReplacementExhausted`); the zone's volumes in state `error` (step G1) | A row that reads `Replacing` or `LossUnconfirmed`: [RB-correlated-hold](RB-correlated-hold.md#a-volume-lost-alone). A row that reads `ReplacementHeld`: [RB-correlated-hold](RB-correlated-hold.md), from its step 1. A row that reads `ReplacementExhausted`, which `replacement-exhausted` pages as well: [RB-correlated-hold](RB-correlated-hold.md#an-exhausted-generation). |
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
- **Deviation:** the field no longer reads it: the condition ended; record it. `read-defect` fires on a rise of its
  count: a count that stands still shows no new defect, and the defects it counted stand; go to step G2.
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
- **Deviation:** the row reads "Observation": record it and escalate.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the procedure opened.
