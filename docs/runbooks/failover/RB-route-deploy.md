# RB-route-deploy: investigation guide for the deploy route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 3 |
| Status | DRAFT |
| Outcome | The operator knows what the deploy alarm means and has opened the procedure its row names, or has recorded an observation. |
| Applies to / excludes | Every alarm row whose `route` is `deploy`. |
| Entry conditions | A deploy alarm fired. |
| Global abort | A step would act: every action is a step of the procedure the table names. |
| Required access | `{report_viewer}`; `{state_dir}`; `{store_read_role}` for the shard record that the `exit-stuck` row reads. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` |
| Verification | The procedure the table names is open, or the observation is recorded. |
| Escalation | `{escalation_owner}`; `{escalation_security}` for a refused schema that no host on another release explains. |
| Entry points | `wave-halted` (page); `handoff-due`, `exit-restarting`, `exit-stuck`, `report-schema` (ticket). |
| Evidence | The alarm record and the fields read, in `{evidence_store}`. |

An alarm confers no authority. A page never licenses a takeover, a replacement, a retirement or a hold release.

## Decision table

| Alarm | Severity | Means | Read first | Procedure |
| --- | --- | --- | --- | --- |
| `wave-halted` | page | The zone's deploy gate latched a halt, whatever its reason; `zones.gate.reason` names it, `progress-unverified` for an unreleased action past the progress bound that the gate has not read resumed in place. | `zones.gate.state`, `zones.gate.reason` | [RB-wave](RB-wave.md#step-5-a-halted-wave) |
| `handoff-due` | ticket | The owner's tenure stands at a bound that asks for a planned same-host restart: a due handoff, a capture start with no free checkpoint slot, a stage refused for placement, or a due publication. | `entries.roll_due`, `entries.roll_active`, then the `state` of the shard's row in `status.json` ([reading the reconciler status](README.md#reading-the-reconciler-status)). The roll's check reads the standby of the shard record, which neither the report nor the status prints; the row's state stands in for it: `Protected` reads only for a record that names a standby with a live attach of the active volume whose pair is enrolled | Observation. The owner starts an eligible bound roll itself once its local checks hold, which need a named standby; the deploy gate does not run the roll and refuses its standby's restart with `roll` ([RB-wave](RB-wave.md#step-4-a-held-wave)). A row that reads `Enrolling`, `NoCandidate`, `Closed`, `StandbyUnknown` or `OwnerUnknown` has a standby need or an unknown one: the standby-capacity guide [RB-route-standby-capacity](RB-route-standby-capacity.md) reads it by that state and its blocker. |
| `exit-restarting` | ticket | A planned exit ended in its one same-host restart, and the label names the request that ended so (`Planned::withdrawn` in `failover/planned/machine.rs`). `restarting-planned` ends a requested same-host restart, which the deploy gate sends for a wave's action, and never a handoff. `restarting-transfer-refused` and `restarting-transfer-unknown` end a handoff's transfer: its write was refused or never issued, or its outcome is unknown. `restarting-deadline`, `-refused-target` and `-refused-volume` are contract labels no production code on this tree sets; escalate to `{escalation_owner}` on one. | `entries.exit.status`, then `entries.exit.operation`, the id of the request the status belongs to | `restarting-planned`: [RB-wave](RB-wave.md#step-3-watch-the-wave), which watches the restart of the action whose id `entries.exit.operation` reads. `restarting-transfer-refused`: [RB-handoff](RB-handoff.md#step-3-watch-the-exit). `restarting-transfer-unknown`: [RB-unknown-write](RB-unknown-write.md), then [RB-handoff](RB-handoff.md#step-3-watch-the-exit). |
| `exit-stuck` | ticket | A planned exit withdrew and waits for a successor record or a restart for 90 reports. | `entries.exit.status` (`withdrawn`, `waiting`), then the shard record ([reading a store record](README.md#reading-a-store-record)), whose decoder is `TBD - BLOCKS EXECUTION`: until it exists, read instead whether a fresh report, this host's own included, holds an entry of the shard that reads `entries.serving` `serving` at a later `entries.tenure` | [RB-handoff](RB-handoff.md#step-3-watch-the-exit); escalate to `{escalation_owner}` when the record still names the withdrawn tenure, or when no entry reads a later one. |
| `report-schema` | ticket | The loop refused report bytes whose schema field differs from this build's. The reader checks the schema before it reads the writer or verifies the tag (`authenticated` in `failover/report.rs`), so the count shows neither which host produced the bytes nor that a host's key sealed them: a build in the zone that writes another report schema reads this way, and so do altered bytes and a sender without the host's key. | `zones.events.refused.schema`, then `zones.gate.state` | Observation during a wave that changes the report schema. Outside one, name the producer before any procedure: the host whose bytes were refused reads `TBD - BLOCKS EXECUTION` (the sealed status carries only the count). A host on a release outside the format set: [RB-rollback](RB-rollback.md). No such host: treat the bytes as altered or foreign input and escalate to `{escalation_security}`, as [RB-control-plane](RB-control-plane.md#a-report-the-reconciler-refused) does for a refused tag. |

### Step G1: Read the alarm's series

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the series the alarm names.
- **Action:** read the field in the table's "Read first" column
  ([reading the reconciler status](README.md#reading-the-reconciler-status),
  [reading a host report](README.md#reading-a-host-report)).
- **Expected invariant:** the field reads the value the row's condition names.
- **Timeout:** none.
- **Deviation:** the field no longer reads it: the condition ended; record it. `report-schema` fires on a rise of its
  count, and the loop counts a run of equal refused reports once: a count that stands still shows no new refused
  report, not that the refusals ended; go to step G2.
- **Retry or reconcile:** read the next report.
- **Rollback or roll-forward:** none.
- **Evidence:** the field and the record's sequence.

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

The reconciler service of this tree never opens the deploy phase, so `zones.gate.state` reads `absent` (`gate` reads `null` in `status.json`) and
`wave-halted` cannot fire there.
