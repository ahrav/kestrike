# RB-route-device: investigation guide for the device route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 9 |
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
| `volume-lost` | page | The loop reads an active volume lost: EC2 state `error` on `loss_ticks` (2) consecutive complete observations. For a record of shared reach, a loss alone provisions a replacement while the shard's generation is below the last one a replacement can activate, and none at that generation, and a loss beside another impaired or lost volume holds it; a record of `Instance` or `Attached` reach is retained for every evidence (`loss::decide`), and its row reads no loss state. The alarm reads a zone count (`zones.volumes.lost`), which counts each of these cases, and names no volume. The count takes the active volume of every shard the tick read by that volume's health, whatever state the shard's row reads (`Builder::shard` in `failover/report/status/build.rs`), and the plan reads a retirement request ahead of the receipt and of the volume's health (`assess` in `failover/zone_loop/plan.rs`). So a lost volume whose owner's entry requests retirement counts here while its row reads `RetirementRequested`, and while the row reads so the plan advances no replacement for the shard (`replacements` in the same file). | the shard rows' `state` (`Replacing`, `ReplacementHeld`, `LossUnconfirmed`, `ReplacementExhausted`, or `RetirementRequested` in front of a lost volume); the zone's volumes joined with their status checks, and the id of each one in state `error` (step G1); with a volume in state `error` and the count above 0 or unread, or with the status row missing or `insufficient-data`, whatever the count and the listed state read, for a volume that a record names active or that this page recorded in state `error`, each row that reads `Protected` or `Initial`, which a retained single-reach shard reads, whatever the other rows read (step G1); the count is `zones.volumes.lost`, which only `status.sealed` holds: `status.json` prints no count of volumes by health, and the read of the sealed status is `TBD - BLOCKS EXECUTION` ([reading the reconciler status](README.md#reading-the-reconciler-status)) | A row that reads `Replacing` or `LossUnconfirmed`: [RB-correlated-hold](RB-correlated-hold.md#a-volume-lost-alone). A row that reads `ReplacementHeld`: [RB-correlated-hold](RB-correlated-hold.md), from its step 1. A row that reads `ReplacementExhausted`, which `replacement-exhausted` pages as well: [RB-correlated-hold](RB-correlated-hold.md#an-exhausted-generation). With a volume in state `error`, the count above 0 or unread and a row that reads `Protected` or `Initial`: [RB-correlated-hold](RB-correlated-hold.md#a-volume-lost-alone), whose escalation applies while the volume-to-shard match is unread, behind the procedure of each row in a loss state and of each row that reads `RetirementRequested`, which goes first. With a volume that a record names active, or that this page recorded in state `error`, and whose status row is missing or reads `insufficient-data`, whatever the count and the listed state read: record the status as missing, keep the page open and read the next status (step G1), and where it stays missing open [RB-correlated-hold](RB-correlated-hold.md#a-volume-lost-alone), whose escalation applies. With the count above 0 or unread and the active volume of a record of `Attached` reach that the joined listing does not show, a record that names a completed replacement excepted: keep the page open and open [RB-correlated-hold](RB-correlated-hold.md#a-volume-lost-alone), whose escalation applies, behind the procedure of a row that reads `RetirementRequested` (step G1). With no volume in state `error` recorded by this page: a listing with none shows no end; record that the counted volume was not seen and that the match is unread, keep the page open and open [RB-correlated-hold](RB-correlated-hold.md#a-volume-lost-alone), whose escalation applies (step G1). A row that reads `RetirementRequested`: the lost volume can be its active volume, and no replacement advances while the request stands, so [RB-retirement](RB-retirement.md) serves the request, which its Entry conditions admit by the row's state, and whose step 3 first holds a `foreign-format` request with a root version of `0x8005` or unread, or a newer build's root while a rollback is open, at no exit, whatever the list reads. Step 1 of [RB-correlated-hold](RB-correlated-hold.md) lists the row with the zone's impaired and lost volumes and reads `replacement#<shard>` behind it: for a request that step 3's first decision holds, that procedure's steps 1 and 2 read and record only, release nothing and escalate, and its step 4 leaves the shard's receipt held; for every other request, with two or more volumes in that list, or with a receipt that reads `held: true`, that procedure goes on from its step 1 beside the retirement. With the row's volume alone in the list and no held receipt, step 1's invariant of two volumes does not hold and its Deviation, which speaks of a held replacement, does not apply: record the list, stop that procedure there and follow [RB-retirement](RB-retirement.md) alone, beside the escalation above. |
| `read-defect` | ticket | A read of the tenure failed its header or chunk check, apart from a first extent's key mismatch. | `entries.read_defects` | Observation; escalate to `{escalation_provider}` with the volume when the count keeps rising. A shard row that reads `VolumeImpaired`: [RB-hold-device](RB-hold-device.md#an-impaired-volume). |

