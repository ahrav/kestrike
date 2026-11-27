# RB-correlated-hold: release of a correlated-impairment hold

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 1 |
| Status | DRAFT |
| Outcome | After diagnosis of the zone, either the held replacement is released once and goes on to start the shard cold on a new volume, or the hold stays and no later create, spare naming or flip advances it. A receipt held at `Issued` or `Created` can already have a volume under its token; that volume stays recorded by the receipt and is no orphan. |
| Applies to / excludes | A replacement receipt held by CORRELATED-HOLD: a volume lost beside another impaired or lost volume of the zone. Excludes a loss observed alone, which provisions without an operator, and an exhausted generation (the recovery route's `replacement-exhausted`). |
| Entry conditions | Alarm `replacement-held`, or a shard row whose state reads `ReplacementHeld` or blocker `CorrelatedHold`. |
| Global abort | The zone diagnosis is incomplete, the requester is the approver, the receipt names another replacement than the one diagnosed, or the volume's contents matter to a rehearsal. |
| Required access | `{state_dir}`; `{store_read_role}`; `{ec2_read_role}`. The release command's access: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}` requests; `{approver}`, a different person, approves the release. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED |
| Execution ownership | `{oncall}` executes; `{approver}` observes the release step. |
| Verification | A release: the receipt reads `held: false, released: true`, and the shard row moves from `ReplacementHeld` to `Replacing`. A release whose replacement stays at `Issued` past `{replacement_wait}` (step 5's deviation): the receipt reads `released: true`, the row reads `Replacing`, and the escalation is acknowledged. A hold that stays, by the diagnosis, at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, with no release write issued: the receipt reads as before, `held: true`, the shard row still reads `ReplacementHeld`, and the diagnosis and the escalation are recorded. A release write whose outcome stays unknown (step 4's deviation) verifies as neither: the escalation is acknowledged with the receipt versions read. A stop with no receipt or an unheld one (step 2's deviation): the read that shows it, the shard row as before, and the recorded stop. |
| Escalation | `{escalation_provider}` for the zone's volumes; `{escalation_owner}` for the release. |
| Entry points | `replacement-held` (page); blocker `CorrelatedHold`. |
| Evidence | Each volume's EC2 status, the receipt before and after, both persons' names, in `{evidence_store}`. |

Why the release is IRREVERSIBLE: a released receipt stays unheld for every later attempt of its replacement
(`failover/loss.rs`, CORRELATED-HOLD), and the replacement's owner activates by the fresh path at `E = 0`, a cold
start on a new volume. Nothing returns the shard to its retained volume after that.

## What the code does

`loss::decide` provisions only for an active volume EC2 reports lost while no other volume of the zone is impaired
or lost (LOSS-NEEDS-EVIDENCE). A loss beside another impaired or lost volume returns `Decision::Hold`;
`Reconciler::replacement` latches the receipt held, and every create step that reads a held receipt refuses
before its provider call until `Reconciler::release_hold`, the operator's write after diagnosis
(`failover/loss.rs`, `failover/reconcile.rs`). `add_spare` and `flip` refuse while the receipt holds the volume.

A displaced volume that a crash left recorded active and named by no shard counts beside every later loss of the
zone while it lists impaired or lost: clear it first with [RB-volume-unnamed](RB-volume-unnamed.md).

### Step 1: List the zone's impaired and lost volumes

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the zone of the alarm's status part, `{zone_name}`.
- **Action:** read `status.json` ([reading the reconciler status](README.md#reading-the-reconciler-status)):
  each shard row whose state is `VolumeImpaired`, `LossUnconfirmed`, `Replacing`, `ReplacementHeld` or
  `ReplacementExhausted`, and `unnamed_volumes`. List the zone's volumes with their state and their status checks:
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}`
  and
  `aws ec2 describe-volume-status --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}`.
  Join the two listings by volume id and classify each volume as `volume_health` does
  (`failover/zone_loop/evidence.rs`). Status checks `insufficient-data`, or a volume the status listing leaves out,
  read no value whatever the state, and end an `error` run. Among the volumes with a value, state `error`,
  `creating`, `deleting` or `deleted`, or status checks `warning` or `impaired`, read impaired, and state `error`
  on `loss_ticks` complete observations with a value in a row reads lost. Keep the volumes the
  shard records name, and the stranded candidates `unnamed_volumes` counts ([RB-volume-unnamed](RB-volume-unnamed.md)).
  Step 3 takes this joined set as its target proof.
- **Expected invariant:** at least two volumes read impaired or lost.
- **Timeout:** none.
- **Deviation:** a volume of the set reads no value: its health is unknown. The loop counts it neither impaired nor
  lost, and reads the loss judgements of the tick's other shards incomplete; do not count it, and read a later tick
  before any further step. `unnamed_volumes` reads null: the tick's count is incomplete; read a later tick before
  any further step. Only the held volume reads impaired or lost and `unnamed_volumes` reads 0: read the receipt
  (step 2) before any further step; a hold with one loss comes from an earlier tick's count, and a latched hold
  stays after its neighbor recovers.
- **Retry or reconcile:** read again on later ticks.
- **Rollback or roll-forward:** none.
- **Evidence:** the list.

### Step 2: Read the held receipt

- **Effect:** READ-ONLY
- **Precondition:** step 1.
- **Target proof:** the item `replacement#<shard>` of the held shard.
- **Action:** read and decode the receipt ([reading a store record](README.md#reading-a-store-record)): its
  `request` (namespace, shard, generation), `attempt`, `phase`, `held` and `released`.
- **Expected invariant:** `held: true`, `released: false`, and the request's generation is one above the shard
  record's.
- **Timeout:** none.
- **Deviation:** `held: false`: nothing to release; stop. No item: no receipt exists (on this tree no production
  path writes one, since the loop's actuation is behind `StandbyGate`); stop.
- **Retry or reconcile:** reread right before step 4.
- **Rollback or roll-forward:** none.
- **Evidence:** the receipt and its version.

### Step 3: Diagnose the zone

- **Effect:** READ-ONLY
- **Precondition:** steps 1 and 2.
- **Target proof:** the volume ids of step 1.
- **Action:** open a case with `{escalation_provider}` naming every impaired or lost volume. Decide with
  `{approver}` whether the held volume is lost on its own evidence, apart from the zone event.
- **Expected invariant:** no state changes.
- **Timeout:** `{diagnosis_wait}`.
- **Deviation:** the provider reports a zone event that can return the volumes: keep the hold and stop.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the case id and the diagnosis.

### Step 4: Release the hold

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step 3 concluded the volume is lost; `{approver}` is not the requester.
- **Target proof:** read now, right before this attempt and before every retry of it: the receipt names the request
  of step 2 (namespace, shard, generation) and still reads `held: true`; the shard record is one generation below
  the request; step 1's reads repeated now still show the held volume lost; and both persons confirm that step 3's
  diagnosis still applies to the same namespace, shard, active volume and request. If any read moved, is
  incomplete, or the diagnosis changed, keep the hold and return to step 3.
- **Action:** `TBD - BLOCKS EXECUTION`. The release is `Reconciler::release_hold(&OperatorRelease, request)`
  (`failover/reconcile.rs`); `OperatorRelease` has a test-only constructor and no production command reaches the
  step. The change that opens the production gate adds the command ([RB-activation](RB-activation.md)).
- **Expected invariant:** the write is one exact-version replace of the receipt. A request naming another
  replacement is refused `ReconcileError::Stale` and changes nothing; a receipt that is not held returns unchanged.
- **Timeout:** one store request.
- **Deviation:** `Stale`: reread the receipt and return to step 2. A store error: the outcome can be unknown, and
  an unknown write may still commit after a later read (SERIAL-ISSUE in `storage/store/client.rs`). Reread:
  `released: true` shows the commit. `held: true` shows only that no commit has shown yet: the release stays
  unknown, and that read verifies neither outcome. From the first issue of the write, treat the release as given.
  A release still unknown when the operator must leave it ends at an escalation to `{escalation_owner}` with the
  receipt versions read, never as a hold that stays.
- **Retry or reconcile:** read the receipt first; never repeat a committed release. A receipt that still reads
  held takes the full target proof again before a retry.
- **Rollback or roll-forward:** none. A released receipt stays unheld for later attempts.
- **Evidence:** both persons, the receipt versions before and after.

### Step 5: Watch the replacement

- **Effect:** READ-ONLY
- **Precondition:** step 4 committed.
- **Target proof:** the shard row.
- **Action:** read the shard row on later ticks: `Replacing` with its `phase` (`Open`, `Issued`, `Created`).
- **Expected invariant:** the loop starts no new replacement while `replacements_inflight_max` (default 1) are in
  flight; a released replacement already in flight can raise the count above it.
- **Timeout:** `{replacement_wait}`.
- **Deviation:** the row stays `ReplacementHeld`: reread the receipt. `held: true` means step 4 has not committed
  yet and may still commit; follow step 4's reconcile rule. `held: false` means the document predates the release;
  read the next one. A released receipt is never latched again. The row reads `Replacing` and stays at `Issued`
  past `{replacement_wait}`: its creates keep failing or returning an unknown outcome, and a token EC2 dropped
  shows as two volumes under one token value (the orphan cleanup procedure `RB-orphan-cleanup`). With one volume
  or none under the token, no step of this procedure repeats a create: escalate to `{escalation_provider}` with
  the create errors of the reconciler's journal and to `{escalation_owner}` with the rows, and stop; the receipt
  stays released.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the rows.

## Guardrail rehearsal

On a disposable shard only: a release request that names another replacement is refused (`ReconcileError::Stale`),
and a second approval by the requester is refused by this runbook. Evidence shows no receipt changed. Never
rehearse the release on a volume whose contents matter.
