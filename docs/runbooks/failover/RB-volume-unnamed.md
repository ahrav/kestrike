# RB-volume-unnamed: a displaced volume stranded by a crash

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 3 |
| Status | DRAFT |
| Outcome | The stranded volume reads retired, the receipt its count latched is released, and the zone's later losses are judged on their own evidence again; or the procedure ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, with the volume recorded as it is. |
| Applies to / excludes | A volume whose record is short of retired, which EC2 lists impaired or lost, and which no shard record names active or spare and no pending replacement receipt names created (a receipt is pending while its request's generation is above its shard record's): the displaced volume of a flip that committed and whose retirement did not finish. Excludes an orphan that no volume record holds (the orphan cleanup procedure [RB-orphan-cleanup](RB-orphan-cleanup.md)). |
| Entry conditions | Alarm `volume-unnamed`, or `unnamed_volumes` above 0 in `status.json`. |
| Global abort | A shard record names the volume active or spare, or a replacement receipt whose request's generation is above its shard record's names it created; or, before step 3 has started for this volume, its record already reads retired. A retired record after step 3 began is the partial result that step 3's retry settles, with the same shard and volume. |
| Required access | `{state_dir}`; `{store_read_role}`; `{ec2_read_role}`. The retire and release commands' access: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}` requests both acts; `{approver}` approves each. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED (steps 3 and 4) |
| Execution ownership | `{oncall}` executes; `{approver}` observes steps 3 and 4. |
| Verification | The volume step 3 retired reads retired and has left the unnamed set: `unnamed_volumes` fell by one on a complete tick. Once every candidate of step 1 has gone through steps 2 to 4, a repeated step 1 on a complete tick lists no candidate; the count can stay above 0 for a volume step 1 dropped, such as the active volume of a shard the directory file omits. No shard of the zone reads `ReplacementHeld` on a retired volume's account. A path that ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, step 2's stop for a volume no record maps to its shard included: the volume record reads as before, short of retired, the count still includes the volume, and the escalation is acknowledged. |
| Escalation | `{escalation_owner}` |
| Entry points | `volume-unnamed` (ticket). |
| Evidence | The volume id, its record before and after, the receipt before and after, in `{evidence_store}`. |

## What the code does

The loop retires each displaced volume right after the flip it committed, keeps the volume in its process memory,
and repeats a failed retirement at the end of each later actuation (RETIRE-DISPLACED in
`failover/zone_loop/replace.rs`). A restarted loop starts with empty memory, so a displaced volume whose
retirement the earlier process did not finish stays recorded active and named by no shard. While it lists impaired
or lost it counts beside every loss of the zone (CORRELATED-HOLD): from the next loss in the zone, that loss reads
`ReplacementHeld` with the blocker `CorrelatedHold`. A receipt of an earlier replacement can still record such a
volume as created. The loop names a receipt's created volume only while the receipt's generation is above the shard
record's, so the volume counts as unnamed, and that receipt refuses the start of a later replacement of its shard
until the volume reads retired (SUPERSEDED-RECEIPT in `failover/zone_loop/replace.rs`).
`zones.unnamed_volumes` counts such volumes on a complete tick
and reads null when the tick's store reads or volume listing were incomplete (`zone_loop/observe.rs`). A stranded volume that lists healthy is not counted.

On this tree the loop retires only the displaced volumes in its own memory, through `ZoneLoop::actuate`, which no
production command calls, so the operator retires a stranded volume by the steps below (`Reconciler::retire`).

### Step 1: Find the stranded volume

- **Effect:** READ-ONLY
- **Precondition:** `unnamed_volumes` above 0.
- **Target proof:** the zone `{zone_name}`.
- **Action:** list the zone's cache volumes that read impaired or lost:
  `aws ec2 describe-volume-status --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}` and
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}`
  (a shard's first volume can carry no `kestrike:layout` tag, so the listing is not filtered by tag).
  Read each shard record and replacement receipt of the zone's shards once for this pass
  ([reading a store record](README.md#reading-a-store-record)), and collect the named set as the loop does
  (`fn created` in `zone_loop/observe.rs`): the volume ids the shard records name active or spare, and the created
  volume of each receipt whose request's generation is above its shard record's. Drop the listed candidates in
  that set, then read the volume record (`volume#<volume id>`) of each remaining candidate. An incomplete read, an
  undecodable record or an omitted shard proves no volume unnamed.
- **Expected invariant:** exactly as many candidates as `unnamed_volumes`, each with a record short of retired,
  named active or spare by no shard record and created by no receipt of a later generation than its shard record.
