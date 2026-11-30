# RB-volume-unnamed: a displaced volume stranded by a crash

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 6 |
| Status | DRAFT |
| Outcome | The stranded volume reads retired, the receipt its count latched is released, and the zone's later losses are judged on their own evidence again; or the procedure ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, with the volume recorded as it is. |
| Applies to / excludes | A volume whose record is short of retired, which EC2 lists impaired or lost, and which no shard record names active or spare and no pending replacement receipt names created (a receipt is pending while its request's generation is above its shard record's): the displaced volume of a flip that committed and whose retirement did not finish. Excludes an orphan that no volume record holds (the orphan cleanup procedure [RB-orphan-cleanup](RB-orphan-cleanup.md)), and the volume of a replacement create still in flight: one whose `kestrike:create-token` names a generation above its shard record's, or the generation and attempt of a receipt that reads `Issued`. The retry of that create records the volume (`Reconciler::create_replacement`). |
| Entry conditions | Alarm `volume-unnamed`, or `unnamed_volumes` above 0 in `status.json`. |
| Global abort | A shard record names the volume active or spare, or a replacement receipt whose request's generation is above its shard record's names it created; or the volume's create token names a generation above its shard record's, or the shard's replacement receipt reads `Issued` under the token's generation and attempt; or, before step 3 has started for this volume, its record already reads retired. A retired record after step 3 began is the partial result that step 3's retry settles, with the same shard and volume. |
| Required access | `{state_dir}`; `{store_read_role}`, with the scan of `{store_table}` that step 1 runs; `{ec2_read_role}`. The retire and release commands' access: `TBD - BLOCKS EXECUTION`. |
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
record's and that record states shared reach; a receipt beside a record of single reach (`Reach::Instance` or
`Reach::Attached`) names no volume and drives no step. So the volume counts as unnamed, and that receipt refuses the start of a later replacement of its shard
until the volume reads retired (SUPERSEDED-RECEIPT in `failover/zone_loop/replace.rs`).
`zones.unnamed_volumes` counts such volumes on a complete tick
and reads null when the tick's store reads or volume listing were incomplete (`zone_loop/observe.rs`). A stranded volume that lists healthy is not counted.

A replacement create writes the new volume's record before its receipt names the volume:
`Reconciler::create_replacement` asks the provider under the receipt's token, creates the record in state
`Provisioning` (`Reconciler::provision`), and only then moves the receipt from `Issued` to `Created`
(`failover/reconcile.rs`). A create that stops between the two writes leaves a record short of retired beside a
receipt that still reads `Issued` and names no volume, so a listing that reads the volume `creating` or `error`
counts it as unnamed too. That volume is not stranded: the retry of the create, under the same token, gets the
token's volume from the provider and records it in the receipt. `Reconciler::retire` reads the volume record and
the shard record and no receipt, so it retires such a volume when asked. The retry then refuses `Conflict` on
every repeat, the receipt stays `Issued`, and no later replacement of the shard starts over an `Issued` receipt.
Step 2's read of the receipt is the one guard against that.

