# RB-activation: opening the production gate

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 2 |
| Status | DRAFT |
| Outcome | Every condition of activation that no code enforces is confirmed and recorded before the change that opens the production gate ships, or the gate stays closed. |
| Applies to / excludes | The change that gives `HostGate`, `StandbyGate` and `OperatorRelease` a production constructor, ships an owner process and its supervisor, and lets the reconciler service actuate. Excludes the readiness gates of `verification/readiness/failover.json`, which `scripts/readiness.py` judges. |
| Entry conditions | A change that opens one of the gates is proposed. |
| Global abort | Any step below fails or reads `TBD - BLOCKS EXECUTION`: the gate stays closed. |
| Required access | The proposed change, the fleet's deployment configuration, `{config}` and `{directory_file}` of each zone. |
| Decision authority | `{escalation_owner}` approves; `{approver}` checks each step's evidence. |
| Highest effect and overlays | IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED (step 8, the decision to open the gate) |
| Execution ownership | `{runbook_owner}` executes; `{approver}` checks. |
| Verification | A record of each step's evidence, signed by both persons. |
| Escalation | `{escalation_owner}` |
| Entry points | A proposed gate-opening change. No alarm links this procedure. |
| Evidence | The record of steps 1 to 8, in `{evidence_store}`. |

Each step is a blocking check: the code does not enforce its condition, so the gate opens only once a person has
confirmed it. Steps 1 to 7 are READ-ONLY: they read configuration and code and change nothing.

On this tree no production path reaches an owner process (`HostGate::qualified` is `#[cfg(test)]`,
`host/gate.rs`) or a reconciler write (`StandbyGate::qualified` and `OperatorRelease::diagnosed` are
`#[cfg(test)]`, `failover/reconcile.rs`). Every runbook step that drives a gated reconciler write or an owner
process reads `TBD - BLOCKS EXECUTION` until the change names its command. Steps that control the reconciler unit
or edit its configuration or the directory file run on this tree, under their own target proofs and approvals.

### Step 1: The supervisor backs off and keeps retrying

