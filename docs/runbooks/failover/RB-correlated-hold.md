# RB-correlated-hold: release of a correlated-impairment hold

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 4 |
| Status | DRAFT |
| Outcome | After diagnosis of the zone, either the held replacement is released once and goes on to start the shard cold on a new volume, or the hold stays and no later create, spare naming or flip advances it. A receipt held at `Issued` or `Created` can already have a volume under its token; that volume stays recorded by the receipt and is no orphan. For a volume lost alone, the operator watches the replacement the loop provisions and acts on nothing; a replacement that has not completed within `{replacement_wait}` is escalated. For an exhausted generation, the operator confirms the record's generation and escalates; nothing is provisioned. |
| Applies to / excludes | A replacement receipt held by CORRELATED-HOLD: a volume lost beside another impaired or lost volume of the zone. Its last two sections cover a loss observed alone, which provisions without an operator, and an exhausted generation. |
| Entry conditions | One of the entry points below. |
| Global abort | On the release path, before and at step 4: the zone diagnosis is incomplete, the requester is the approver, or the receipt names another replacement than the one diagnosed. At any step: the volume's contents matter to a rehearsal. The read-only steps of a volume lost alone (step A1) and of an exhausted generation (step X1) run with the zone diagnosis incomplete. |
| Required access | `{state_dir}`; `{store_read_role}`; `{ec2_read_role}`. The release command's access: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}` requests; `{approver}`, a different person, approves the release. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED; the effect of step X2 reads `TBD - BLOCKS EXECUTION` |
| Execution ownership | `{oncall}` executes; `{approver}` observes the release step. |
| Verification | A release: the receipt reads `held: false, released: true`, and the shard row moves from `ReplacementHeld` to `Replacing`. A release whose replacement stays at `Open`, `Issued` or `Created` past `{replacement_wait}` (step 5's deviation): the receipt reads `released: true`, the row reads `Replacing`, and the escalation is acknowledged. A hold that stays, by the diagnosis, at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, with no release write issued: the receipt reads as before, `held: true`, the shard row still reads `ReplacementHeld`, and the diagnosis and the escalation are recorded. A release write whose outcome stays unknown (step 4's deviation) verifies as neither: the escalation is acknowledged with the receipt versions read. A stop with no receipt or an unheld one (step 2's deviation): the read that shows it, the shard row as before, and the recorded stop. A volume lost alone: the shard row leaves `Replacing` and reads `Initial`, the state of a record at `E = 0` on the new volume; or the row reads `ReplacementHeld`, which opens step 1; or the row stays `Replacing`, a confirmed loss with no replacement, or `LossUnconfirmed`, unresolved evidence, past `{replacement_wait}` and step A1's escalation is acknowledged with which of the two it read. An exhausted generation: the shard row reads `ReplacementExhausted`, nothing is provisioned and the escalation is recorded, with the generation confirmed or marked not confirmed. |
| Escalation | `{escalation_provider}` for the zone's volumes; `{escalation_owner}` for the release, for an exhausted generation and for a lone loss whose replacement does not complete. |
| Entry points | `replacement-held` (page); blocker `CorrelatedHold`; `replacement-exhausted` and `volume-lost` (page, through the recovery and device guides). |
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
A shard whose record states single reach (`Reach::Instance` or `Reach::Attached`) is retained by the decision for
every evidence, given no standby need, and refused by the flip and by `Reconciler::replacement` with
`SingleReach`, so the loop writes no receipt and latches no hold for it; a receipt stored beside it drives no
step. The loop leaves the active device of a `Reach::Instance`
shard out of the zone's evidence, so its absence from the provider's volume listing leaves every other shard's
judgement complete. The active volume of a `Reach::Attached` shard counts like any other volume of the zone: while
it lists impaired or lost, a loss beside it holds, and while the listing omits it, no other shard's loss confirms.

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
  any further step. Only the held volume reads impaired or lost, or no volume of the set does, and
  `unnamed_volumes` reads 0: a latched hold stays after its volumes recover, so go on to the receipt (step 2) and
  the diagnosis (step 3) before any further step; a hold with one loss or none comes from an earlier tick's count.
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
- **Deviation:** the provider reports a zone event that can return the volumes: keep the hold and stop. The held
  volume is not lost on its own evidence, as when it reads available again: keep the hold, record the diagnosis,
  escalate to `{escalation_owner}` with the receipt and the volume's state, and stop; a latched receipt stays held
  until a release, and this procedure releases only a volume step 3 found lost.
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
- **Deviation:** first, for a row that stays `Replacing` past `{replacement_wait}` in any phase, read
  `holds.operator`, `holds.zone_host` and `holds.warm_up` in `status.json`: while the operator hold or the zone
  host hold reads true the loop advances no replacement in any phase, `Open`, `Issued` and `Created` alike,
  except the latch of a receipt whose hold is due (`fn replacements` in `failover/zone_loop/plan.rs`), and while
  the warm-up hold reads true the plan takes no step at all (`plan`, same file). Record the stall as hold-driven
  and escalate to `{escalation_owner}` with the hold: the operator hold ends by [RB-zone-hold](RB-zone-hold.md),
  the zone host hold by the hosts that read lost or unknown (the standby-capacity guide's `fresh-held-zone-host`
  row), and the warm-up hold by the source its row names (the control-plane guide's `warm-up-unended` row,
  [RB-route-control-plane](RB-route-control-plane.md)). Read the cases below only while all three read false. The row stays `ReplacementHeld`: reread the receipt. `held: true` means step 4 has not committed
  yet and may still commit; follow step 4's reconcile rule. `held: false` means the document predates the release;
  read the next one. A released receipt is never latched again. The row reads `Replacing` and stays at `Open` or
  `Issued` past `{replacement_wait}`. At `Open` the released receipt waits for a free in-flight unit
  (`replacements_inflight_max`) and does not advance under the operator hold or the zone host hold. At `Issued`
  its creates keep failing or returning an unknown outcome, and a token EC2 dropped shows as two volumes under one
  token value (the orphan cleanup procedure [RB-orphan-cleanup](RB-orphan-cleanup.md)). With one volume or none
  under the token, and for a row at `Open`, no step of this procedure repeats a create: escalate to
  `{escalation_provider}` with the create errors of the reconciler's journal and to `{escalation_owner}` with the
  rows, and stop; the receipt stays released. The row stays at `Created` past `{replacement_wait}`: the volume
  exists, and the row's `volume` names it; its attach, its naming as the shard's spare or the flip has not
  completed, for example while no host qualifies to attach it (`replacement_host` in `failover/zone_loop/plan.rs`).
  Read the volume's state and attachments
  (`aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`) and escalate
  to `{escalation_owner}` with the row and the reply; the receipt stays released.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the rows.

## Guardrail rehearsal

On a disposable shard only: a release request that names another replacement is refused (`ReconcileError::Stale`),
and a second approval by the requester is refused by this runbook. Evidence shows no receipt changed. Never
rehearse the release on a volume whose contents matter.

## A volume lost alone

`volume-lost` (page, from the device guide): the loop reads an active volume lost, EC2 state `error` on
`loss_ticks` (2) complete observations in a row (`failover/zone_loop/evidence.rs`). With no other impaired or lost
volume in the zone, `loss::decide` provisions a replacement without an operator (LOSS-NEEDS-EVIDENCE); beside
another, it holds, and this runbook's step 1 applies. At the last generation a replacement can activate it
provisions none: the row reads `ReplacementExhausted`, the alarm still counts the volume, and
[an exhausted generation](#an-exhausted-generation) applies in place of step A1.

### Step A1: Watch the replacement

- **Effect:** READ-ONLY
- **Precondition:** a shard row reads `Replacing`, `LossUnconfirmed` or `ReplacementHeld`.
- **Target proof:** the shard, named by its row. The id of the volume it lost is in the shard record, and the
  command that decodes a record reads `TBD - BLOCKS EXECUTION`
  ([reading a store record](README.md#reading-a-store-record)); a `Replacing` row's `volume` names the
  replacement. So the zone's volumes in state `error`, listed in step 1, are read as a set: one such row and one
  such volume make the pair plain, and with several the step does not say which volume each shard lost. The step
  acts on no volume, so it needs the shard alone.
- **Action:** read the shard row on later ticks: `LossUnconfirmed` until the loss is confirmed, then `Replacing`
  with its `phase`, or `ReplacementHeld` (go to step 1).
- **Expected invariant:** one replacement per shard, from a receipt that records each attempt's token before its
  create call; the new owner starts cold at `E = 0` on the new volume.
- **Timeout:** `{replacement_wait}`.
- **Deviation:** `Replacing` in any phase for many ticks or past the timeout: first read `holds.operator`,
  `holds.zone_host` and `holds.warm_up`, and while one of them reads true treat the stall as hold-driven as step
  5's Deviation does; read the cases below only while all three read false. `Replacing` with `phase` `Issued` for
  many ticks: its creates keep failing or returning an unknown outcome; a token EC2 dropped shows as two volumes under one token value ([RB-orphan-cleanup](RB-orphan-cleanup.md)).
  `Replacing` at `Open` or `Issued` past the timeout: the loss is confirmed, the replacement has not completed and the
  shard has no volume to serve from. `Replacing` at `Created` past the timeout: the volume exists, and its attach, its
  naming as the spare or the flip has not completed; read it as step 5's Deviation does and escalate to
  `{escalation_owner}` with the row and the reply. `LossUnconfirmed` past the timeout: the evidence is unresolved. The
  volume already reads `error` on `loss_ticks` observations; what a lone loss still lacks is a complete view of the
  zone, a run of `loss_ticks` complete views of the shard, or a zone with no unread shard, since `assess` in
  `failover/zone_loop/plan.rs` decides a lone loss only while no shard of the zone reads `Unobserved` (read that row's
  `source` as the `shard-silent` row of the telemetry guide does); a loss beside another impaired or lost volume waits
  for its confirmation. The row fences nothing, and the owner may still serve from the recorded active volume. For a
  confirmed loss with no replacement and for unresolved evidence, escalate to `{escalation_provider}` with the zone's
  volumes and to `{escalation_owner}` with the rows, and record which of the two the row read. A row stays at `Open` while the replacements in flight stand at their bound
  (`replacements_inflight_max`), and on this tree no production path issues a create, so every confirmed lone loss
  ends at this escalation. `ReplacementExhausted`: go to [an exhausted generation](#an-exhausted-generation).
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the rows.

## An exhausted generation

`replacement-exhausted` (page, from the recovery guide): an active volume is lost at the last generation a
replacement can activate (`ShardState::ReplacementExhausted`, `Decision::Hold(None)` in `failover/loss.rs`). No
replacement can follow, and `ReconcileError::Exhausted` asks an operator to diagnose the shard.

### Step X1: Confirm the generation

- **Effect:** READ-ONLY
- **Precondition:** a shard row reads `ReplacementExhausted`.
- **Target proof:** the shard record's generation `g` ([reading a store record](README.md#reading-a-store-record)).
- **Action:** read the record and compare `g` with `2^32 - 2`, the last generation a replacement can activate
  (`decide` in `failover/loss.rs` names a replacement at `g + 1` only below `2^32 - 1`). Take the generation from
  the record: the row's `target` in `status.json` is the census slot's and reads `null` for a shard with no slot,
  which an exhausted shard can be. The command that decodes the record reads `TBD - BLOCKS EXECUTION`, and the
  zone's gauge of the highest generation (`zones.budgets.generation`) lives only in the sealed status, whose
  reader is blocked as well. Until one of the two exists this step confirms nothing beyond the row: record the
  row and the item's `ver`, mark the generation not confirmed, and go to step X2's escalation.
- **Expected invariant:** the record's `g` is `2^32 - 2` or above; the volume stays recorded active; nothing is
  provisioned.
- **Timeout:** none.
- **Deviation:** the record's `g` is below `2^32 - 2`: the row and the record disagree. Read the next status; if
  the row still reads `ReplacementExhausted`, escalate to `{escalation_owner}` with the record and the row.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the record.

### Step X2: Exit of an exhausted shard

- **Effect:** `TBD - BLOCKS EXECUTION`
- **Precondition:** step X1, with the generation confirmed or marked not confirmed.
- **Target proof:** the shard and its generation.
- **Action:** `TBD - BLOCKS EXECUTION`: no code or owner ruling names an exit for a shard at its last generation.
  Escalate to `{escalation_owner}`.
- **Expected invariant:** nothing is provisioned.
- **Timeout:** none.
- **Deviation:** none.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the escalation record.
