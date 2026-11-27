# RB-zone-return: return a zone after an outage

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 12 |
| Status | DRAFT |
| Outcome | Every host of the zone runs again, and each shard of the zone serves on the host its record names: its recorded owner by a same-host restart, or a host that returned earlier and took the shard over while its owner was still down. Each fences its coverage before its first admission and serves warm at an unchanged generation; no volume was created. |
| Applies to / excludes | The return of one zone's hosts after they stopped together. Excludes the loss of one host ([RB-blocker](RB-blocker.md)) and a volume loss ([RB-correlated-hold](RB-correlated-hold.md)). |
| Entry conditions | The zone's hosts are stopped or unreachable, and the cause is repaired. Two readings from before the outage are on record: the zone's origin request rate as `{origin_baseline}`, with the window it was measured over, and the zone's shard records as `{zone_baseline}`, which step 2 compares. An unplanned outage leaves no time to take either, so each comes from a snapshot the operator keeps current; the producer of the shard-record snapshot: `TBD - BLOCKS EXECUTION` (no job of this tree writes it). A game day takes both before its injection. |
| Global abort | A volume of the zone reads `Replacing`; the zone's origin request rate passes `{origin_load_budget}` above `{origin_baseline}`; a step would start every host at once or start a shard cold. |
| Required access | `{state_dir}`; `{directory_file}` and the zone's directory lock `{directory_lock}` on `{reconciler_host}` (the hold of steps 1 and 5); `{report_viewer}`; `{store_read_role}` (step 2); `{ec2_read_role}` (step 4); the reader of the origin's request rate `{origin_rate_source}` (the baseline of step 3 and the rate of step 4); the zone's instance control `{instance_control}`. |
| Decision authority | `{oncall}` and `{approver}` |
| Highest effect and overlays | REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED |
| Execution ownership | `{oncall}` executes; `{approver}` observes. |
| Verification | Each shard row of the zone reads `Protected` or `Enrolling`, each owner entry reads `serving`, and the receipts show no new generation. |
| Escalation | `{escalation_owner}`; `{escalation_provider}` for the zone. |
| Entry points | A planned action after a zone outage; game day `GD-5`. |
| Evidence | The documents, the order of host starts, the origin baseline with its window and the origin rate of each batch, in `{evidence_store}`. |

## What the code does

Host loss keeps the volume: a stopped zone leaves its volumes retained and its shard records naming their owners
(HOST-LOSS-KEEPS-VOLUME). A returning host's next incarnation reads its role from the records and runs the same-host
restart on the volume the record names, bumping `E`, fencing every coverage page before its tenure serves and
loading warm from the record's checkpoint (`failover/restart.rs`, steps 6 to 9). A record that names another host
owner sends it to its standby wait when the record names it standby, and leaves it unnamed otherwise
(`Role::Unnamed` in `host/recover.rs`). The loop's zone host hold withholds new attaches while more hosts read lost or
unknown than the largest partition holds and more than `host_hold` (one quarter by default) of active hosts.

### Step 1: Hold the zone

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** the entry conditions.
- **Target proof:** `{zone_name}`.
- **Action:** set the operator hold with [RB-zone-hold](RB-zone-hold.md), so no fresh host attaches to a shard
  whose owner is about to return.
- **Expected invariant:** `holds.operator` reads true.
- **Timeout:** one tick.
- **Deviation:** as that runbook.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** clear the hold.
- **Evidence:** the version.

### Step 2: Confirm nothing was replaced

- **Effect:** READ-ONLY
- **Precondition:** step 1.
- **Target proof:** the zone's shard rows and shard records, against a baseline of the zone's shard records read
  before the outage (`{zone_baseline}`).