- **Effect:** READ-ONLY
- **Precondition:** the change ships the owner process's supervisor.
- **Target proof:** the supervisor's restart policy in the change.
- **Action:** confirm that the supervisor reruns an ended owner incarnation after a backoff between incarnations
  and never gives up. A parked or waiting process whose store client withdrew ends `Rerun::Records` so that the
  next incarnation reopens a client from the durable watermark (`host/exit.rs`, #268); a hold that no takeover or
  fresh-host attach ends ends at the caller's rerun (`failover/restart.rs`, DEVICE-FAILURE-HOLD). The supervisor's rate is the only bound on those
  reruns.
- **Expected invariant:** a backoff value is named and is above zero; the policy has no retry limit.
- **Timeout:** none.
- **Deviation:** no backoff, or a retry limit: the gate stays closed.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the policy text and its values.

### Step 2: The gone rule's settle time covers every detach in flight

- **Effect:** READ-ONLY
- **Precondition:** each zone's `{config}`.
- **Target proof:** `detach_settle_us` of each zone and each owner's periods.
- **Action:** the loop refuses a `detach_settle_us` at or below `DETACH_SETTLE_FLOOR_US` (120 s,
  `ZoneConfig::validate` in `failover/zone_loop/config.rs`), which equals the owner's listing hold
  `LISTING_HOLD_US`. Confirm the other half: every owner's periods stay below the listing hold
  (`host::duties::Periods`), and every reconciler that may still have a detach request in flight for the zone is
  counted, since each loop tracks only its own requests in its process memory
  (`failover/zone_loop/actuate.rs`, RECORD-SETTLED; #264, #265).
- **Expected invariant:** one reconciler per zone at a time, or a settle time that covers the requests of every
  reconciler that ran in the zone within it.
- **Timeout:** none.
- **Deviation:** two reconcilers can run in one zone with overlapping lives: the gate stays closed.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the configuration values and the deployment's reconciler count per zone.

### Step 3: A publishing host runs on storage with no sequence arena

- **Effect:** READ-ONLY
- **Precondition:** the change enables checkpoint capture on a host.
- **Target proof:** each such host's storage layout.
- **Action:** confirm that every host that publishes checkpoints runs on a storage with no sequence arena, and
  that its operators accept that such a host caches no object above `EXTENT_PAYLOAD` (253,952 bytes,
  `storage/geometry.rs`): `Duties::capturing` refuses a storage with a sequence arena
  (`CaptureRefusal::SequenceArena`, `host/duties_capture.rs`), and without an arena a FILL of a larger object
  refuses `Layout(MultipleExtents)` at its reservation (`storage/layout.rs`). Pull request blotter pull request 1976 (#270) states
  the limit; a warm installer for multi-extent entries is the required follow-up.
- **Expected invariant:** no capturing tenure on a storage with a sequence arena.
- **Timeout:** none.
- **Deviation:** a workload needs larger objects on a publishing host: the gate stays closed.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the layouts and the acceptance.

### Step 4: The service has a report source

- **Effect:** READ-ONLY
- **Precondition:** the change wires the reconciler service.
- **Target proof:** the service's report source in `crates/kestrike-reconciler/src/run.rs`.
- **Action:** confirm that the service reads host reports. On this tree it installs `NoReports`, which answers
  `Unreachable` for every host (`crates/kestrike-reconciler/src/sources.rs`; #275 ticks with none): every
  active or draining host reads `Unknown`, `complete.reports` stays false, the warm-up hold stays on for a run whose
  every admitted directory listed a host in the zone, and no candidate is ever chosen.
- **Expected invariant:** a report source that answers the zone's hosts.
- **Timeout:** none.
- **Deviation:** the service still runs `NoReports`: the gate stays closed.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the source the change installs.

### Step 5: Operator commands exist for the gated steps

- **Effect:** READ-ONLY
- **Precondition:** the change.
- **Target proof:** each runbook step that reads `TBD - BLOCKS EXECUTION`.
- **Action:** for each such step, confirm that the change names the command, its access and its approvers, and
  that the runbook is revised to name them. Confirm also that an alarm row or a named monitor opens each procedure
  whose Entry points row names a state that only a report entry shows. Five such states exist today. A fresh
  acquisition that parked at `E = 0` with a retirement request reads `entries.flip` false and class `fresh`, so
  neither `retirement-requested` nor `shard-blocked` fires on it ([RB-retirement](RB-retirement.md)). A fresh
  acquisition that refuses with no retirement request and reruns at `E = 0` reads class `fresh`, kind `fresh`,
  outcome `refused` and `next` `stop` or `restart` on each attempt, so neither `shard-blocked` nor
  `recovery-stuck` fires on it
  ([RB-blocker](RB-blocker.md#a-fresh-acquisition-that-refused-with-no-retirement-request)). An owner
  that stalls while its health bit reads true keeps `entries.served` flat on fresh reports, which no alarm row
  watches ([RB-blocker](RB-blocker.md#an-owner-that-stalls-while-its-health-bit-reads-true)); its monitor needs
  the stall window the owner sets. An owner entry that reads `entries.ended` `fault`, which is a refused root area
  or another setup fault, is read by no alarm row, and neither is an entry that reads `entries.metadata`
  `unsupported` outside phase held, which classes `recovering` or `withdrawn`
  ([RB-blocker](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses)).
- **Expected invariant:** no runbook step a paging alarm reaches reads `TBD - BLOCKS EXECUTION` on a path the
  owner wants verified, and every state named above, the stalled owner included, has an alarm row of the catalog
  or a named monitor that opens its procedure. The stall monitor names its window `{stall_window}` with a value.
- **Timeout:** none.
- **Deviation:** a step stays unknown: its runbook cannot read `VERIFIED` for that path. A state named above has
  no alarm row and no named monitor, or the stall monitor names no window: the gate stays closed.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the revised runbooks; for each state named above, the id of its alarm row or the name and
  definition of its monitor, and the stall monitor's window.

### Step 6: Registrant room

- **Effect:** READ-ONLY
- **Precondition:** each zone's `{config}`.
- **Target proof:** `owner.registrant_max` and the most registrations that can stand on one volume.
- **Action:** confirm that `owner.registrant_max` leaves room above the most registrations that can stand on a
  volume at once: the owner, its standbys (`MAX_ATTACHED` live attaches, 3, `failover/records.rs`) and the ended
  pairs an owner past its fencing boundary has not yet dropped. The loop checks only that the pair cap
  `min(registrant_max, MAX_REGISTRANTS)` is at least 3 (`ZoneConfig::validate`); no code checks room above that.
  A takeover's Register has no room check (`failover/takeover.rs`); the Report buffer holds one row above the
  bound, so a takeover that registered into a full table and stopped before its preempt completes on its own
  restart, and a fresh host designated over that table holds with no flip until a registration leaves it
  ([RB-hold-device](RB-hold-device.md#step-f0-tell-a-table-at-the-bound-from-one-above-it)).
- **Expected invariant:** a full registrant table cannot arise from registrations the fleet makes in normal
  operation.
- **Timeout:** none.
- **Deviation:** the bound leaves no room: the gate stays closed.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the bound and the count.

### Step 7: A planned request in transit has a bound

- **Effect:** READ-ONLY
- **Precondition:** the change opens the deploy gate's actuation: it gives `ZoneLoop::open_deploy` a production
  caller and installs a request transport.
- **Target proof:** the request transport the change installs, and the request layout of
  `failover/planned/request.rs`.
- **Action:** confirm one of two things: the production request transport states how long a copy of a planned
  request can stay in transit before its owner takes it or the transport drops it, or a planned request carries an
  absolute expiry that the owner's machine checks at receipt. On this tree neither holds:
  `TBD - BLOCKS EXECUTION`. A request's deadline counts from its receipt on the owner's clock
  (`failover/planned/request.rs`), `RequestSink::deliver` answers only `Delivered` or `Unknown`
  (`failover/zone_loop/sources.rs`), and no production sink exists. The bound is what ends the hold of the
  emergency stop procedure `RB-emergency-stop`, step 4, for an abandoned action that shows no proof: an `Abandon`
  cancels no request, so without the bound that step keeps a zone's deploy dispatch stopped, a rollback included,
  until an escalation decides.
- **Expected invariant:** a stated time after which no copy of an abandoned action's request can start its
  owner's exit.
- **Timeout:** none.
- **Deviation:** neither holds: the gate stays closed.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the transport's stated bound, or the request's expiry field and the check that reads it.

### Step 8: Decide

- **Effect:** IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** steps 1 to 7 hold with evidence.
- **Target proof:** the change's commit.
- **Action:** `{escalation_owner}` decides whether the change ships; `{approver}` signs the record.
- **Expected invariant:** the record names both persons and the commit.
- **Timeout:** none.
- **Deviation:** none.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** a gate opened in production is closed by a later change; ownership writes made in
  between stay.
- **Evidence:** the signed record.