- **Timeout:** none.
- **Deviation:** a candidate is in the named set: it is not stranded; drop it. A receipt at or below its shard
  record's generation still records a candidate as created, and the shard record names it in no role: the
  candidate is stranded and stays in the list (SUPERSEDED-RECEIPT). A candidate is the active volume of
  a shard the directory file omits: it is not stranded; the tick reads only the directory's shards, so the count
  includes it until the directory lists that shard.
- **Retry or reconcile:** read again on a later tick if the count changed.
- **Rollback or roll-forward:** none.
- **Evidence:** the candidates and the records read.

### Step 2: Find the shard it was displaced from

- **Effect:** READ-ONLY
- **Precondition:** step 1 named one or more candidates. Steps 2 to 4 take one candidate at a time, each under
  its own approvals; repeat them for every candidate of step 1.
- **Target proof:** the shard number, and a shard record of that shard that names another active volume: at a
  later generation than the one the stranded volume was active at, or, for a volume a superseded receipt created,
  at or above the generation its token names (SUPERSEDED-RECEIPT; `fn created` in `zone_loop/observe.rs` names a
  receipt's volume only while the receipt's generation is above the shard record's).
- **Action:** a volume that a replacement created carries the tag `kestrike:create-token`
  (`TOKEN_TAG`, `crates/kestrike-aws/src/ec2/actions.rs`), whose value is the receipt's token: the namespace,
  then the shard, the generation and the attempt, each in hexadecimal and joined by `-` (`Receipt::token` in
  `failover/loss.rs`). The token's namespace must equal the namespace the store's shard record carries; a token of
  another namespace, or one that does not parse, names no shard of this store: stop for that volume and escalate
  to `{escalation_owner}` with the tag value and the volume record. Read the shard from it, converted to decimal,
  then read that shard record. A volume without the tag (a shard's first volume): no record maps it to its shard;
  finding the shard reads `TBD - BLOCKS EXECUTION`, so stop for that volume and escalate the same way.
- **Expected invariant:** the shard record does not name the stranded volume active or spare.
- **Timeout:** none.
- **Deviation:** the shard record names it: the global abort holds; stop.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the tag value and the shard record.

### Step 3: Retire the stranded volume

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** steps 1 and 2 hold on a fresh read; `{approver}` checked them.
- **Target proof:** the shard number of step 2 and the volume id of step 1.
- **Action:** `TBD - BLOCKS EXECUTION`. The act is `Reconciler::retire(shard, displaced)`
  (`failover/reconcile.rs`), which takes no gate; no production command reaches it.
- **Expected invariant:** `retire` refuses `Named` while the shard record names the volume active or spare,
  settles a volume already retired, and otherwise writes the volume's retired state and the settling shard write.
  The volume stays attached.
- **Timeout:** one store request per write.
- **Deviation:** `Named`: stop and reread step 2.
- **Retry or reconcile:** reread the volume record; a repeat over a record that reads retired settles the shard
  write the first attempt may have left undone.
- **Rollback or roll-forward:** none: a retired record stays retired (RETIRED-IS-FINAL).
- **Evidence:** the volume record before and after.

### Step 4: Release the latched receipt

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step 3 committed both its writes (a retired volume record and the settled shard write); one or
  more shards of the zone read `ReplacementHeld` from a loss judged beside the stranded volume.
- **Target proof:** the list of every shard of the zone whose row reads `ReplacementHeld`, read on a complete tick
  after step 3; for each, its receipt names the replacement the operator diagnosed.
- **Action:** for each shard of the list in turn, follow [RB-correlated-hold](RB-correlated-hold.md) from its step
  1, under that procedure's approvals for each receipt: the release is `Reconciler::release_hold`,
  `TBD - BLOCKS EXECUTION` on this tree. After each, read the list again: a receipt the same retired volume
  latched stays held after another's release, and the step ends when no shard of the zone reads `ReplacementHeld`
  on a retired volume's account, or at the first escalation.
- **Expected invariant:** as in that runbook.
- **Timeout:** as in that runbook.
- **Deviation:** no shard reads `ReplacementHeld`: nothing latched; stop after step 3. A receipt whose generation
  its shard record already reached holds nothing, whatever its `held` flag reads: the loop reads a receipt only
  while its generation is above the record's (`pending` in `zone_loop/plan.rs`), so its row does not read
  `ReplacementHeld` and this step does not apply to it.
- **Retry or reconcile:** as in that runbook.
- **Rollback or roll-forward:** none.
- **Evidence:** as in that runbook.