- **Action:** read the rows ([reading the reconciler status](README.md#reading-the-reconciler-status)): none reads
  `Replacing`, `ReplacementHeld` or `Initial`, and `unnamed_volumes` reads 0. Read each shard record of the zone
  strongly consistent ([reading a store record](README.md#reading-a-store-record); the decode reads
  `TBD - BLOCKS EXECUTION`) and compare its owner, active volume and generation with the baseline. For the
  checkpoint, read that the record names one: a serving owner publishes a new checkpoint with each capture, so a
  checkpoint later than the baseline's is the expected reading and no difference.
- **Expected invariant:** every shard record still names the owner, the volume and the generation it named before
  the outage, and a checkpoint, so each restart loads warm.
- **Timeout:** none.
- **Deviation:** Before the first batch: a replacement started, or a record's owner, active volume or generation
  differs from the baseline, or a record reads `E = 0` or cannot be read, or the baseline is missing: stop before
  step 3 and open [RB-correlated-hold](RB-correlated-hold.md). In the repetition before a later batch, an owner that
  changed at the same volume and generation is judged by step 3's precondition, which records a takeover by a host
  that returned earlier and goes on; every other difference stops the return as before the first batch. A record
  names no checkpoint: its restart is cold; escalate to `{escalation_owner}` before its batch starts.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the document.

### Step 3: Start the hosts in order

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step 2, repeated right before each batch. The operator hold stops a fresh host's attach; it
  does not stop the loop from designating a returned host that already holds a live attach of a shard, and that
  host can then take over a shard whose owner a later batch starts. A record whose active volume or generation
  differs from the baseline stops the return there (step 2's deviation). A record that names another owner than
  the baseline, at the same volume and generation and a higher attempt counter, is a takeover by a host that
  returned earlier: a standby's takeover keeps the volume and the generation and loads warm, and no step of this
  runbook prevents it. It is accepted once the newly named owner's entry for the shard reads
  `entries.recovery.kind` `takeover`, `entries.recovery.outcome` `completed` and `entries.serving` `serving`:
  the takeover writes the ownership change before it starts the device, fences coverage and loads. Record it then,
  and read that shard's owner from the record from then on; its former owner returns as a standby or unnamed. A
  changed owner that has not reached that entry, because it parks or fails in its recovery, is no accepted
  takeover: start no further batch and open [RB-blocker](RB-blocker.md) for the shard.
- **Target proof:** each batch's hosts in the directory, by partition; and `{origin_baseline}`, the zone's origin
  request rate read from `{origin_rate_source}` over a window that ended before the outage began, recorded with
  that window before the first batch starts.
- **Action:** start the zone's hosts `{return_batch}` at a time, one partition before the next:
  `TBD - BLOCKS EXECUTION` (the instance start and the host supervisor are outside this repository, and the owner
  has not set the batch size). Wait for step 4 on each batch before the next. Within a batch, start a shard's
  owner first and verify it by step 4 before any other host of the batch that holds a live attach of that shard's
  volume (the volume records of step 2 list the attaches): the loop can designate such a host through its attach
  while the owner is still down, and it then takes the shard over. Two hosts that each own a shard whose volume
  the other holds a live attach of have no such order: start them together in one act, so that each runs its own
  restart before the other's silence can count against it, and read in step 4 which host each record names.
- **Expected invariant:** each returning owner reaches its tenure only by its own acknowledged bump, and a host
  that takes a shard over does so by the takeover's own bump: one owner for each attempt.
- **Timeout:** `{restart_wait}` per batch.
- **Deviation:** no rate from before the outage can be read: the budget cannot be judged; start no batch and
  escalate to `{escalation_owner}`. An owner's restart holds or parks: open [RB-blocker](RB-blocker.md) and
  continue with the next batch only once the cause is known.
- **Retry or reconcile:** the supervisor reruns; the operator starts each host once.
- **Rollback or roll-forward:** keep a verified batch running and pause the later starts (step 4's deviation).
  Stopping hosts whose owners serve is no rollback: a live standby of an earlier batch is nominated and takes the
  shard over, and a shard with no standby online stops serving. A batch stopped before any of its owners reached
  its tenure leaves the records as they were.
- **Evidence:** the start times.

### Step 4: Verify each restart

- **Effect:** READ-ONLY
- **Precondition:** a batch started.
- **Target proof:** every host of the batch, and the batch's owner entries.
- **Action:** for every host of the batch, one that owns no shard included, read its instance running in
  `aws ec2 describe-instance-status --profile {ec2_read_profile} --region {region} --instance-ids <instance ids>`
  and a report issued after its start. Then, for each owner entry, read `entries.recovery.kind` (`restart`;
  `lineage` when its restart ran the lineage arm against another host's recorded holder, the pair of a predecessor
  owner, as after a handoff or a takeover that was in flight when the zone stopped; or `takeover` when a host that
  returned earlier took the shard over while its owner was still down, which step 3's comparison then records;
  `entries.recovery.outcome` says whether the arm completed), `entries.coverage`, `entries.times.loaded_us` and
  `entries.serving`
  ([reading a host report](README.md#reading-a-host-report)); read the zone's origin request rate
  `{origin_rate_source}`.
- **Expected invariant:** every host of the batch runs and reports; every owner entry of the batch reads
  `entries.recovery.outcome` `completed` and `entries.serving` `serving`, and carries its load time
  `entries.times.loaded_us`, the load from the checkpoint step 2 found in its record; coverage fenced before the
  first admission; the generation unchanged; the origin rate at most `{origin_load_budget}` above
  `{origin_baseline}`.
- **Timeout:** `{restart_wait}`.
- **Deviation:** the origin rate passes `{origin_load_budget}` above `{origin_baseline}`: pause the starts and
  escalate. A host of the batch does not
  run or report: the batch is not verified; start no further batch and escalate to `{escalation_owner}`. An owner
  entry short of a completed recovery and `serving`, held or failed after its fence: the batch is not verified
  either; start no further batch, keep the hold and open [RB-blocker](RB-blocker.md) for that shard.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the entries and the rate.

### Step 5: Clear the hold

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** every batch verified.
- **Target proof:** as [RB-zone-hold](RB-zone-hold.md).
- **Action:** clear the operator hold with [RB-zone-hold](RB-zone-hold.md).
- **Expected invariant:** the loop resumes enrollment for shards that lost a standby.
- **Timeout:** one tick.
- **Deviation:** as that runbook.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** set the hold again.
- **Evidence:** the version.
