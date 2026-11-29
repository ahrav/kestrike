# RB-orphan-cleanup: orphan and retired volume cleanup

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 9 |
| Status | DRAFT |
| Outcome | Each orphan that carries a token tag and each retired volume is found and proven by its tag and by the store's records, and is deleted under two-person control once the delete step names its command; until then the procedure ends with the proof recorded. |
| Applies to / excludes | A cache volume that no volume record or receipt records (an orphan), and a volume whose record reads retired. Excludes a displaced volume still recorded active ([RB-volume-unnamed](RB-volume-unnamed.md)), and an untagged volume that no volume record holds: neither its tag nor a record ties it to this cache, so step 1 records it and escalates. |
| Entry conditions | A volume list of the zone, or an operator's cost review. |
| Global abort | Any proof step fails; the requester is the approver; a volume is attached to an instance of a host the directory lists `active` or `draining`; the receipt of the token's shard reads `Issued` at the candidate's token, since its create may still be answered. |
| Required access | `{ec2_read_role}`; `{store_read_role}`, with the scan of `{store_table}` that step 2 runs; `{directory_file}` on `{reconciler_host}` (step 3's host states). The delete command's access, and the read of the provider's audit record that step 4's proof needs: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}` requests; `{approver}` approves each delete. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED |
| Execution ownership | `{oncall}` executes; `{approver}` observes the delete. |
| Verification | The volume is gone from the zone's listing; for an orphan no shard record, receipt or volume record named it; for a retired volume its record read retired and no shard record or receipt named it. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned action. Nothing alarms on an orphan. |
| Evidence | For each volume: its tags, the records read, both persons, in `{evidence_store}`. |

## What the code does

- Every volume a replacement creates carries its receipt's token in the tag `kestrike:create-token`
  (`TOKEN_TAG` in `crates/kestrike-aws/src/ec2/actions.rs`) and its layout in `kestrike:layout`. The receipt
  records the attempt as `Issued` before the create call and the volume after it (CREATE-AFTER-ISSUE in
  `failover/loss.rs`).
- A forgotten create token: when `CreateVolume` succeeded and its reply was lost, the receipt stays `Issued` and the
  loop repeats the token. EC2 states no time for which it keeps a client token; once it drops the token the repeat
  makes a second volume (IDEMPOTENT-PROVISIONING). The receipt records the second; the first is recorded nowhere
  and carries the same token value. Nothing alarms on it; detecting it in the loop is a condition of activation,
  not built.
- A retired volume's record reads retired and stays attached after its retirement; no code detaches or deletes it
  (RETIRE-DISPLACED in `failover/zone_loop/replace.rs`; no `DeleteVolume` call exists in the tree).

### Step 1: List the zone's cache volumes by token

- **Effect:** READ-ONLY
- **Precondition:** the entry conditions.
- **Target proof:** `{zone_name}` in `{region}`.
- **Action:** `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name} Name=tag-key,Values=kestrike:create-token --query 'Volumes[].{id:VolumeId,state:State,tags:Tags,attachments:Attachments}'`.
  Group the volumes by the tag's value. Then run the same command without the tag filter and set aside the volumes
  the first listing lacks: a shard's first volume carries no token, so a retired first volume shows only here. Each
  of them whose record `volume#<volume id>` reads retired goes to step 2 as a retired candidate. One with no
  volume record is outside this runbook's scope: it may be foreign, or a shard's first volume whose record was
  never written or was lost, and neither a tag nor a record tells the two apart. Record its id, its creation time
  and its attachments and escalate to `{escalation_owner}`, who decides by the provider's audit record of its
  creation; it is not deleted here. One recorded short of retired leaves the scan: it is in use, or it is
  displaced and belongs to [RB-volume-unnamed](RB-volume-unnamed.md).
- **Expected invariant:** one volume per token value, and every untagged volume of the zone is without a volume
  record and escalated, recorded short of retired, or listed as a retired candidate, so the scan does not read
  complete while step 2 blocks one of those.
- **Timeout:** none.
- **Deviation:** two volumes under one token value: a forgotten token; the one no volume record names is the
  orphan once the receipt has recorded the other (step 2). A stale attempt's repeat makes a volume under a token
  of its own, which no receipt records: a token whose attempt is below the receipt's current attempt marks such a
  candidate.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the listing.

### Step 2: Prove the target by the store's records

- **Effect:** READ-ONLY
- **Precondition:** a candidate volume from step 1, or a volume whose record reads retired.
- **Target proof:** the token's four fields: the namespace (32 hexadecimal digits), then the shard, generation and
  attempt (eight each; `Receipt::token`). The namespace must equal the `namespace` of the receipt's `request` and of
  the shard record read in this step; a token of another namespace, or one that does not parse, is no candidate:
  drop that volume. Convert the shard to decimal for the store keys. A retired volume with no create-token tag has
  no token to read, and its proof needs none: its own record reads retired, and this step's scan reads every shard
  record and every receipt of the table, the ones of the shard it belonged to among them.
