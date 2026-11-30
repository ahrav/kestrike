# RB-host-replacement: replace or decommission a host

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 22 |
| Status | DRAFT |
| Outcome | The old host owns no shard, it reads `retired` in the directory, the shards it stood by for get new standbys once the loop's enrollment runs, and, in a replacement, its replacement is eligible capacity of the zone under a new host number: it reports and passes the planner's filters. The loop does not rebalance roles onto it, so the procedure ends without waiting for it to take one. |
| Applies to / excludes | A planned replacement or decommission of one host. Excludes a host lost without notice (its standbys take over; [RB-blocker](RB-blocker.md)) and a volume replacement ([RB-correlated-hold](RB-correlated-hold.md)). |
| Entry conditions | The host is reachable and serves. |
| Global abort | A step would remove a host from the directory, reuse a host number or an instance, or retire the host while it owns a shard whose record names no standby, or while its owner or standby processes still run. |
| Required access | `{directory_file}` and the zone's directory lock `{directory_lock}` on `{reconciler_host}` (the edits of steps 1, 3 and 4); `{state_dir}`; `{report_viewer}`; `{store_read_role}` (the shard-record reads of steps 2 and 4, and the volume and census records of the capacity proof); `{config}` (its `standbys_per_host_max`, for the capacity proof); the handoff command's access for step 2, as [RB-handoff](RB-handoff.md): `TBD - BLOCKS EXECUTION`; for step 4's stop of the old host, its instance control `{instance_control}` or control of its supervisor, and `{ec2_read_role}` for the readback of the stop. The stop itself: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}`; `{approver}` approves steps 3 and 4. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED (step 3, a host number once listed stays used, and it writes keys; step 4, the host number's retirement); steps 1 and 2 REVERSIBLE |
| Execution ownership | `{oncall}` executes; `{approver}` observes steps 3 and 4. |
| Verification | No shard record names the old host owner; once enrollment runs, none names it standby and the census lists no entry for it; the new host reads `active` in `{directory_file}`, its instance reads running in `describe-instance-status` and `live` under `verdicts` equals the number of hosts the directory lists short of `retired` (item 2 of the capacity proof gives the reading for a zone with another host down), and its report is accepted under its key, names a build era at or above `MIN_ERA` and reads headroom; where enrollment gave it a role, its entry for that shard reads standby or serving. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned action. |
| Evidence | The directory versions and the shard records, in `{evidence_store}`. |

## What the code does

- A later directory is admitted only at a higher `version` of the same zone that lists every host the earlier one
  listed, each with the instance and zone it named before, and a retired host still retired (ONE-IDENTITY in
  `failover/zone_loop/directory.rs`). So a host is never removed, a replacement machine takes a new host number
  and instance, and a retired host cannot return. A refused reread leaves every shard `Unobserved` with source
  `Succession` (or `Directory` for a file that fails a check) until the file is one the loop admits.
- A `draining` host keeps its roles, and a survey that reads it `draining` starts no standby enrollment on it. A
  designation the loop planned on the survey before the drain edit can still name it standby in the tick that
  spans the edit; that role is recorded and escalated, and it keeps the drain open
  ([RB-handoff](RB-handoff.md) step 5). A `retired` host reads `Lost` from its retirement, which is a host loss,
  and the shards it still owns whose records state shared reach read as needing a fresh host (`need_of` in
  `failover/standbys.rs`). A shard whose record states single reach (`Reach::Instance` or `Reach::Attached`)
  reads no need: the volume-loss decision (`loss::decide`) retains it and the flip (`Reconciler::flip_for`)
  refuses it with `SingleReach`, so it stays with the host and takes no replacement.
- Once the production gate opens, the loop ends the host's live attaches outside the owner and standby roles,
  releases its census entries by their recorded rule and enrolls new standbys (`Reconciler::end_attach`,
  `release`, `reserve`, `designate`). On this tree each of those steps takes `StandbyGate`, whose constructor is
  test-only, so the reconciler service runs none of them: every expectation of the loop below reads
  `TBD - BLOCKS EXECUTION` here.

### Step 1: Drain the host