### Step G1: Read the alarm's series

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the series the alarm names.
- **Action:** read the field in the table's "Read first" column
  ([reading the reconciler status](README.md#reading-the-reconciler-status),
  [reading a host report](README.md#reading-a-host-report)). For `volume-lost`, which reads a zone count, list the
  zone's volumes with their state:
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}`
  and their status checks with `describe-volume-status` under the same zone filter, join the two listings by
  volume id, and record the id of each volume the joined listing shows in state `error`: the Deviation judges
  each recorded volume by its id on every later listing. A `Replacing` row's `volume`
  names the created replacement, not the lost volume, and matching a shard record's volume id waits for the
  decoder (`TBD - BLOCKS EXECUTION`). For `read-defect`, the alarm's series names the volume:
  `aws ec2 describe-volume-status --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`.
- **Expected invariant:** the field reads the value the row's condition names.
- **Timeout:** none.
- **Deviation:** the field no longer reads it: for `volume-lost`, only the last rule this field gives the alarm
  records the end, behind every case that keeps the page open, and the four loss states alone do not show the
  end. Where no row reads `Replacing`, `ReplacementHeld`, `LossUnconfirmed` or
  `ReplacementExhausted`, look for a row that reads `RetirementRequested` and for a volume the listing still
  shows in state `error`: that volume can be the row's active volume, and the two reads together do not show
  that it is, since the row prints no volume and matching a shard record's volume id waits for the decoder. So
  with both go to step G2 with that row and record the match as unread: step 3 of the row's procedure,
  RB-retirement, applies its rule for a lost active volume only to a request whose volume the zone's list holds
  in state `error`, and holds first a `foreign-format` request whose root version reads `0x8005` or is unread, or a
  newer build's root while a rollback is open.
  Read `complete.store` and `complete.volumes` ahead of the listing. A status on which either reads false shows
  no end, whatever the listing shows: keep the page open and read the next status. On a record whose store read
  was incomplete and whose count is not above 0, the row's guard on `zones.flags.store` leaves its series as it
  stood (`failover/report/alarms.json`), so the alarm has not ended. A tick whose `complete.volumes` reads false
  holds no whole volume listing and judges no volume's health (`VolumeMemory::health` in
  `failover/zone_loop/evidence.rs`), so it counts none as lost while the volume stands as it was. With both
  true, the
  alarm's count above 0 and a volume in state `error`, keep the page open whatever the
  rows read: a shard of `Instance` or `Attached` reach whose active volume is lost is retained, and the
  survey reads its row `Protected` past `E = 0` (`Zone::protected` in `failover/zone_loop/plan.rs`), with a
  blocker only where the owner's side gives one, or `Initial` at `E = 0`, while `zones.volumes.lost` counts that
  volume. Record the volume-to-shard match as unread and take the volume, beside any row that reads `Protected`
  or `Initial`, to
  [a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone), whose escalation applies. Only
  `status.sealed` holds that count: `status.json` prints no count of volumes by health, the alarm record carries none, and the
  read of the sealed status is `TBD - BLOCKS EXECUTION`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)). A count that was not read shows no
  end: keep the page open on it as on a count above 0, record the alarm record and that the count was not read,
  and escalate the same way. With a row that reads `RetirementRequested` beside the volume in state `error`,
  this field's first rule goes ahead of this one: go to step G2 with that row and keep the page open. A row in
  a loss state opens its own procedure the same way. Each such procedure goes first and ends nothing for the
  volume: while the match is unread, record each volume in state `error` as unmatched, keep the page open and
  take it, beside any row that reads `Protected` or `Initial`, to
  [a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone), whose escalation applies.
  With both true, a volume in
  state `error` and no row that reads `RetirementRequested`, a status does not show the end where a row reads
  `Unobserved` or
  `VolumeImpaired`: keep the page open and read the next status. A shard whose records the tick did not read
  has a row that reads `Unobserved` (`plan` in `failover/zone_loop/plan.rs`), and the count leaves its active
  volume out (`Builder::shard`), so a lost volume behind that row is not counted. The listings behind a tick
  with no whole listing start the volume's run in `error` again, and the volume reads impaired, and its row
  `VolumeImpaired`, until `loss_ticks` complete listings in a row show it in `error` (`volume_health` in
  `failover/zone_loop/evidence.rs`). A listing that fails or is cut short shows no volume's
  state and no end: keep the page open and read it again, and where `loss_ticks` (2) further reads fail, keep
  the page open and open [RB-control-plane](RB-control-plane.md). Judge each volume this page recorded in state `error` by its id against the
  zone's listing joined with the status listing, as the loop reads a volume (`volume_health`): state `in-use` or
  `available` with a status check of `ok` reads available, and no other reading shows a recovery. A recorded
  volume, or a volume a shard record names active, whose status check is missing or reads `insufficient-data`
  has no health value on the tick, whatever state the listing shows for it, so the count leaves it out and shows
  no end whatever it reads: record the status as missing, keep the page open and read the next status. Where
  `loss_ticks` (2) further listings in a row still show a recorded volume with no status value, or in a state
  that is neither `error` nor available, as `deleting`, keep the page open and take it to
  [a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone), whose escalation applies. A volume the
  records rule out, as a replaced volume that no record names active, is no cause of this page, and a count
  read as 0 rules out a volume in state `error` whose status reads a value; such a volume goes on to this
  field's last rule. With both true and every recorded volume available or ruled out, the status reads none of
  these, with three exceptions that keep the page open. The first holds
  where the alarm's count reads above 0 or is unread and the joined listing does not show the active
  volume of a record of `Attached` reach, whichever listing first missed it: such a volume has no health value
  and the count leaves it out, and its shard's row reads `RetirementRequested` where its owner requests
  retirement, whose procedure goes first by the rule above, and `Protected` or `Initial` otherwise, so the
  condition is not ended. Record the volume as unlisted and unmatched, keep the page open and take it, second
  where a row's procedure goes first, to
  [a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone), whose escalation applies. A record that
  names a completed replacement as its active volume, which the listing shows, passes, though the volume it
  named before is deleted. The second holds while the decoder, which reads the volume a record names active, is
  blocked (`TBD - BLOCKS EXECUTION`): a recorded volume that the listing no longer shows is read as unmatched
  and keeps the page open the same way. The third holds for a page that recorded no volume in state `error`: a
  listing with none shows no end. Record that the counted volume was not seen and that the match is unread,
  keep the page open and take it to
  [a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone), whose escalation applies.
  On a status that reads none of these, record the condition as ended.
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