`Reconciler::retire` reads the record of the one shard it is given. It refuses `Named` while that shard names the
volume, and it retires a volume that another shard names active. A volume record holds no shard, and the
`kestrike:create-token` tag is the volume's own text, which can be stale or copied from another volume. So the
proof that no shard names the volume is a read of every shard record and receipt of the store table, the ones of
a shard the directory file omits among them, and not the shard a tag names.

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
  Read every shard record and every replacement receipt of the store table once for this pass
  ([reading a store record](README.md#reading-a-store-record)). List their keys from the table itself, to its
  last page, with the scan of
  [RB-orphan-cleanup step 2](RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records), and not from
  the directory file or from `status.json`: both hold the shards of the current directory alone, and the store
  keeps the record and the receipt of a shard the directory omits. Collect the named set over all of them, as the
  loop does over the directory's shards (`fn created` in `zone_loop/observe.rs`): the volume ids the shard
  records name active or spare, and the created volume of each receipt whose request's generation is above its
  shard record's. Drop the listed candidates in that set, then read the volume record (`volume#<volume id>`) of
  each remaining candidate. A scan that fails or whose output is cut short (`NextToken`), an incomplete read or
  an undecodable record proves no volume unnamed.
  Of the remaining candidates keep only those the loop counts (`count_unnamed` in `zone_loop/observe.rs`): those
  whose record reads short of retired. Drop a candidate the store holds no volume record for. It is another
  workload's volume, an orphan, or the volume of a create that has not written its record yet, and
  [RB-orphan-cleanup](RB-orphan-cleanup.md) tells those apart by the volume's token tag and its shard's receipt.
  Drop a candidate whose record reads retired or deleted: the loop does not count it, and RB-orphan-cleanup takes
  a retired volume that EC2 still lists.
- **Expected invariant:** at most as many candidates as `unnamed_volumes`, each with a record short of retired,
  named active or spare by no shard record and created by no receipt of a later generation than its shard record.
  The count is higher by each listed volume that the record of a shard the directory omits names, or that a
  receipt of such a shard, of a later generation than its shard record, names created: the scan puts it into the
  named set, and the tick, which builds its named set over the directory's shards alone, still counts it. Name
  each such volume with its shard and the record or receipt that names it in the evidence; a difference they do
  not explain proves no volume unnamed.
- **Timeout:** none.
- **Deviation:** a candidate is in the named set: it is not stranded; drop it. A receipt at or below its shard
  record's generation still records a candidate as created, and the shard record names it in no role: the
  candidate is stranded and stays in the list (SUPERSEDED-RECEIPT). A candidate is the active or spare volume
  of a shard the directory file omits, or the created volume of that shard's receipt of a later generation than
  its record: the scan's record or receipt of that shard names it, so it is in the named set and not stranded;
  the tick reads only the directory's shards, so the count includes it until the directory lists that shard.
  The listed volumes outside the named set outnumber `unnamed_volumes`: the loop counts neither a volume with no
  volume record nor one whose record reads retired or deleted; drop each as the Action states.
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
  receipt's volume only while the receipt's generation is above the shard record's). The tag chooses that shard
  and proves nothing of the others: that no shard record of the table names the volume active or spare, and no
  receipt of a later generation than its shard record names it created, is step 1's scan, on the same pass.
- **Action:** a volume that a replacement created carries the tag `kestrike:create-token`
  (`TOKEN_TAG`, `crates/kestrike-aws/src/ec2/actions.rs`), whose value is the receipt's token: the namespace,
  then the shard, the generation and the attempt, each in hexadecimal and joined by `-` (`Receipt::token` in
  `failover/loss.rs`). The token's namespace must equal the namespace the store's shard record carries; a token of
  another namespace, or one that does not parse, names no shard of this store: stop for that volume and escalate
  to `{escalation_owner}` with the tag value and the volume record. Read the shard, the generation and the attempt
  from it, each converted to decimal, then read that shard record (`shard#<shard>`) and that shard's replacement
  receipt (`replacement#<shard>`), as [reading a store record](README.md#reading-a-store-record) states. A shard
  with no receipt item has no `Issued` receipt. A failed read, or a record or receipt that does not decode, proves
  nothing: stop for that volume and escalate the same way. A volume without the tag (a shard's first volume): no
  record maps it to its shard; finding the shard reads `TBD - BLOCKS EXECUTION`, so stop for that volume and
  escalate the same way.
- **Expected invariant:** no shard record of the table names the stranded volume active or spare, the record of
  the token's shard among them; the token's generation is at or below that shard record's; and the receipt does
  not read `Issued` with the token's generation and attempt as its own.
- **Timeout:** none.
- **Deviation:** a shard record names it, the token's shard or another: the global abort holds; stop. A volume
  that another shard than the token's names carries a stale or copied tag: escalate to `{escalation_owner}` with
  the tag value and that shard record. The token names a generation above the
  shard record's, or the receipt reads `Issued` under the token's generation and attempt: the volume is the
  product of a create still in flight and the global abort holds. Stop, leave the volume record as it is, and
  escalate to `{escalation_owner}` with the tag value, the shard record and the receipt. The count keeps the
  volume until the retry of the create records it in the receipt. A receipt that then reads `Created` at or below
  its shard record's generation makes the volume a stranded one, and this procedure starts again at step 1 for it.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the tag value, the shard record and the receipt.

### Step 3: Retire the stranded volume

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** steps 1 and 2 hold on a fresh read; `{approver}` checked them.
- **Target proof:** the shard number of step 2 and the volume id of step 1, and step 1's scan repeated right
  before the act: no shard record of the table names the volume active or spare. `retire` reads the record of the
  shard it is given and no other.
- **Action:** `TBD - BLOCKS EXECUTION`. The act is `Reconciler::retire(shard, displaced)`
  (`failover/reconcile.rs`), which takes no gate; no production command reaches it. The act trusts its caller
  for the pairing of volume and shard, and #2588 asks the product for a proof of that pairing inside `retire`
  before a command reaches it with a shard typed by hand.
- **Expected invariant:** `retire` refuses `Named` while the record of the shard it is given names the volume
  active or spare, settles a volume already retired, and otherwise writes the volume's retired state and the
  settling shard write. The volume stays attached.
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