- **Effect:** REVERSIBLE
- **Precondition:** the entry conditions.
- **Target proof:** the host's number and instance in `{directory_file}`.
- **Action:** follow [RB-handoff](RB-handoff.md) step 5: set the host `draining`.
- **Expected invariant:** the host takes no new role, save a standby role that a designation planned before the
  edit gives it in the tick that spans the edit; that step records and escalates the role, and the drain stays open
  while the record names the host standby.
- **Timeout:** one tick.
- **Deviation:** as that step.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** set it `active` again.
- **Evidence:** the directory version.

### Step 2: Hand off every shard it owns

- **Effect:** REVERSIBLE
- **Precondition:** step 1.
- **Target proof:** the shard records that name the host owner.
- **Action:** hand off each one with [RB-handoff](RB-handoff.md) steps 1 to 4, one at a time; wait for the moved
  shard's new standby (its row `Protected`) and for the release of the moved shard's action, which needs every
  condition of [RB-handoff](RB-handoff.md) step 4, before the next handoff from the host: the gate refuses that
  handoff `busy` until the release, and `spacing` until `{wave_spacing_us}` has passed since the earlier handoff's
  admission (`Gate::check`).
- **Expected invariant:** each moved shard keeps its volume and generation.
- **Timeout:** as that runbook.
- **Deviation:** a shard has no standby: it cannot be handed off until the loop's enrollment names one (behind
  `StandbyGate` on this tree); do not retire the host.
- **Retry or reconcile:** as that runbook.
- **Rollback or roll-forward:** a second handoff.
- **Evidence:** as that runbook.

### Step 3: Add the replacement host

- **Effect:** IRREVERSIBLE (the host number stays used for good: a later directory lists every host an earlier one
  listed, `Directory::succeeds`), TWO-PERSON-REQUIRED
- **Precondition:** a replacement; a decommission with no replacement skips this step. The new machine has its
  instance, and `{key_custodian}` supplied its report and request keys; `{approver}` agrees.