- **Action:** read the volume record `volume#<volume id>`, the shard record `shard#<shard>` and the receipt
  `replacement#<shard>` ([reading a store record](README.md#reading-a-store-record)), with the receipt's
  `request`, `attempt` and `phase`; for a retired volume with no tag, read its volume record alone at this point.
  Then read every shard record and every receipt of the store table. List their
  keys from the table itself, to its last page:

  ```sh
  aws dynamodb scan --profile {store_read_profile} --region {region} --table-name {store_table} \
    --consistent-read --projection-expression '#k' --expression-attribute-names '{"#k":"pk"}' \
    --filter-expression 'begins_with(#k, :s) OR begins_with(#k, :r)' \
    --expression-attribute-values '{":s":{"S":"shard#"},":r":{"S":"replacement#"}}'
  ```

  The keys that begin `shard#` and `replacement#` are the list; read each record as above. An output that carries
  `NextToken` was cut short and is no list. The shard rows of `status.json` are no such list either: the document
  holds the shards of the current directory alone, and the store keeps the record and the receipt of a shard the
  directory omits ([RB-volume-unnamed](RB-volume-unnamed.md) step 1). A volume record holds no shard, and a tag
  that is stale or copied names the wrong one, so only every record of the table shows that no other shard names
  the volume.
- **Expected invariant:** an orphan: no volume record; no shard record of the table (active, spare) and no receipt
  of the table (created volume) names it; and the receipt of the token's shard has moved past the candidate's
  token: its generation is above the token's, or at the token's generation its attempt is above the token's, or it
  reads `Created` with the other volume of the token's pair. A retired volume: its own record reads retired, no
  shard record of the table names it active or spare, and no receipt of the table records it.
- **Timeout:** none.
- **Deviation:** the scan fails or its output is cut short: the list proves nothing; stop for every candidate. An
  orphan that any shard record, receipt or volume record names: it is no orphan; stop for that volume. A retired
  volume that a shard record names active or spare, or that the receipt records: stop; its own retired record is the
  proof, not a stop. A retired volume that its shard's receipt still records as created is a replacement spare the
  loop rejected (`reject` in `failover/zone_loop/replace.rs` retires the record, keeps the receipt and leaves the
  shard waiting for the operator). It becomes a candidate only once the receipt has moved past it, by
  `Reconciler::abandon` for that receipt, for which no production command exists: `TBD - BLOCKS EXECUTION`. Until
  then stop for that volume and escalate to `{escalation_owner}`; the volume stays attached or billed meanwhile. The
  receipt reads `Open` or `Issued` at the candidate's token: its create may still be answered with this volume;
  stop.
- **Retry or reconcile:** reread right before step 4.
- **Rollback or roll-forward:** none.
- **Evidence:** the records with their versions.

### Step 3: Check its attachments

- **Effect:** READ-ONLY
- **Precondition:** step 2.
- **Target proof:** the volume's `Attachments` from step 1.
- **Action:** compare each attached instance with the hosts of `{directory_file}`: their `instance` and `state`.
- **Expected invariant:** no attachment, or only instances of hosts the directory lists `retired`. A volume with any
  attachment waits for the detach and enters step 4 only once a fresh `describe-volumes` reads `State` `available`
  and an empty `Attachments` list (EC2 refuses to delete an attached volume).
- **Timeout:** none.
- **Deviation:** attached to a listed host's instance: the global abort holds. A detach first:
  `TBD - BLOCKS EXECUTION` (O-13; no production command sends a detach or a force-detach).
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the attachments.

### Step 4: Delete the volume

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** steps 1 to 3 hold on a fresh read; `{approver}`, not the requester, checked the same evidence.
- **Target proof:** the volume id, its token tag value where it carries one, and the record reads of step 2 repeated
  now, the receipts included; and the volume's origin: the provider's audit record of the volume's `CreateVolume`
  names the reconciler's principal and, for a tagged volume, the token as its client token. A matching tag and the
  store's silence do not show who created a volume: a foreign volume that carries a copied tag meets both. The read
  of that audit record and its access: `TBD - BLOCKS EXECUTION`; a volume whose creation cannot be tied to the
  reconciler's principal is not deleted by this runbook.
- **Action:** `TBD - BLOCKS EXECUTION`. No cleanup command exists, and no owner ruling names the delete's authority
  (O-13 of #255).
- **Expected invariant:** none until the command exists.
- **Timeout:** none.
- **Deviation:** a delete is requested before the step is defined: stop; this runbook blocks it.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none; a deleted volume is gone.
- **Evidence:** both persons, the volume id, the time.