- **Target proof:** a host number no directory version has listed, the new instance, and the proof
  [editing the directory file](README.md#editing-the-directory-file) asks.
- **Action:** add the host with its `instance`, `zone`, `partition`, `color` and `state` `active`, its report key
  and its request key, as [editing the directory file](README.md#editing-the-directory-file) states.
- **Expected invariant:** the next document's `directory_version` reads the new version.
- **Timeout:** one tick.
- **Deviation:** a refusal: follow the README's rule.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none for the number: it stays used, and retirement does not restore the earlier
  directory. To take the new host out, treat it as the host this procedure retires: set it `draining` (step 1),
  hand off what it owns (step 2) and retire it by step 4, with its stop and its second read. There is no shorter
  way: the host is `active` from this step, so enrollment can give it a role at any tick, and a read that shows
  no role now does not hold until the directory edit.
- **Evidence:** the version and a SHA-256 of each key, never the key.

### Step 4: Retire the old host

- **Effect:** IRREVERSIBLE (the host number is retired for good), TWO-PERSON-REQUIRED
- **Precondition:** step 2 left no shard record naming the old host owner; `{approver}` checked the reads. In a
  replacement, the replacement host reports: a report issued after step 3, accepted under the report key step 3
  wrote ([reading a host report](README.md#reading-a-host-report)); until it does, the old host stays, since the
  directory's version alone does not show that the new host can take a role. In a decommission with no
  replacement, step 3 is skipped and `{approver}` records the capacity decision in its place. In both cases
  [the capacity proof](#the-capacity-proof-of-step-4) holds for each standby role the old host leaves, over the
  zone's remaining hosts, the replacement among them. A role with no host that passes it keeps the retirement
  blocked, in a replacement as in a decommission. No handoff targets the old host: the
  deploy gate holds no unreleased handoff whose target is the old host (the readback of the gate's actions:
  `TBD - BLOCKS EXECUTION`), none that was abandoned lacks its accounts
  ([RB-emergency-stop](RB-emergency-stop.md) step 4), and the controller sends none for a shard whose record names
  the old host standby until enrollment has replaced it. The controller's hold that keeps such handoffs unsent,
  and its readback: `TBD - BLOCKS EXECUTION`; the gate accepts a `draining` target and refuses none. A transfer
  request still in transit lets the shard's owner commit a record that names the old host owner after this step's
  last read, and a `draining` host stays a transfer's target. For each
  shard whose record names the old host standby, its owner serves. The directory edit does not end that role: a
  host reads its role from the shard record (`host/recover.rs`), so while the old host's processes run it stays the
  named standby and takes the shard over on a nomination, which makes the retired host an owner. The role ends when
  the loop reads that standby lost and enrolls another (`need_of`, `Need::Standby`; `TBD - BLOCKS EXECUTION` on this
  tree, behind `StandbyGate`). So this step stops the old host's processes before the edit, and each such shard then
  runs without a standby that can act until that enrollment; record the list and watch its rows.
- **Target proof:** a fresh read of every shard record of the zone, and the proof
  [editing the directory file](README.md#editing-the-directory-file) asks.
- **Action:** stop the old host's owner and standby processes and keep them stopped, by stopping its instance or
  disabling their supervisor, which otherwise reruns them. Use a stop that a start undoes: do not terminate the
  instance before this step's read after the stop is clean and the host reads `retired`. The stop:
  `TBD - BLOCKS EXECUTION` (no owner process or supervisor ships on this tree). Confirm that they have exited:
  for a stopped instance, it reads stopped in
  `aws ec2 describe-instance-status --profile {ec2_read_profile} --region {region} --include-all-instances --instance-ids <instance id>`
  and
  `aws ec2 describe-instances --profile {ec2_read_profile} --region {region} --instance-ids <instance id> --query 'Reservations[].Instances[].HibernationOptions.Configured'`
  reads `false`, since a hibernated instance keeps its processes and resumes them at its start; for a disabled
  supervisor, its own status once one ships. Then read every shard record of the zone again,
  strongly consistent: a takeover the old host committed between the target proof's read and its processes' stop
  shows only there. With no record naming the old host owner, set the old host `retired` as
  [editing the directory file](README.md#editing-the-directory-file) states.
- **Expected invariant:** the old host reads `Lost`; no shard is left without an owner, and no later read of a shard
  record names the old host owner. Its processes stay stopped: started again while a shard record still names the
  host standby, they would take that shard over on a nomination. Once the production gate
  opens, the loop ends the host's remaining live attaches outside the owner and standby roles
  (`TBD - BLOCKS EXECUTION` on this tree).
- **Timeout:** one tick, then the reclaim times of [RB-attach-slots](RB-attach-slots.md).
- **Deviation:** The directory edit is refused (the tick reads `Unobserved` with source `Succession` or
  `Directory`): restore the previous content as the README's rule states, then start the old host's processes again,
  which the reversible stop allows, and enter this step again. While they stay stopped, each shard that names the
  host standby runs without a standby that can act. The read after the stop names the old host owner of a shard: do
  not retire it. Retired, the
  loop would read that owner lost and need a fresh host for the shard (`need-fresh`). Undo the stop so that the
  host's processes start again, hand the shard off by step 2 and repeat this step. A host whose instance reads
  terminated cannot start again: its shard has a lost owner, which its standby's takeover or a fresh host
  recovers; follow [RB-blocker](RB-blocker.md) for that shard and retire the host only once no record names it
  owner.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none for the number; the machine may return under a new number.
- **Evidence:** the version and the record reads.

## The capacity proof of step 4

Step 4 retires the old host only when, for each standby role the old host leaves, a remaining host passes every
filter the planner applies to a standby candidate (`Zone::choose` in `failover/zone_loop/plan.rs`), in the
planner's order. While the old host stands by, the planner needs nothing for the shard and designates no host, so
only this list shows a bound before the edit; the enrollment that proves it afterwards reads
`TBD - BLOCKS EXECUTION` on this tree, behind `StandbyGate`. The zone's counts (`cap`, `census` and the shard rows
of `status.json`) do not show it alone, and neither does a report that was only read. Read the list on a document
that reads `complete`: each shard the tick left unread counts against every host's role room. Read it on a
document whose `holds.warm_up` reads false: the hold is the zone's, and while it reads true the plan takes no
step at all, a reservation and a designation included (`plan` in `failover/zone_loop/plan.rs`), so no role is
proven under it for any candidate, with a live attach or without one. Wait for it to clear by the
`warm-up-unended` row of the control-plane guide ([RB-route-control-plane](RB-route-control-plane.md)). Read the
list again right before the edit, on the latest document and under the directory lock: the loop keeps enrolling
while the proof is read, and a reservation it gives a named host since then is charged like the others. Between
that last read and the edit, nothing on this tree holds that capacity for the retiring host's shards; a
reservation that lands in that gap leaves the shard `NoCandidate` after the retirement, and
[RB-blocker](RB-blocker.md) names its blocker.

For the shard of each role, the named host:

1. reads `active` in `{directory_file}`;
2. has a live verdict and is not the shard's owner. The planner counts a host only on a live verdict: a report
   that advanced within the loop's freshness bound beside an instance the control plane lists running. A fresh
   report beside a stopped instance reads `Conflict`, and a report gone stale beside an instance that is down or
   impaired reads `Lost`. `status.json` gives the verdicts as counts (`verdicts`), not by host, and a count of
   `conflict` and `unknown` at 0 does not show it, since a lost host is in neither. The reading that does: `live`
   under `verdicts` equals the number of hosts the directory lists short of `retired`, so every such host, this
   one included, reads live. Where another host is down and that equality fails, read this host's own inputs
   instead: its report's sequence advances from one report to the next, and its instance reads running and its
   status checks pass in
   `aws ec2 describe-instance-status --profile {ec2_read_profile} --region {region} --instance-ids <instance id>`;
3. holds no stuck attach of the shard's active volume. A live attach there with no enrolled pair enters the
   planner's stuck set after `attach_stuck_us` (900 s), and no status field shows that set: do not count a host
   whose attach of the volume is live and unenrolled;
4. sits in another partition and another color than the owner in `{directory_file}`;
5. holds no device-failure hold for the shard's active volume in its report (an entry for that shard and volume
   held at a device check, the state `hold-device` pages on);
6. has role room, counting the roles this list has already given it: fewer standby roles than
   `standbys_per_host_max` (read from `{config}`; 6 when the file leaves the default), where a standby role is a
   census entry that names it or a record that names it standby while the shard's census entry names another
   host, and fewer roles in all than
   the directory's `host_roles_max`. The planner's tally of a host's roles is: one for each census entry that
   names it, one for each shard record that names it owner, one for each record that names it standby while the
   shard has no census entry or its entry names another host, and one for each pending replacement whose created
   volume's first attach event names it (read the zone's replacement receipts and the replacement or spare volume
   record each names);
7. can attach the volume (`Closed::of` in `failover/standbys.rs`; read the volume record as
   [RB-attach-slots](RB-attach-slots.md) step 1 does): it holds an enrolled live attach there, or none of
   `LiveCap`, `EntryCap`, `PairCap`, `OwnEntry` and `KeyTaken` applies to it. A role whose volume closes every
   candidate keeps the retirement blocked: after the retirement no operator act on this tree frees a `KeyTaken`
   or a full entry space;
8. where it has no live attach there, is one the planner opens an attach for: the provider's listing of the
   volume's attachments reads and omits the host's instance, the host's report names a build era at or above
   `MIN_ERA`, and `holds.operator` and `holds.zone_host` read false in `status.json` on the document of each read
   of this list. While either of those holds reads true the planner opens no new attach for a standby need
   (`fn admit` in `failover/zone_loop/plan.rs`), and the operator hold also withholds an in-flight attach (`plan`,
   same file), so a role whose only candidates need a new attach under such a hold is not proven: wait for the
   hold to clear, by [RB-zone-hold](RB-zone-hold.md) for the operator hold, and read the list again before the
   retirement edit;
9. has headroom in a fresh report (`room` in `failover/standbys.rs`; a host with no fresh report has none):
   `headroom.recovery` reads room, and where the host has no live attach there, `headroom.attachments` reads room
   beyond what the host owes. It owes one attach for each role this list has given it: each role this list gives
   a host is one more attach charged against that gauge. It owes one more for each census reservation of another
   shard that names it and that its report does not yet list as a standby entry (`Census::pending`; read the
   census record `standbys#<zone number>`). A host with room for one more attach takes one role of the list.
