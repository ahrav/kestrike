# RB-host-replacement: replace or decommission a host

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 106 |
| Status | DRAFT |
| Outcome | The old host owns no shard, it reads `retired` in the directory, the shards it stood by for get new standbys once the loop's enrollment runs, and, in a replacement, its replacement is eligible capacity of the zone under a new host number: it reports and passes the planner's filters. The loop does not rebalance roles onto it: the new host takes standby roles as shards need them and owns a shard only behind a takeover or a handoff. So the procedure ends without waiting for it to take one. |
| Applies to / excludes | A planned replacement or decommission of one host. Excludes a host lost without notice (with hosts lost across partitions and `holds.zone_host` true, one shard can still name a standby lost earlier while another keeps its lost owner and shows `SelfSuspect` for its surviving standby; [RB-blocker](RB-blocker.md); a shard of single reach has none, and [step I1 of RB-blocker](RB-blocker.md#step-i1-read-the-owners-instance) takes it) and a volume replacement ([RB-correlated-hold](RB-correlated-hold.md)). Of a host lost without notice, this runbook holds the retirement alone: once no shard record names it owner or standby, [step 4](#step-4-retire-the-old-host) retires it by its part on a host lost with no drain. |
| Entry conditions | The host is reachable and serves. |
| Global abort | A step would remove a host from the directory, reuse a host number or an instance, or retire the host while a shard record names it owner, or while its owner or standby processes still run. |
| Required access | `{directory_file}` and the zone's directory lock `{directory_lock}` on `{reconciler_host}` (the edits of steps 1, 3 and 4); `{state_dir}`; `{report_viewer}`; `{store_read_role}`, with the scan of `{store_table}` that steps 1 and 4 run (the shard-record reads of step 1, through [RB-handoff](RB-handoff.md) step 5, and of steps 2 and 4, the active volume records of step 4, and the volume, census and replacement-receipt records of the capacity proof); `{config}` (for the capacity proof, its `standbys_per_host_max`, `owner.registrant_max`, `attach_stuck_us`, `enroll_stuck_us`, `report_period_us` and `fresh_periods`); the handoff command's access for step 2, and the controller's dispatch hold, the read of each command's decision and the readback of the gate's unreleased actions for step 1 (through [RB-handoff](RB-handoff.md) step 5) and step 4's precondition, as [RB-handoff](RB-handoff.md) and [RB-wave](RB-wave.md): `TBD - BLOCKS EXECUTION`; for step 4's stop of the old host, and for the start of its stopped instance in that step's Deviation, its instance control `{instance_control}` or control of its supervisor; `{ec2_read_role}` for the readback of the stop, for the volume's row ahead of that start, for step 3's read of the new instance, for the instance and attachment reads of the capacity proof (items 2, 7 and 8), for step 4's instance read of a host lost with no drain and for the Verification row's instance read. The stop itself: `TBD - BLOCKS EXECUTION`. For step 3, the hand-over of the host directory to each host agent of the zone and the reading of the version each agent holds: `TBD - BLOCKS EXECUTION`. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}`; `{approver}` approves steps 3 and 4. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED (step 3, a host number once listed stays used, and it writes keys; step 4, the host number's retirement); steps 1 and 2 REVERSIBLE |
| Execution ownership | `{oncall}` executes; `{approver}` observes steps 3 and 4. |
| Verification | No shard record names the old host owner; once enrollment runs, none names it standby and the census lists no entry for it (step 4 stops ahead of the retirement where an entry or a live attach of the old host stands beside a shard record of single reach, which the loop keeps); in a replacement, the new host reads `active` in `{directory_file}`, its instance reads running in `describe-instance-status` and `live` under `verdicts` equals the number of hosts of this zone that `{directory_file}` lists short of `retired` (item 2 of the capacity proof gives the count's scope and the reading where the equality fails), and its report is accepted under its key, names a build era at or above `MIN_ERA` and reads headroom; where enrollment gave it a role, its entry for that shard reads standby or serving. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned action. |
| Evidence | The directory versions and the shard records, in `{evidence_store}`. |

## What the code does

- A later directory is admitted only at a higher `version` of the same zone that lists every host the earlier one
  listed, each with the instance and zone it named before, and a retired host still retired (ONE-IDENTITY in
  `failover/zone_loop/directory.rs`). So a host is never removed, a replacement machine takes a new host number
  and instance, and a retired host cannot return. A refused reread leaves every shard `Unobserved` with source
  `Succession` (or `Directory` for a file that fails a check) until the file is one the loop admits.
- A host agent's detector holds at most its host bound of placed hosts (`DetectBounds::hosts`, which the
  detector's `Watch::check` holds a sync to). An agent refuses whole each sync whose placement is longer
  (`WatchRefusal::Placement`) and goes on under its last accepted sync for every shard, with no limit on its age.
  The placement is the zone's hosts that the directory lists short of `retired`, and each retired host that a
  shard record of the sync names owner or standby (`HostEntry::placed` in `failover/zone_loop/directory.rs`, read
  by `Agent::sync` in `host/agent.rs`). A retired host that no record names takes no place. So a zone does not
  reach the bound by replacing hosts for years: its placement is one host longer than its running hosts while a
  replacement's two hosts are both listed short of `retired`, from step 3's first edit to step 4's retirement. A
  host service builds each agent with a bound of at least the zone's hosts plus the replacements under way at one
  time. A zone of 12 hosts whose agents hold 12 refuses the draining entry of its first replacement, and one whose
  agents hold 13 takes one replacement at a time for good. No shipped binary builds a host agent, so the bound of a
  running agent reads `TBD - BLOCKS EXECUTION`.
- A directory lists at most 4,096 hosts (`MAX_HOSTS`, same file), and the retired hosts and the hosts of other
  zones that it lists count among them. Each replacement adds one host number, and a version that leaves a listed
  host out is refused by succession (`Departed`), so the count only grows while the loop runs. A file at the bound
  takes no further host: one host more fails the file's check (`refused: TooMany`) wherever the file is read, at a
  start, at a tick and in `check`. This runbook holds no step that takes a host out of the directory. The line
  that `check` prints for an admitted successor ends with the count, as `131 of at most 4096 hosts listed`, and so
  does the run's `admitted:` line for it.
- A `draining` host keeps its roles, and a survey that reads it `draining` starts no standby enrollment on it. A
  designation the loop planned on the survey before the drain edit can still name it standby in the tick that
  spans the edit; that role is recorded and escalated, and it keeps the drain open
  ([RB-handoff](RB-handoff.md) step 5). A later tick gives it no standby role (DRAIN-YIELDS in
  `failover/zone_loop/plan.rs`): step 1 states the rule. A
  `retired` host reads `Lost` from its retirement, which is a host loss (`host_evidence` in
  `failover/zone_loop/evidence.rs`). A shard it still owns at `E` above 0 then needs a fresh host where its record names no
  standby, or names one the loop reads lost: a standby with a lost verdict, with no live attach of the active
  volume, or with a live attach there that holds no enrolled pair (`need_of` in `failover/standbys.rs`). Where
  the record names a standby with an enrolled live attach that does not read lost, the loop needs nothing for
  the shard and enrolls no host for it: its recovery is left to that standby's takeover. A shard at `E = 0`,
  whose fresh first acquisition has not run, reads no need (`need` in `failover/standbys.rs`). A shard whose record
  states single reach (`Reach::Instance` or `Reach::Attached`) reads no need, and the flip
  (`Reconciler::flip_for`) refuses it with `SingleReach`, so it stays with the host. A `retired` directory row is no
  evidence that its disk is lost, for however long it stands. The end of the host's instance is, on `Instance` reach:
  a zone loop whose gate is open then replaces the disk ([RB-retirement](RB-retirement.md#a-single-reach-shard)).
- Once the production gate opens, the loop ends the host's live attaches outside the owner and standby roles, each
  attach whose enrolled pair the record holds once the record's owner serves (`end_deferred` in `failover/zone_loop/plan.rs`), releases its census entries by their recorded rule and enrolls new standbys (`Reconciler::end_attach`,
  `release`, `reserve`, `designate`). Beside a shard record of single reach the loop keeps both: `end_attach`
  and `release` refuse `SingleReach`, so the host's live attach of that shard's active volume stays live and its
  census entry stays listed. On this tree each of those steps takes `StandbyGate`, whose constructors compile
  in test builds and, under the lab cfg `kestrike_lab`, in a lab build, which no shipped binary is, so the
  reconciler service runs none of them: every expectation of the loop below reads
  `TBD - BLOCKS EXECUTION` here.

### Step 1: Drain the host

- **Effect:** REVERSIBLE
- **Precondition:** the entry conditions, and the precondition of [RB-handoff](RB-handoff.md) step 5, whose
  check 2 reads `zone_hold` false in `{directory_file}` under the lock ahead of the drain edit: under the
  operator's zone hold the gate admits no handoff from the drained host (step 2). No census
  entry of the host and no live attach of it stands beside a shard record of single reach, by the read of
  [step 4's precondition](#step-4-retire-the-old-host), which lists the shard records by the scan of
  [RB-orphan-cleanup step 2](RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records): where one does, stop here, ahead of the drain and of any
  added host number, and escalate to `{escalation_owner}` as that precondition states. Ahead of the drain look at
  step 4's last round of checks, one for each shard that the host owns now or has handed off ahead of this drain. Hold
  point 5 of the serving check over that whole round: the oldest seal that it needs can still be inside the age that
  the check admits at the stop, behind the later seals, the last reads of the records and the checks of the other
  shards. The seal intervals of different shards can overlap: do not sum them as a mandatory duration of the round.
  Where the site cannot show it, start no drain and
  escalate to `{escalation_owner}`.
- **Target proof:** the host's number and instance in `{directory_file}`, and the proof
  [editing the directory file](README.md#editing-the-directory-file) asks, in which the file's `zone` is
  `{zone_name}`'s number. Record the number and the instance: step 4 retires the host that this edit left
  `draining`, and `check` and `install` admit a retirement under `--retire <host>` alone for no other host.
- **Action:** follow [RB-handoff](RB-handoff.md) step 5: set the host `draining`. In a replacement, read the count that
  ends the first line of this edit's `check` ahead of its rename: at 4,096 step 3 can add no host, so stop here and
  escalate to `{escalation_owner}` with the line.
- **Expected invariant:** the host takes no new role, with two exceptions. A designation planned before the edit
  can give it a standby role in the tick that spans the edit; that step records and escalates the role, and the
  drain stays open while the record names the host standby. A later tick gives it none (DRAIN-YIELDS in
  `failover/zone_loop/plan.rs`): a census entry's host that the directory lists `draining` and the shard record,
  at `E` above 0, names neither owner nor standby takes no attach record, attach request or designation, and,
  for a shard record of shared reach, the
  plan ends its live attach of the active volume (`Zone::ends`). An attach whose enrolled pair the record holds is
  ended only once the record's owner reads live and its report entry reads serving at the record's tenure (`end_deferred`,
  same file): behind a handoff the new owner's restart preempts the old host's reservation on that live attach, and
  refuses `unfenced` where the entry ended first with no mark. Until then the attach stays live and the host
  yields the slot. Beside a record of single reach the attach
  stays live and the entry stays listed, which step 1's precondition stops for. A draining slot host whose attach takes no end
  yields its slot: where that end waits for the owner's service, where the entry binds no instance, or its recorded pair is under a key that is neither the
  entry's own nor a spent one, or where the host holds no live attach, the plan reads the host as failed for the
  slot, as a host that reads lost does (`drained` and `Zone::slot_failed`), and reserves the slot for another
  host, or for the live named standby alone where the loop does not read that standby silent; a named standby
  the loop reads silent (SILENT-STANDBY in `failover/zone_loop/plan.rs`) is no incumbent, and the slot then goes
  to another host the plan accepts; the attach stays live with no end from that rule. An attach with
  no enrolled pair that binds no instance is ended once it is in the planner's stuck set, with the instance
  `{directory_file}` lists for its host bound to it, where no attach or ended entry of the record binds that
  instance and the volume's attachment listing admits the directory's rows (`Zone::ends`;
  [RB-attach-slots](RB-attach-slots.md) states the refusal). At `E = 0` no host is
  designated: `Reconciler::designate` refuses a record with no attempt. The draining host the record already
  names standby keeps that role and its census entry while it holds a live attach. That step's later passes
  still record and escalate a standby role the host gained. And a standby role the host holds can become an
  owner role: a host reads its role from the volume and shard records and reads no directory state (`role` in
  `host/recover.rs`), so when that shard's owner is lost a nomination, or the takeover fence's mark of that owner,
  starts the draining host's takeover as it starts any named standby's. That step's later passes read the zone's shard records again, and step 2 hands off
  every shard the host came to own.
- **Timeout:** one tick.
- **Deviation:** as that step.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** set it `active` again.
- **Evidence:** the directory version.

### Step 2: Hand off every shard it owns

- **Effect:** REVERSIBLE
- **Precondition:** step 1, and ahead of each handoff the hold reading of [RB-handoff](RB-handoff.md) step 2:
  `zone_hold` false in the locked file and `holds.operator` false in a document at that file's version. Under
  the operator's zone hold the gate admits no new handoff, and refuses it `operator-hold` where its tick reaches
  that check. The drained host cannot stand by for a
  shard it hands off, so the moved shard's new standby needs a new attach, which the hold withholds, where no
  other eligible host holds a live attach of the active volume that a whole listing of the volume's attachments
  shows.
  Wait for the clear by [RB-zone-hold](RB-zone-hold.md), under the bound and escalation of RB-handoff step 2.
  Single reach: this handoff step is for a shard of shared reach (`Reach::Shared`); for a shard whose record states
  single reach (`Reach::Instance` or `Reach::Attached`), stop and escalate as [RB-blocker's single-reach
  stop](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one) states.
- **Target proof:** the shard records that name the host owner.
- **Action:** hand off each one with [RB-handoff](RB-handoff.md) steps 1 to 4, one at a time, step C1 among
  them: each moved shard answers at its target's address from its handoff on, and the old host takes no shard
  back, so each client process of a moved shard is started toward the target, or lists the target in its slot, or
  a second client process of its service stood ready toward it. What that start needs, what a client whose slot
  lists the target needs of its own host and of the target's, and which of it reads `TBD - BLOCKS EXECUTION`, stands
  in step C1; wait for the moved
  shard's new standby (its row `Protected`) and for the release of the moved shard's action, which needs every
  condition of [RB-handoff](RB-handoff.md) step 4, before the next handoff from the host: the gate refuses that handoff `busy` until the release, and `spacing` until `{wave_spacing_us}` has passed since the earlier handoff's admission and, where a gate opened anew first rebuilt behind that admission, since that rebuild (`Gate::check`).
  Until no shard record names the old host owner, and each shard that a handoff took from it has a record that
  names another host owner whose entry at the record's tenure reads `entries.recovery.outcome` `completed` and
  which passes [the serving check](README.md#the-serving-check), in the round that step 4 makes for its stop, an
  `Abandon` of its action or no `Abandon`, do not stop, start
  or reboot the old host's instance: the target
  of a handoff completes its recovery by preempting the old host's registration, and its restart refuses `unheld`
  and parks where a boot has ended that registration ([RB-handoff](RB-handoff.md) step 3). The start of an
  instance that is stopped already goes by [RB-handoff](RB-handoff.md) step 4's Deviation.
- **Expected invariant:** each moved shard keeps its volume and generation.
- **Timeout:** as that runbook.
- **Deviation:** a shard has no standby: it cannot be handed off until the loop's enrollment names one (behind
  `StandbyGate` on this tree); do not retire the host. A shard the old host owns whose record states single
  reach (`Reach::Instance` or `Reach::Attached`) cannot be handed off at all: the loop names no standby for it,
  and neither a standby's takeover nor a fresh host recovers it (What the code does); do not retire the host.
  A handoff from the old host stays unreleased past `{wave_progress_us}` while the old host still owns a shard: the
  gate refuses the next handoff from it, `busy` and then `halted`, and step 4 does not open while a record names the
  old host owner. Keep the instance running, since it serves each shard it still owns, and read proof 3 of
  [RB-wave](RB-wave.md) step 7 for the action, which needs no stop: the shard's record names another host owner at a
  tenure later than the action's, and that owner's entry at the record's tenure reads `entries.recovery.outcome`
  `completed` and passes [the serving check](README.md#the-serving-check). Where it holds, the action ends by that step's
  `Abandon`, and a halt that stands takes RB-wave steps 5 and 6. Where it does not hold, escalate to
  `{escalation_owner}` with the action's id, the shard records and the list of the shards the host still owns.
- **Retry or reconcile:** as that runbook.
- **Rollback or roll-forward:** a second handoff, which moves the shard to the standby its record then names
  and never to the drained host.
- **Evidence:** as that runbook.

### Step 3: Add the replacement host

- **Effect:** IRREVERSIBLE (the host number stays used for good: a later directory lists every host an earlier one
  listed, `Directory::succeeds`), TWO-PERSON-REQUIRED
- **Precondition:** a replacement; a decommission with no replacement skips this step. Step 1's read found no
  census entry and no live attach of the old host beside a shard record of single reach: where it found one, the
  procedure stopped ahead of this step, which adds a host number for good. The new machine has its
  instance, and `{key_custodian}` supplied its report and request keys; `{approver}` agrees.
  The host directory that the agents take lists, for the new host, the heartbeat key and the probe key that the
  new machine's agent seals under. The proof, by a digest of each key and never the key: `TBD - BLOCKS EXECUTION`
  (no command prints those digests). That proof covers the new host's two keys alone: the directory handed to
  every agent also lists each other host's keys, and no step here reads those back against the version in force. An accepted report shows the report key alone. An agent refuses a directory
  that lists other keys for its own host than the ones it seals under (`WatchRefusal::Miskeyed`, returned in
  `Outputs::refused` of `host/agent.rs`), so the new host's own agent shows a mismatch once it runs and that output
  is read, which reads `TBD - BLOCKS EXECUTION` on this tree.
  The host agents hold the new host's keys before the host can take a role. A running agent takes a host's two
  keys with the sync that brings the directory version that lists the host, with that version's placement, and at
  no other time (KEYS-WITH-PLACEMENT in `host/agent.rs`). This step therefore lists the host in two edits: first
  `draining`, a state in which it is listed and takes no new role, then `active`, once every running agent of the
  zone holds the first edit's version or a later published one that lists the new host as the first edit does. An
  agent on an earlier version does not place the new host: it refuses each
  heartbeat and each probe message of the new host by its sender, so the new host's probe requests get no answer
  there, and a sync whose records name the new host is refused there whole (`WatchRefusal::Placement`), which keeps
  that agent on the records, the placement and the keys of its last accepted sync, for every shard.
  This step is for a new host number, whose keys are new. A running host keeps its keys: a key change of a host
  that a version already lists has no overlap. From the first side's change to the second's, a changed heartbeat
  key makes that host read silent, and a changed probe key alone leaves its heartbeats admitted while its probe
  requests and replies fail their tag.
  Single reach: this replacement host and wait-for-enrollment step is for a shard of shared reach (`Reach::Shared`);
  for a shard whose record states single reach (`Reach::Instance` or `Reach::Attached`), stop and escalate as
  [RB-blocker's single-reach stop](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one) states.
- **Target proof:** first, ahead of the first edit, one read of the new instance at the provider:
  `aws ec2 describe-instances --profile {ec2_read_profile} --region {region} --instance-ids <instance id> --query "Reservations[].Instances[].{id:InstanceId,name:Tags[?Key=='Name']|[0].Value,zone:Placement.AvailabilityZone,partition:Placement.PartitionNumber}"`
  prints one row. Its `id` is the instance that the new host's row names and its `name` is the new machine's, so
  that the row carries the instance of no other workload. Its `zone` is `{zone_name}`, the zone that the row's
  `zone` numbers. Its `partition` is the placement partition that the row's `partition` stands for: these pages
  state no mapping of a directory's partition numbers to the provider's, so make the same read of the old host's
  instance where the new host takes its partition, or of the instance of a host that `{directory_file}` lists in
  the row's `partition`, and hold the two `partition` values equal. On a read that fails or prints another count
  of rows than one, and on a value that differs, make no edit and escalate to `{escalation_owner}`. Behind that
  read: a host number no directory version has listed, the new instance, and the proof
  [editing the directory file](README.md#editing-the-directory-file) asks, the file's `zone` as `{zone_name}`'s
  number among it, for each of the two edits. The first line of the first edit's `check` names the new host with
  its instance, its `zone` and its `partition`: hold each to the row that the read confirmed. Where the new
  host's `zone` is another than the file's, `check` still exits 0, since a file may list hosts of other zones,
  and prints a line of its own between its first line and the digest, for each edit, as
  `host 13 is added with zone 2, another zone than the directory file's zone 1`: behind such a line stop ahead of
  part 5.
- **Action:** in this order. First, ahead of the edit, count the zone's hosts that the candidate lists short of
  `retired`, and add each retired host of the zone that a shard record names owner or standby, by step 1's scan of
  the shard records. The sum is the placement that each host agent of the zone takes from the candidate. Where it
  is more than the host bound of an agent of the zone, stop and make no edit: that agent refuses the candidate and
  every later directory whose placement is as long (`WatchRefusal::Placement`), and it takes no record that names
  a new standby until a directory's placement fits its bound. The bound of each running agent reads
  `TBD - BLOCKS EXECUTION` (What the code does). Then add the host with its `instance`, `zone`, `partition`,
  `color` and `state` `draining`, its report key
  and its request key, as [editing the directory file](README.md#editing-the-directory-file) states. Choose its
  `partition` by [the partitions a zone needs](../../agents/reconciler.md#the-partitions-a-zone-needs): the old
  host's own partition gives the zone the shape it had, and another one is right only where it brings the zone
  to four partitions or more with two hosts in each. Ahead of the
  rename, read the last phrase of the first line that part 4's `check` prints, the count of the hosts that the
  candidate lists, as `2561 of at most 4096 hosts listed`. Where the count reads 2,560 or more, go on with the
  edit and open an escalation to `{escalation_owner}` with the line, or add the line to the one that stands for
  this directory: the directory's host numbers run out, and this runbook holds no step that frees one. The count
  2,560 is assumed. It is the bound less the host numbers that a fleet adds in 90 days where it lists 512 hosts
  and replaces each once in 30 days: 4,096 less three times 512. A fleet that adds more host numbers in 30 days
  opens the escalation from the bound less three times that number. No program takes a retired host out of
  the directory, so the zone's or the fleet's new directory is planned in the quarter in which the count
  passes the mark: a new run of the loop compares its first file with none and admits any file of its
  zone that passes the directory file's checks, and `check` and `install` refuse a candidate that leaves out a host of the
  file they compare it with (`Departed`). Second, hand
  the host directory of that published version, which lists the new host with its heartbeat key and its probe key,
  to every running host agent of the zone and to the new host's agent: `TBD - BLOCKS EXECUTION` (the composition
  that ships a host agent hands the directory in with the records of each sync; an agent fetches none). Third,
  read, for each of those agents and in its current boot, that it accepted a sync at that version or at a later
  published one: `TBD - BLOCKS EXECUTION`. A later version counts where, read under the directory lock, it still
  lists the new host `draining` with the instance, the partition and the keys of the first edit: another edit
  between the two, as a zone hold's, raises the version, and an agent that took the later one never shows the
  earlier. No reading exists on this tree: no shipped binary runs a host agent, an agent keeps the
  version of its last accepted sync in memory alone, and no field of a host report or of `status.json` carries it.
  Fourth, right behind that read, set the host `active` by a second edit of the directory file. Make the read
  again behind that edit: an agent that restarted between the read and the edit holds no version, and an agent
  that then holds an earlier version than the second edit's is handed the current one ahead of any other act.
- **Expected invariant:** behind each edit, the next document's `directory_version` reads that edit's version. Behind
  the first one the ticket `host-silent` fires for the new host, since the loop stamps no advance on a host's first
  report, and ends on the status that reads its second. Between the two edits the host reads `draining` and enrollment
  gives it no role. The agents take published versions alone, so each version an agent holds was published. Behind an
  edit, an agent that has not synced since holds an earlier published version.
- **Timeout:** one tick for each edit. The wait for the agents between the edits: `TBD - BLOCKS EXECUTION`.
- **Deviation:** a refusal of an edit: follow the README's rule. A `partition` that the first edit wrote wrong is
  corrected by one more edit, which is admitted, and a standby role that the correction puts into its owner's
  partition stays where it is, its shard `Protected` with no blocker: the retirement of the new host moves that
  role, and the instance is spent with the number. `refused: TooMany` where the directory lists 4,096 hosts: no
  edit adds a host. Stop, take no step 4, leave the old host `draining`, and escalate to `{escalation_owner}` with
  the line: that escalation decides whether step 1's rollback sets the host `active` again. An agent is not shown to hold the first edit's
  version or a later one that counts, because it lags, started or restarted since the read, or refused the sync:
  do not make the second edit. An acceptance counts for the boot that made it, and a restarted agent holds no version until its first
  accepted sync. An agent that refuses a sync keeps the records, the placement, the keys and the version of its
  last accepted sync, with no limit on their age, and its heartbeats go on to that placement. It refuses a
  directory of a lower version than the one in force, one that names the version in force with another
  placement or other keys, one that lists other keys for its own host than its own, and one whose placement is longer than its host bound,
  each whole. Under a
  refused sync and under a store outage at that host the agent takes no new record, so the two read alike in what
  the host does. The refusal that the agent's turn returns
  (`Outputs::refused` in `host/agent.rs`) is the one reading that tells a wrong directory at one host from a store
  outage there, and its reading reads `TBD - BLOCKS EXECUTION`: no shipped binary runs the agent or prints that
  output. A lagging agent takes the next published version at its next sync: hand it the directory file's current
  version, never a lower one and never other content under a version it holds. An agent past its host bound takes
  none of them until a directory's placement fits its bound or the agent is built again with a larger one. A
  refusal by its sender is no sign of an earlier version by itself: an agent of the current version returns it for
  each heartbeat of a listed host that no shard record names.
- **Retry or reconcile:** the second edit may follow a repeated read of the agents. The first edit does not repeat.
- **Rollback or roll-forward:** none for the number: it stays used, and retirement does not restore the earlier
  directory. A person who stops between the two edits makes no further edit of this step: the new host stays
  listed `draining`, where it takes no role, and one edit of step 4 sets it `retired`. That edit takes `--retire <host>`
  alone, since the file lists the host `draining`. To take the new host out, treat it as the host this procedure retires: set it `draining` (step 1),
  hand off what it owns (step 2) and retire it by step 4, with its stop and its second read. There is no shorter
  way: the host is `active` from this step's second edit, so enrollment can give it a role at any tick, and a
  read that shows no role now does not hold until the directory edit. Between the two edits the host is
  `draining` and holds no role, and step 4 retires it from there.
- **Evidence:** both versions, the count of listed hosts that `check` printed, and a SHA-256 of each key, never the
  key; the reply of the read of the new instance and of the instance its partition was held to;
  the list of the zone's running agents with
  the reading of each, once one exists.

### Step 4: Retire the old host

- **Effect:** IRREVERSIBLE (the host number is retired for good), TWO-PERSON-REQUIRED
- **Precondition:** step 2 left no shard record naming the old host owner; `{approver}` checked the reads. No
  census entry of the old host and no live attach of it stands beside a shard record of single reach
  (`Reach::Instance` or `Reach::Attached`), and the old host owns no shard whose record states single reach: read
  the census `standbys#<zone number>`, the shard record
  `shard#<shard>` of each entry that names the old host, every shard record that names the old host owner, and the active volume record of each shard whose record
  states single reach ([reading a store record](README.md#reading-a-store-record)). Find the shard records that
  name the old host owner by reading every shard record of the store table: list the keys that begin `shard#`
  from the table itself, to its last page, with the scan of
  [RB-orphan-cleanup step 2](RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records), run as that
  step writes it. Where such an entry, attach or owned shard stands, or the scan fails or its output is cut
  short, stop here,
  ahead of the stop of the host's processes and the directory edit, and escalate to `{escalation_owner}` with the
  census entry, the shard record and the volume record: the loop releases no such entry and ends no such attach,
  and the retirement cannot be undone. This read repeats step 1's as this step's fresh proof. In a
  replacement, the replacement host reads live and reports capacity before this step's stop: its reports issued
  after step 3 are accepted under the report key step 3 wrote
  ([reading a host report](README.md#reading-a-host-report)). Its verdict reads live, read as item 2 of
  [the capacity proof](#the-capacity-proof-of-step-4) reads it: a host's first accepted report sets the loop's
  baseline only, and its verdict turns live on a later report of a higher sequence inside the fresh window,
  beside an instance the control plane lists running (`host_evidence` in `failover/zone_loop/evidence.rs`). Its
  report names a build era at or above `MIN_ERA`, and its `headroom.recovery` and `headroom.attachments` read
  room. Until then the old host stays, since neither the directory's version nor one accepted report shows that
  the new host can take a role. In a decommission with no replacement, step 3 is skipped and `{approver}` records
  the capacity decision in its place. In both cases
  [the capacity proof](#the-capacity-proof-of-step-4) holds for each standby role the old host leaves, over the
  zone's remaining hosts, the replacement among them, and for a shard with an incumbent over that host alone. A
  role with no host that passes it, or whose incumbent does not pass it, keeps the retirement
  blocked, in a replacement as in a decommission. No handoff targets the old host: the
  deploy gate holds no unreleased handoff whose target is the old host (the readback of the gate's actions:
  `TBD - BLOCKS EXECUTION`), none that was abandoned lacks its accounts
  ([RB-emergency-stop](RB-emergency-stop.md) step 4), and the controller sends none for a shard whose record names
  the old host standby until enrollment has replaced it. The controller's hold that keeps such handoffs unsent,
  and its readback: `TBD - BLOCKS EXECUTION`; the gate accepts a `draining` target and refuses none. Every handoff
  command the controller sent has its decision read before this step's stop: a command with no decision read
  still waits in the loop's queue (`ZoneLoop::command` in `failover/zone_loop/deploy.rs`), the readback of the
  gate's unreleased actions does not list it, and a later tick that still reads the old host's report fresh can
  admit it toward the old host. A transfer request still in transit lets the shard's owner commit a record that
  names the old host owner after this step's last read, and a `draining` host stays a transfer's target. For each
  shard whose record names the old host standby, its owner serves. The directory edit does not end that role: a
  host reads its role from the shard record (`host/recover.rs`), so while the old host's processes run it stays the
  named standby. Its takeover commits only behind the zone loop's fence mark of the owner: a detach event of the
  owner's host with no instance, behind the owner's ended entry on the shard's active volume record, and only while
  every other host of that record but the standby reads gone or marked as well. The loop starts
  a fence, the end of the owner's live attach, only behind a nomination of a standby it reads live (`Zone::fences` in
  `failover/zone_loop/plan.rs`): before the edit, while the loop reads the old host live, a nomination can start a
  fence and the takeover can commit behind its mark, which makes the retired host an owner. Once the host reads
  `retired`, the loop reads it lost (`host_evidence` in `failover/zone_loop/evidence.rs`) and starts no new fence
  behind it. A fence whose end the loop already wrote still runs to its mark (`Zone::fences`, its `Ended` arm, reads
  no standby's verdict), the retirement removes no mark already written, and behind that mark the old host's takeover
  commits once no other host of the record holds a live attach or an unmarked ended entry. So the old host's takeover
  is sure to refuse `Unfenced` at step 1 with no write (`Check::Unfenced` of `Takeover::run` in
  `failover/takeover.rs`) only for a
  shard whose owner's latest entry on the active volume record is a live attach, with no ended entry and no mark:
  another host's live or unmarked entry refuses it too, and the loop can end and mark that entry at any tick.
  The target proof and the read after the stop read the active volume record of each shard whose record names the
  old host standby for that entry. Where the owner's latest entry reads ended or marked, do not retire the host. If this
  is the read ahead of the stop, make no stop and escalate to `{escalation_owner}` with the shard record and the volume
  record. If the processes have already been stopped, keep them stopped until the loop has enrolled another standby for
  that shard or the takeover has settled, and
  escalate to `{escalation_owner}` with the same records. The role ends when
  the loop reads that standby lost and enrolls another (`need_of`, `Need::Standby`; `TBD - BLOCKS EXECUTION` on this
  tree, behind `StandbyGate`). So this step stops the old host's processes before the edit, and each such shard then
  runs without a standby that can act until that enrollment; record the list and watch its rows.
- **Target proof:** a fresh read of every shard record of the zone, their keys listed by the scan of
  [RB-orphan-cleanup step 2](RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records), a read of the
  active volume record of each shard whose record names the old host standby
  ([reading a store record](README.md#reading-a-store-record)), in which the owner's latest entry is a live attach
  with no ended entry and no mark, and the proof
  [editing the directory file](README.md#editing-the-directory-file) asks, in which the file's `zone` is
  `{zone_name}`'s number. The old host's number and instance are the ones that step 1 recorded, and
  `{directory_file}` lists that host `draining`: read all three in the file under the lock, ahead of part 3.
- **Action:** stop the old host's owner and standby processes and keep them stopped, by stopping its instance or
  disabling their supervisor, which otherwise reruns them. The stop waits on one read for each shard that a handoff
  took from the old host, by step 2, by the drain of [RB-handoff](RB-handoff.md) step 5 or by an earlier handoff,
  whatever ended its action: the shard's record names another host owner, and that owner's entry at the
  record's tenure reads `entries.recovery.outcome` `completed` and passes
  [the serving check](README.md#the-serving-check).
  `entries.served` is no part of this read. That owner has then preempted the old
  host's registration. The check behind a handoff of this drain has to have passed by the deadline that the handoff recorded
  ([RB-handoff](RB-handoff.md) step 4, Timeout): a shard that lacks it holds the stop, so escalate it to
  `{escalation_owner}`. For an earlier handoff whose required read cannot be established, keep the host running and
  escalate before the gate wait. Then read `gate.unreleased` beside `gate.rebuilt` in
  `status.json` ([reading the reconciler status](README.md#reading-the-reconciler-status)): zero beside true shows
  that the gate holds no unreleased action. On another reading wait `{wave_progress_us}` for the release. Behind
  that wait the stop goes ahead only where the gate's action list, or the controller's action log where `gate` reads
  `null`, shows no unreleased handoff whose target is the old host, as the Precondition asks: a count above zero
  does not show that. Where a handoff's action stays unreleased, proof 3 of [RB-wave](RB-wave.md) step 7, taken whole,
  can hold for it with no stop, and proof 1 only behind a stop of the instance, not of its supervisor
  alone. Behind the gate's wait make the read of each of those shards again, in one round for all of them: a pair
  from ahead of the wait, or from the handoff itself, can be older at the stop than the age that the serving check
  admits. The shards are read one behind the other. Set the round's deadline when the round begins, by the shards
  that it checks: `{recovery_wait}` once for each, one of an earlier handoff and one that the host took over during
  the drain included. That deadline is the longest that the round may take. Ahead of the round hold point 5 of the
  serving check over all of these shards once more, as step 1 did: where the site cannot show it, keep the host
  running and escalate to `{escalation_owner}`.
  The stop rests on the last round alone. A shard that does not pass in it holds the stop: escalate it to
  `{escalation_owner}` with the record and the entries read.
  Right ahead of the stop, make the Target proof's reads again, since a standby role of the old host can have
  become an owner role in the wait: where a record names the old host owner, make no stop and go back to step 2.
  Then compare each moved shard's owner, active volume, `g` and `E` with its pair, and measure the age of each pair at
  the stop, by point 5 of the serving check. Where one differs or is older than
  the check admits, make no stop and take the round once again, with a deadline of its own and these reads behind it.
  Where the second round ends so too, keep the host running and escalate to `{escalation_owner}`.
  The stop ends new nominations of the old host. The loop
  can still start a fence of an owner from the last report it holds for the host, or from a survey it already
  admitted: the host agent keeps sealing the process's last status for `STALE_US` (3 s) after it arrives
  (`Agent::seal` in `host/agent.rs`), and actuation takes an admitted survey for up to one tick. So once the exit is
  confirmed, wait before the read after the stop, and count the wait in the loop's own ticks, since a tick that ran
  over can read the host's last report for the first time long behind its seal. The wait counts from the last report
  that can carry the nomination. Where the instance stop ended the agent too, that report left before the exit, so
  count from the exit. Where the host agent keeps running, that report can leave up to `STALE_US` plus one report
  period (`report_period_us` of `{config}`) behind the exit, so count from that time. At that time read `tick` of
  `status.json`. The tick two numbers above it is the first that surely started behind the last report. The service
  replaces `status.json` at each publication, so you can miss that tick's document: take the first document you read
  of the same run whose `tick` is at least two above the number you read, and record its `observed_us`. Then wait for
  the document of a later tick of the same run whose `observed_us` is
  more than the full fresh window above the recorded one: `report_period_us` times `fresh_periods` of `{config}`, 3
  periods where the file states none. The run's first line prints that window in microseconds as `windows: fresh=`.
  Two whole ticks of the service then stand behind the last report: by the first the loop read it, and by the second
  the loop no longer reads the host live on it and has left every survey that did. The fresh window counts in both
  cases, also while the agent keeps running, since its later publications can fail. Where the documents are of two
  runs, start the count again in the new run. The wait rests on a report source whose read returns the newest sealed
  report ([RB-activation step 4](RB-activation.md#step-4-the-service-has-a-report-source)). A fence the loop started
  before that wait ends runs on to its mark, which the read after the wait shows. The end of the owner's attach that
  starts a fence is a store write, and one whose reply the loop never read can still commit behind the read after
  the wait;
  no read bounds that delay. So read `part.store.outcomes.unknown` in `status.json`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)) before the stop and again behind the
  wait, in two documents of one run of the service. The count is the zone's and names no write. Where it rose, or the
  two documents are of two runs, wait one more fresh window and take the read after the stop again. In every case
  read the owner's latest entry on those volume records once more right before the directory edit, and once behind
  it. Use a stop that a start undoes: do not terminate the
  instance before this step's read after the stop is clean and the host reads `retired`. The stop:
  `TBD - BLOCKS EXECUTION` (no owner process or supervisor ships on this tree). Confirm that they have exited:
  for a stopped instance, it reads stopped in
  `aws ec2 describe-instance-status --profile {ec2_read_profile} --region {region} --include-all-instances --instance-ids <instance id>`
  and
  `aws ec2 describe-instances --profile {ec2_read_profile} --region {region} --instance-ids <instance id> --query 'Reservations[].Instances[].HibernationOptions.Configured'`
  reads `false`, since a hibernated instance keeps its processes and resumes them at its start; for a disabled
  supervisor, its own status once one ships. Then wait as above, and read every shard record of the zone again,
  strongly consistent, and the active volume record of each shard whose record names the old host standby: a
  takeover the old host committed between the target proof's read and its processes' stop shows only in the shard
  records, and a fence of the owner that the loop started before the wait ended shows only in the volume record, as an
  ended entry or a mark of the owner. With no record naming the old host owner, and the owner's latest entry on each
  such volume record a live attach with no ended entry and no mark, set the old host `retired` as
  [editing the directory file](README.md#editing-the-directory-file) states, with `--retire <host>` in parts 4 and
  5 and no `--lost`: step 1 left the host `draining`, so the first line of part 4 reads
  `host <host> state draining -> retired`. Both parts refuse, by name, the retirement of a host that the file does
  not list `draining`. Behind that refusal stop: the edit and `--retire` carry another host's number, as that of a
  host that serves, or step 1's edit drained another host than the one its evidence names, or the drain was set
  back. Read the number again from step 1's evidence, and give no `--lost`
  to pass the refusal. Where step 1 drained another host, take step 1's rollback for that host and then step 1
  for the right one.
  `install` keeps a copy of the
  former file at each edit and removes none: behind the edit, remove the kept copies of `{directory_file}`
  that are older than a quarter, a span this runbook assumes, but for each one whose digest a repair may still name, the copy of the
  content that the running loop last admitted among them.
  **A host lost with no drain.** [RB-wave](RB-wave.md) step 4 sends here a host that reads lost and that
  `{directory_file}` still lists `active`, once no shard record names it owner or standby. Its retirement takes
  this step's Precondition and Target proof, less the read of `draining`, and makes no stop. Ahead of the edit
  read the instance that `{directory_file}` lists for the host's number:
  `aws ec2 describe-instances --profile {ec2_read_profile} --region {region} --instance-ids <instance id> --query 'Reservations[].Instances[].State.Name'`
  prints `terminated`. Only behind that read give parts 4 and 5 `--lost <host>` beside `--retire <host>`, and go
  on from part 4 only where its first line reads
  ``host <host> is retired with no drain under `--lost <host>`, the word for a host whose instance <instance id> reads terminated``
  with the instance that the read named. An instance in any other state can run the host's processes again, and a
  read that fails or lists no such instance shows no end: give no `--lost`, set the host `draining` by step 1's
  edit under that step's Target proof, and retire it from `draining` by this step.
- **Expected invariant:** the ticket `host-silent` fires for the old host one fresh window behind a stop that ends its
  reports, and ends on the first status behind the retirement. The old host reads `Lost`; no shard is left without an
  owner, and no later read of a shard record names the old host owner. Its processes stay stopped: started again while
  a shard record still names the host standby, their takeover on a nomination refuses `Unfenced` where the owner's
  latest entry on the active volume record is a live attach with no ended entry and no mark, since the loop reads a
  retired host lost and starts no fence behind it, and the shard keeps a standby that cannot act until the loop
  enrolls another. A fence whose end the loop wrote before the retirement still runs to its mark, and behind that mark
  and those of the record's other displaced hosts their takeover commits and makes the retired host an owner, so this
  step retires no host whose volume reads show such an entry. Once the production gate opens, the loop ends the host's
  remaining live attaches outside the owner and standby roles, an attach whose enrolled pair the record holds only
  once the record's owner serves (`end_deferred` in `failover/zone_loop/plan.rs`; `TBD - BLOCKS EXECUTION` on this
  tree).
- **Timeout:** the wait above, then the reads of the Action, then the reclaim times of [RB-attach-slots](RB-attach-slots.md).
- **Deviation:** The directory edit is refused (a document that counts reads `refused` under
  `directory_read.outcome`; one that reads `unread` takes that rule's escalation and no restore): apply the
  README's repair of a refused edit. Only where that rule restored the previous content, and a later document
  that counts reads `admitted` with the restored `version`,
  start the old host's processes again,
  which the reversible stop allows, and enter this step again. Hold `{directory_lock}` from the restore through
  that start, in place of the release of part 6. A lost lock or a lost shell ends the proof of that admission: take
  the lock again, and under it repeat the reading. Go on only where both replies read `active` with one
  `InvocationID`, `run.invocation` equals it, `run.directory` reads `{directory_file}`, and `directory_read` reads
  `admitted` with the `version` that the file holds. Read the host's `state` in that file, the one that this run
  admits, and start nothing where it reads `retired`. Release `{directory_lock}` by part 6 once that start is made.
  Where this proof stops ahead of the start, start nothing, release the lock by part 6 and escalate to
  `{escalation_owner}` with the readings.
  The lock holds off the operators who take it and no other writer. Started again, the host is the named standby, and
  behind a mark of a fence the loop started before the stop, or behind its own nomination after the start, its
  takeover commits and makes it an owner: hand each such shard off by step 2 before this step again. On every other
  outcome of the rule keep the processes stopped, and wait or escalate as the rule states: with no restore
  made, the new directory file stands; with a restore renamed and no such document, the restored file is on
  disk and its admission is not shown, so escalate with the `version` on disk. While they stay
  stopped, each shard that names the host standby runs without a standby that can act, and so it does once the host
  reads `retired`: its takeovers refuse `Unfenced` where the owner's latest entry on the active volume record is a
  live attach with no ended entry and no mark, until the loop enrolls another standby, and behind an ended entry or a
  mark they commit once the processes start. The read after the stop shows an ended entry or a mark of the owner on
  the active volume record of a shard that names the old host standby: do not retire the host, keep its processes
  stopped until the loop has enrolled another standby for that shard or the takeover has settled, and escalate to
  `{escalation_owner}` with the shard record and the volume record. The read behind the directory edit shows such an
  entry: an end of the owner's attach committed late, and the retirement stands. Keep the old host's processes stopped
  for good, since behind the mark their takeover would commit, and escalate with the same two records. The read after the stop names the old host owner of a shard: do
  not retire it. Retired, the loop would read that owner lost: the shard's recovery is then its named standby's
  takeover or, where the record names no standby or one the loop reads lost, a fresh host the loop has to enroll
  (`need-fresh`). For a shard whose record states single reach neither comes: the loop reads no need for it,
  the flip refuses it, and the retired row is no evidence of a lost disk, so that shard would have no owner that can act
  for as long as the instance stands; do not retire the host. Once the host reads `retired`, the state of such a shard's row reads as it read before the edit, under the
  warm-up hold and outside it, and the row carries the blocker `OwnerRetired`, unless an earlier rule names
  another one ([RB-shard-unserved](RB-shard-unserved.md) step 2). `part.blockers["owner-retired"]` counts the
  zone's rows with it, and no row of the catalog reads that count. `part.needs.fresh` counts shards of shared
  reach alone. So the record reads of the Target proof are the proof ahead of the edit, and that count shows
  behind it a shard that they missed. Where the stop was the supervisor's, undo it so that
  the host's processes start again, hand the shard off by step 2 and repeat
  this step; a shard that names the host standby over an ended entry or a mark of its owner lets the started
  host's takeover commit there as well, so hand that shard off by step 2 too. Where the stop was the instance's and
  the record states shared reach, the instance's start is the shard's way back, behind three reads: the shard
  record still names the old host owner; in the record of the shard's active volume the old host's latest
  `event:` line reads the kind `attach`; and
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <volume id>` lists the
  old host's instance under `Attachments` with
  `State` `attached`. The start waits while another shard
  holds it: one that moved off the stopped host and whose new owner does not serve yet, or one of `Instance`
  reach that the host owns, as [RB-handoff](RB-handoff.md#step-4-verify-the-target-serves) step 4's Deviation
  states.
  Where the three hold, start the instance so that the host's processes start again. The
  boot returns the volume's controller to the kernel's driver, so the owner's restart waits for the bind: the
  unit of [the bind at boot](RB-bind-volume.md#the-bind-at-boot) makes it for the one state directory that it
  serves, where it is enabled and its run exits 0; a person makes every other bind as that section states, with
  the owner's service stopped until the bind has returned. A restart ahead of the bind refuses `driver` and
  holds, the next
  one behind it goes on, and that hold is no fault of the device. The owner's restart then meets its own
  registration as the holder or, where a takeover by this host or a transfer to it stopped ahead of its preempt,
  the earlier owner's, which it preempts; it takes the next tenure by its own bump and opens warm, as
  [RB-handoff](RB-handoff.md) step 4's Deviation states with the reading it rests on: four stops and starts of a
  holder's instance on one volume, under the cache's own driver
  ([the row REGISTRATION-END](../../storage-assumptions.md#the-assumptions)). Then hand the shard off by step 2
  and repeat this step, as behind the supervisor's stop. An owner's restart that reads nobody holding behind the
  start parks, with no code that opens the shard: follow
  [RB-blocker](RB-blocker.md#a-restart-that-finds-nobody-holding). Where the owner does not pass [the serving check](README.md#the-serving-check)
  behind the start, make the first two reads again: where the host's latest `event:` line reads another kind
  than `attach`, the attach ended: record that end. It does not show whether it came ahead of the restart or behind it,
  and only the restart's own evidence shows that it parked. The standby's
  takeover is the way in either case. Where one of
  the three reads fails, leave the
  instance stopped. The loop reads the stopped host lost once its stop has stood
  for the dwell and its reports are silent, and the shard's recovery is the takeover of the standby its record
  names or, where it names none or one that reads lost, of a fresh host (`need-fresh`, behind `StandbyGate` on this
  tree). Escalate to
  `{escalation_owner}` with the shard record and the volume record, and with the old host's last accepted report:
  only an entry for the shard that read `completed` and `serving` at the record's tenure shows that this host held
  the reservation. Repeat this step once no record names the
  old host owner. A shard of single reach on the stopped instance goes by
  [step I1 of RB-blocker](RB-blocker.md#step-i1-read-the-owners-instance). A host whose instance reads terminated cannot start again: its shard has a lost owner, which its
  standby's takeover or a fresh host recovers; follow [RB-blocker](RB-blocker.md) for that shard and retire the
  host only once no record names it owner: step 1 left it `draining`, so its retirement takes `--retire <host>`
  and no `--lost`. A shard of single reach on such a host has neither: take it by
  [step I1 of RB-blocker](RB-blocker.md#step-i1-read-the-owners-instance).
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none for the number; the machine may return under a new number.
- **Evidence:** the version and the record reads; for a host retired under `--lost`, the reply of the instance read
  and the first line of part 4.

## The capacity proof of step 4

`TBD - BLOCKS EXECUTION`: a pass of this list does not show that the planner, which serves its queue in
its own order and gives each shard the first host of its own ranking, finds a host for each role.

Step 4 retires the old host only when, for each standby role the old host leaves, a remaining host passes every
filter the planner applies to a standby candidate (`Zone::choose` in `failover/zone_loop/plan.rs`), in the
planner's order. For a shard with an incumbent that host is its incumbent and no other, as stated ahead of the
list. While the old host stands by, the planner needs nothing for the shard and designates no host, so
only this list shows a bound before the edit; the enrollment that proves it afterwards reads
`TBD - BLOCKS EXECUTION` on this tree, behind `StandbyGate`. The zone's counts (`cap`, `census` and the shard rows
of `status.json`) do not show it alone, and neither does a report that was only read. Read the list on a document
whose four `complete` flags read true and on which no shard row reads `Unobserved`: each shard the tick left unread
counts against every host's role room (`Zone::fits` in `failover/zone_loop/plan.rs`). A shard that holds a census
slot and no shard record is unread while the store answered its read, so it leaves `complete.store` true and
shows only as its row, `Unobserved` with the blocker `StoreUnavailable` (`ShardView::unread` in
`failover/zone_loop/observe.rs`). Read it on a
document whose `holds.warm_up` reads false: the hold is the zone's, and while it reads true the plan takes no
step at all, a reservation and a designation included (`plan` in `failover/zone_loop/plan.rs`), so no role is
proven under it for any candidate, with a live attach or without one. Wait for it to clear by the
`warm-up-unended` row of the control-plane guide ([RB-route-control-plane](RB-route-control-plane.md)). Read the
list again right before the edit, on the latest document of the running reconciler, which item 9 of the list
tells from an earlier run's, and under the directory lock: the loop keeps enrolling
while the proof is read, and a reservation it gives a named host since then is charged like the others. Between
that last read and the edit, nothing on this tree holds that capacity for the retiring host's shards; a
reservation that lands in that gap leaves the shard `NoCandidate` after the retirement, and
[RB-blocker](RB-blocker.md) names its blocker.

Find the shard's incumbent before the list. The planner gives a shard that has an incumbent to that host alone
(`Zone::incumbent` in `failover/zone_loop/plan.rs`): prove that host by the list and count no other host for the
shard. A role whose incumbent fails an item is not proven, whatever other host passes: a device-failure hold on
the incumbent, a verdict of it that reads `Unknown` or `Conflict`, or a doubt whether the plan ends its attach
gives the role to no other host. Read the incumbent as the planner reads it after the retirement, with the old
host lost. It is the host of the shard's census entry, unless that host is the shard's owner or has failed for
the slot: it reads lost, its own entries close its attach of the active volume (`OwnEntry` of item 7), it yields
the slot as a draining or retired host does (step 1), or the plan ends its live attach of the active volume
(`Zone::slot_failed` and `Zone::ends`). Where you cannot show that the entry's host has failed, it is the
incumbent. Behind an entry of the owner or of a failed host, and with no census entry, the incumbent is the
standby the shard record names, where that host holds a live attach of the active volume and does not read lost.
Three items read otherwise for an incumbent (`Zone::choose`). Item 4 does not apply to it: the planner tries the
incumbent in any partition and color. And for an incumbent that the shard record names standby, item 3 does not
apply (`Zone::stuck`) and item 1 also passes where the directory reads the host `draining`. A shard with no
incumbent takes any host that passes items 1 to 9 as written.

For the shard of each role, the named host:

1. reads `active` in `{directory_file}`;
2. has a live verdict and is not the shard's owner. The planner counts a host only on a live verdict: a report
   that advanced within the loop's freshness bound beside an instance the control plane lists running
   (`host_evidence` in `failover/zone_loop/evidence.rs`). A fresh report beside a stopped instance reads
   `Conflict`, and a report gone stale beside an instance that is down or impaired reads `Lost`. `status.json`
   gives the verdicts as counts (`verdicts`), not by host, and a count of `conflict` and `unknown` at 0 does not
   show it, since a lost host is in neither. The counts cover the hosts whose `zone` in `{directory_file}` is the
   file's own, a retired one as lost, and no host the file lists for another zone (`Directory::zone_hosts` in
   `failover/zone_loop/directory.rs`). The reading that does: `live` under `verdicts` equals the number of hosts
   of this zone that `{directory_file}` lists short of `retired`, so
   every such host, this one included, reads live. On the read right before the edit the old host is stopped and
   still `draining`, so it is one of those hosts: a tick that lists its instance stopping or stopped reads it
   `Conflict`, `Unknown` or `Lost`, never live, the equality then fails, and this host's own inputs are the
   reading there. Where the equality fails, for the stopped old host or for another host that is down, read this
   host's own inputs instead. The two newest reports the reconciler accepted from it
   ([reading a host report](README.md#reading-a-host-report)), both since the reconciler's own last start and
   under the report key the directory holds for it now, are of one boot and the later carries the higher
   sequence, and the reconciler took that one in no longer before the document's tick than the loop's fresh
   window (`report_period_us` times `fresh_periods` of `{config}`, 3 periods when the file leaves the default):
   the first report after a start of the reconciler, or after a change of the host's report key, sets a baseline
   only, and an advance older than the window gives no live verdict. Beside them its instance reads running and
   its status checks pass in
   `aws ec2 describe-instance-status --profile {ec2_read_profile} --region {region} --instance-ids <instance id>`.
   Its last accepted report also holds no entry for the shard and its active volume whose `entries.serving`
   reads `pre-boundary`, `recovering` or `serving` (DEPOSED-WAITS and `Zone::unwithdrawn` in
   `failover/zone_loop/plan.rs`). Such an entry is an owner process's whose serving machine stands, and the
   shard record names another owner: a takeover or a handoff deposed the host from the shard, and the report
   was sealed before the host's process withdrew from the tenure it lost. That report reads the host live for
   the fresh window, also where the host stopped while its instance still lists running. While it is the
   host's last accepted report, the planner reserves the shard's census entry for this host on no tick,
   whether or not the host is the shard's incumbent. A census entry at the shard record's target that already
   names the host takes no step while that report stands (`Zone::enroll`): the plan holds no attach record,
   attach request or designation of the host, and the shard row reads `Enrolling`, with `NoEligibleHost` where
   no earlier blocker of the plan stands. Where the volume record closes the host's attach the row reads
   `Closed` with `AttachClosed`, and on a full volume the capacity end for the host's new attach waits
   (`Zone::crowded`). While the shard stands without a protecting standby, a host whose live attach of the
   active volume holds an enrolled pair also waits for an advance of its own report that counts
   (`Zone::undated`). The rule dates the report against the later of two surveys, the first that read the
   shard so and the first that read the shard's present tenure, its owner at its attempt: an advance counts
   where the loop stamps it in
   that survey, or behind it after a read of the host's report source that answered at or behind that survey.
   A read answers with a
   report the loop accepts, with the same report again or with no publication; a failed read, a refused
   report and a replay are no answer. Behind a takeover or a handoff that is the first survey that
   reads the new shard record, whether or not the shard row held an `exposure_us` ahead of it: a report that
   advanced ahead of it shows the host under the tenure it
   lost, whatever its entries read, and so may a report that the loop first reads behind it with no answered
   read since that survey. A host that stopped behind either is counted on no tick, and a host that runs on
   is counted from its next advance behind an answered read.
   Count the host for the shard from its first accepted
   report that holds no such entry: the entry of an owner process that withdrew or closed reads `withdrawn` or
   `closed`, and the entry of a host in its standby wait reads no serving state (`standing` in
   `host/recover.rs`). Where the host's live attach of the shard's active volume holds an enrolled pair and
   the shard row holds an `exposure_us`, the planner counts it only where its last advance counts, as above.
   `status.json` shows no host's last advance and no time at which the loop read a report, so no document
   shows that comparison. Read the host's own report twice instead: note its `writer.boot` and `sequence`
   once the shard record shows its present owner and attempt, and count the host once a later report of the same
   `writer.boot` carries a `sequence` higher by two. The first of those two reports can be the one the loop
   reads late, and the second is then an advance behind it. That count is an estimate: the loop reads a
   host's latest publication alone and can pass over the first of the two. The shard record's standby naming
   the host proves that the planner counted it. A census entry naming the host proves that a reservation
   exists, which another writer can have made: it shows this loop's count only where the entry
   stands at the shard record's target and the shard row reads `Enrolling` with no blocker, since an entry at
   an earlier target was reserved for a tenure the record has left, and the planner takes no step for one
   whose row carries `NoEligibleHost`.
   An entry at an earlier attempt of the record's owner does not show that the loop sent nothing: for a row
   whose `need` reads `Standby` the planner reserves that entry again at the record's target and, on a tick
   whose writes cover it, takes the host's next step behind that reservation (`Start::next` in
   `failover/zone_loop/plan.rs`), and the row reads phase `Unreserved`, the state of its reservation, on each
   tick whose plan holds that reservation. The host's attach entry in the active volume's record shows that the
   attach was recorded, and the shard record's `standby:` line that the host was designated
   ([reading a store record](README.md#reading-a-store-record)). Neither shows whether the attach request was
   sent: the volume's attachment listing shows whether it landed.
   A report that holds no entry
   for the shard counts the same, and that includes the report
   of a host whose owner process stopped publishing: the planner reads the last accepted report alone, names
   such a host on its kept attach, and the shard then reads `Protected` behind a standby with no waiting
   process for the bound of the `standby-silent` row of
   [RB-route-standby-capacity](RB-route-standby-capacity.md), and carries the blocker `StandbySilent` past it.
   Behind a takeover, read the named standby's last accepted report for the entry its waiting process
   seals: an entry for the shard and its active volume whose `entries.phase` reads `standby`, with no
   `entries.serving`, in a report sealed since the takeover. Its `entries.tenure` reads null, or, where
   `entries.recovery.kind` reads `takeover`, the tenure which that takeover aimed at. An entry that reads
   `entries.role` `unrecorded` beside `entries.recovery.check` `local` is no such entry: its process waits, and its
   takeover would refuse the host-local record
   ([RB-blocker](RB-blocker.md#a-record-read-failed-or-a-host-local-refusal)). The role alone does not
   tell a waiting process from a deposed owner's last entry, which can carry the role `standby` too;
   a host whose last accepted report reads `health` `unhealthy` is counted for no shard, until a report of it
   reads `healthy`, holds no `health` or comes from a new boot, since the
   loop designates no such host (`Zone::choose` in `failover/zone_loop/plan.rs`, and the `standby-silent` row of that
   guide);
3. holds no stuck attach of the shard's active volume. A live attach there with no enrolled pair enters the
   planner's stuck set once its last attach request is `attach_stuck_us` old (900 s), or once the provider's
   listing has shown its instance for `enroll_stuck_us` (300 s); an entry with no request time counts
   `attach_stuck_us` from its first sighting, which is the first survey that finds the provider's listing showing
   its instance, or finds the entry in any state but waiting for its first attach request: the attach `Closed`,
   the shard's census entry naming another host or none, the census entry on the entry's own host at an earlier
   target than the shard record's, which an owner bump leaves, a volume record the attach step refuses (the
   record accepts no census reservation, the entry binds no instance or another one than the directory lists
   for the host, or another entry of the record binds none or a second entry binds the same instance), or a
   host the directory does not list. From then on the sighting counts on in each of those states. An unlisted
   entry that waits for its first attach request, on the census entry's own host with that entry at the shard
   record's target, not `Closed`, under a volume record the attach step sends a request for, gets no sighting,
   and a survey that reads it so in a readable listing ends the sighting it had, so the entry then counts from
   its first attach request; a survey that reads it so while the volume's listing cannot tell, whatever a
   single row of it shows, keeps the sighting and leaves the entry out of the set for that survey; while that
   host displaces a live named standby, its entry
   counts `attach_stuck_us` from the first survey of that displacement (`ZoneLoop::stuck` in
   `failover/zone_loop/actuate.rs`). `{config}` can set both times, and these are the defaults. No status field
   shows that set: do not count a host whose attach of the volume is live and unenrolled;
4. sits in another partition and another color than the owner in `{directory_file}`, unless it is the shard's
   incumbent;
5. holds no device-failure hold for the shard's active volume in its last accepted report, as the planner's
   reservation rules read one (`holds_at_device` over `device_hold` in
   `failover/zone_loop/plan.rs`): no entry for that shard and volume reads `entries.phase` `held`, other than a
   recorded holder's (an `entries.withdrawal` of `recorded-holder`, or a held attempt whose
   `entries.recovery.check` reads `recorded-holder` or `unfenced` and whose `entries.recovery.kind` is not `lineage`), one whose
   withdrawal reads `unheld` or `unverified` or whose check reads `unheld`, and the diagnostic entry of a restart
   held after a bump whose reply is unknown or that was not sent, a held restart's diagnostic entry whose
   `entries.recovery.check` reads `bump`, `coverage` or `confirm`, a step of the store behind the restart's first Report
   that holds no device command, and one that reads `entries.metadata`
   `collided` or `metadata-failed`
   with no `entries.load_refusal` and otherwise matches the held-load form in the Target proof of
   [RB-hold-device](RB-hold-device.md) step D1. `hold-device` pages on
   nine of the checks only. A held entry outside
   them bars the host the same way: a `lineage` attempt refused `recorded-holder`, which `hold-recorded-holder`
   pages on, a held entry beside a store label that `hold-store` pages on, other than the `bump`, `coverage` or `confirm`
   refusal above, and a held entry with no check, in each
   case unless it matches an exception above or the restart diagnostic with `entries.recovery.store` `refused`
   instead of `unknown`;
6. has role room, counting the roles this list has already given it: fewer standby roles than
   `standbys_per_host_max` (read from `{config}`; 10 when the file leaves the default), where a standby role is a
   census entry that names it, or a record that names it standby while the shard's census entry names another host
   and it holds a live attach of that shard's active volume (read the volume record as
   [RB-attach-slots](RB-attach-slots.md) step 1 does). A record that names it standby over an ended, detached,
   gone or absent entry of its own is no standby role: the host takes that shard's census entry only as any host
   takes a new one (`Zone::new` and `Zone::reclaims` in `failover/zone_loop/plan.rs`). It also has fewer roles in
   all than the directory's `host_roles_max`. The planner's tally of a host's roles is: one for each census entry
   that names it, one for each shard record that names it owner, one for each record that names it standby while
   the shard has no census entry or its entry names another host, and one for each pending replacement whose
   created volume's first retained event names it, an attach or an event of another kind, unless it owns that
   replacement's shard or that volume's record
   reads `Retired` or `Deleted` (read the zone's replacement receipts and the replacement or spare volume record
   each names). A pending replacement of a shard of single reach whose receipt carries the shard record's own owner,
   attempt and label state counts from its disk's record on, ahead of that event and under a hold as well: for the
   host that the directory lists the disk at, where the receipt records that disk's volume as created, or, under an
   issued receipt, where the disk's record is the one that the create left. Two rules of the planner complete both
   counts (`Zone::roles` and `Zone::fits`, same file). The
   first is for the shard under proof. The host's own census entry of the shard under proof takes no further role:
   where that shard's census entry names the host, leave the entry out of both counts, and for a later shard of
   this list count it as the census entry it is, with no role of this list beside it. The planner leaves that
   entry with its host, reserves it for that host again where it stands at an earlier target than the shard
   record's, and charges the host nothing (`Zone::admit`). A record of the shard under proof that names the host
   standby is left out of both counts the same way: the reservation turns that designation into the census entry,
   and for a later shard the role this list gave the host stands in the designation's place. A host that stands at
   `host_roles_max` with that entry or that designation counted is one role below the limit without it. Where the
   entry names the host, or the designation is a standby role as this item defines one, the standby limit counts
   the host's other census entries and the roles this list gave it alone: the reservation adds no standby role.
   The second is for a record you could not read. A volume record or a replacement receipt that you could not read
   leaves its shard unread and names no host for the role it may hold; a lookup that reads and finds no receipt
   is a read. Where the unread record is the shard under proof's own, stop and read again: this list proves no
   role on a shard it could not read. Count each other such shard once, as the planner counts a shard its tick
   left unread: as one role on every host you prove by this list, a role in all and, except for a host the first
   rule holds to its other census entries and the roles this list gave it alone, a standby role. That role stands
   on top of every role the records you did read give a host, the unread shard's own record among them: its owner
   and the standby it names keep their roles. Or stop and read again;
7. can attach the volume (`Closed::of` in `failover/standbys.rs`; read the volume record as
   [RB-attach-slots](RB-attach-slots.md) step 1 does): it holds an enrolled live attach there, or none of
   `LiveCap`, `EntryCap`, `PairCap`, `OwnEntry` and `KeyTaken` applies to it. Beside a pending replacement receipt
   `EntryCap` also stands for the rows of the volume's record that the receipt's flip owes, while the owner's
   attach is live as well (`Zone::closed` in `failover/zone_loop/plan.rs`). A role whose volume closes every
   candidate keeps the retirement blocked: after the retirement no operator act on this tree frees a `KeyTaken`
   or a full entry space;
8. where it has no live attach there, is one the planner opens an attach for: the provider's listing of the
   volume's attachments reads and omits the host's instance, the host's report names a build era at or above
   `MIN_ERA`, and `holds.operator` and `holds.zone_host` read false in `status.json` on the document of each read
   of this list. While either of those holds reads true the planner opens no new attach for a standby need
   (`fn admit` in `failover/zone_loop/plan.rs`), and the operator hold also withholds an in-flight attach (`plan`,
   same file), so a role whose only candidates need a new attach under such a hold is not proven: wait for the
   hold to clear, by [RB-zone-hold](RB-zone-hold.md) for the operator hold, and read the list again before the
   retirement edit. Under the operator hold a host with a live attach counts as needing none only where a whole
   listing of the volume's attachments shows its instance at that read: one that the listing omits, or whose
   listing did not read whole, needs an attach request that the hold withholds. Where the read that shows the operator hold set is the last one, made under
   `{directory_lock}`, release the lock with no edit made ahead of that wait, since the clear takes it, and read
   the list again under a fresh lock; where the hold still stands at that runbook's review interval, escalate
   to `{escalation_owner}`. The edit itself changes one input of the zone host hold (`zone_host_hold` in
   `failover/zone_loop/plan.rs`). The hold needs more hosts short of `retired` that read lost or unknown than
   the zone's largest partition holds, and `Directory::largest_partition` (`failover/zone_loop/directory.rs`)
   leaves a retired host out. So retiring a host of the zone's one largest partition lowers that count by one,
   and the hold's other side falls only where the old host itself read lost or unknown. A stopped old host reads
   `Conflict` while its last report is fresh (item 2), and the hold can then turn true on the first tick after
   the edit with no verdict changed. On the read right before the edit, take a `status.json` document whose
   `directory_version` reads the `version` of `{directory_file}`: a document at a lower version formed its
   verdicts before the file's last edit, a host that edit retired can be missing from its `lost`, and the
   subtraction below then counts too few bad hosts; wait for the tick at the file's version. On that document
   take `lost` plus `unknown` under `verdicts` less the number of this zone's hosts that `{directory_file}`
   lists `retired`, and the largest number of this zone's hosts short of `retired` that share one `partition`,
   counted with the old host left out. The first at or below the second keeps `holds.zone_host` false after the
   edit while no other verdict changes. Otherwise the role is not proven: wait until fewer hosts read lost or
   unknown, and read the list again;
9. has headroom in a fresh report (`room` in `failover/standbys.rs`; a host with no fresh report has none):
   `headroom.recovery` reads room, and where the host has no live attach there, `headroom.attachments` reads room
   beyond what the host owes. A host with a live attach there passes on `headroom.recovery` alone while this item
   counts no attachment debt against it, and is held to `headroom.attachments` while it counts one, as the end
   of this item states. A host owes one attach for each role this list has given it: each role this list gives
   a host is one more attach charged against that gauge. It owes one more for each census reservation of another
   shard that names it, unless the tick read that shard's record, the reservation's generation is at or below
   the record's and the host's report lists that shard in the standby role on the record's active volume
   (`Census::pending`; read the census record `standbys#<zone number>`).
   It owes one more for each charge the planner's tally holds with no census reservation (FRESH-FIRST and
   `Zone::admit` in `failover/zone_loop/plan.rs`). The tally writes no census entry and no record, so the count
   from the census and the records misses it. Read it from `status.json`. The tally holds two such charges. The
   first is a fresh need. A shard that needs a fresh host, holds no census entry and reads `CensusFull` can take
   its candidate host in the planner's tally on a tick that can free a census place for it: one role and, unless
   that host's report lists the shard in the standby role on the shard's active volume, one attach
   (`Zone::charge`), which the tick's standby needs then find taken. Its row reads `NoCandidate` with the
   blocker `CensusFull` and a `target` of `null`. The row names no host and reads the same for a need the tick
   did not charge, and the places a tick can free change from tick to tick, so count every such row against each
   host this proof covers: one more attach, and one more role in each of item 6's two counts. The second is a
   reservation the tick admitted that the census does not hold: one the tick withheld for a fresh need, whose
   row reads `Enrolling` in phase `Unreserved` with the blocker `CensusFull`, and one whose census write has not
   landed, whose row reads the same with another blocker or none. The tally keeps the charge of each for the
   rest of its tick. Count each row that reads `Enrolling` in phase `Unreserved` against the host that row
   names: one more attach, and one more role in each of item 6's two counts, unless the census entry of that
   shard already names that host, which this item counts as a census reservation. A row that the in-flight
   limit, the start window or a hold left out reads the same and carries no charge, so both counts are upper
   bounds on what one tick charges, and neither shows that the planner admits a start. In both counts, where a
   host's report lists the row's shard in the standby role on that shard's active volume, count the role alone
   for that host. A role this list gives stands for a row's charge on one host alone. The row of the shard under
   proof counts nothing against the host being proved for it, and a role this list has already given a row's
   shard counts once on the host of that role; every other host this proof covers keeps the row's charge, since
   the planner's candidate for that shard can be another host than the one this list gives it. So with two hosts
   that each show one free attachment slot, a fresh-need row that this list places on the first still charges
   the second, and the second takes no role of this list. It owes one more for each attachment
   debt the loop holds against it (ATTACH-DEBT in `failover/zone_loop/plan.rs`). Count the debts from the
   records: read `replacement#<shard>` of every shard of the zone, as item 6 reads the receipts, whatever the
   shard's row reads and whether the directory lists the shard, and for each receipt at `Created` of a
   generation above its shard record's, read the record `volume#<volume id>` of the volume it names. Where
   that record reads as the loop admits it for a debt (`reconcile::unused`), count one debt against the host
   that its event names, for a shard that every survey of the last `debt_max_us` read, once a survey has read
   the record in that state. The record reads so where `kestrike-record` prints `state: fresh`,
   `source: provisioned`, `lineage: none`, `modification: none`, `fence: 0`, `pairs: 0`, `next: 1` and
   `events: 1`, with that event an `attach` of `seq 0`, under a layout that the floor admits
   (`Layout::check_floor`). For a shard of shared reach that survey sets the debt on that host where the loop
   holds no entry of the volume for that host, and nothing the
   loop reads or writes later moves it; for a shard of single reach no survey sets a debt, and the count stands
   as an upper bound. A
   survey has read it so where two reads of yours show the record the same and, between them, you read a
   document and behind it a document that counts whose `tick` is two or more above the first one's: the survey
   of that tick ran between your two reads. Until then count one debt against each host this proof covers.
   Where that record reads `Active` or later, or holds a further event, or holds an event beside a `next`
   above 1, or its one event
   no longer reads as an attach, or it reads `Fresh` with its one attach event beside a recorded pair, a fence
   above 0, a modification or another source or lineage, count one debt against each host this
   proof covers, for `debt_max_us` at the most. No survey sets a debt by such a record: a debt that an earlier
   survey set on the record's host stays there, and a debt that an
   attach record write of the loop started stays on that write's host, which the record need not name.
   The loop starts no debt of the volume behind a read that shows such a record, since a state
   never moves back, a record's `next` and its fence never fall, a modification, a source and a lineage stay,
   a recorded pair leaves only behind a raised fence or the end of its attach, and an entry that reads ended
   never reads as an attach again; and it ends
   each debt `debt_max_us` after its start at the latest. So count nothing for the volume once a document that
   counts reads an `observed_us` of `debt_max_us` or more above that of an earlier document of the same run,
   whose `tick` is two or more above the `tick` of a document that you read behind your read of the record.
   Where that record holds an event and reads in no way these two cases state, as at `Provisioning` with its
   one attach event of `seq 0`, count one debt against each host this proof covers for as long as the record
   reads so: no survey sets a debt by it, and this item does not show that it stays out of the first case.
   The record of that example can come to read as the first case states, at `Fresh`. Where you cannot
   show a part of the first case or of the second, count one debt against each host this proof covers until
   you can show it: the record can be one that reads as the first case states.
   Where that record
   holds no event and reads short of `Active`, count one debt against each host this proof covers: a write of
   that event by the loop that
   returned an error and can still commit starts the debt on the host the loop chose, and no record names that
   host. For a shard the directory omits, or one that a survey of that time left unread, the record does not
   show the host the loop charges, since the loop sets a debt by the record only where it reads the shard's
   records: count such a shard as this item states for it below. The loop starts the
   debt when it writes that event, and, for a shard of shared reach, when one of its surveys reads the record
   as the first case states while the loop holds no entry of the volume for that event's host.
   For a shard of shared reach it keeps the entry of a debt that has ended while its surveys still read a
   pending receipt that names the volume and the record as the first case states, or leave the shard's records
   unread, so a later survey of the same run starts no second debt by that record, and the count of one debt
   stands as an upper bound. Its own write of that event, where it commits or can still commit, starts a debt
   over an entry of the same host as well. Behind a restart it holds no entry, so its survey or its restart
   read can start the debt again.
   It ends the debt, and charges the host nothing for it from then on, at the first of four: the second
   of two reports of the host from one boot, the second of a later sequence, each with a known
   `headroom.attachments` gauge and an entry of the volume; the second of two volume listings that both omit the
   host's instance on the volume, read by a survey whose time stands `detach_settle_us` or more behind the time
   of the first survey that started after the first of the two was read; a survey that reads the
   shard's records with no pending receipt that names the volume; and `debt_max_us` after the debt started. The
   loop takes a survey's time once, ahead of the survey's reads, so the time the first listing counts from was
   taken after that listing was read, and the two listings stand `detach_settle_us` or more apart: a debt ends
   this way no earlier than `detach_settle_us` after the survey that followed its first such listing. A
   sighting of the instance on the volume between the two listings, in a whole listing or in the rows that a
   failed listing read, starts that pair again. The replacement step's own read of the volume's attachments
   starts it again where it shows the instance of the host the debt charges, and not where it shows another
   host's alone, the host of the record's attach event among them. The step's attach request starts it again
   for the volume, whichever host the debt charges, where the control plane does not refuse it, whether it
   accepts it, answers it as already listed or leaves its outcome unknown: that can hold a slot longer, up to
   `debt_max_us`, and ends no debt early. A failed listing counts as neither of the two
   listings, and neither does a whole listing whose rows of the volume do not show the host's instance and
   cannot be read: a row with an identifier that is no instance's, or a row that reads in use with no
   attachment. A listing in which the rows of one volume disagree is a failed listing to the loop. The
   loop keeps its
   debts in memory and no record or status field shows one. For `debt_max_us` from its first survey a new loop
   also makes the restart read of ATTACH-DEBT, and while that read is owed it charges every host every
   attachment slot, which no status field shows: read this item on a document whose `observed_us - started_us`
   reads at least `debt_max_us` and that the running reconciler published. A document from before a restart
   stays in place until the new loop's first tick, and neither `started_us` nor `tick` tells one run from
   another: each run counts both from its own start.
   Tell a run by `run.invocation`: take a document only where that member equals the `InvocationID` of an
   `active` reply read ahead of it and of one read behind it, and order two documents of that run by their
   `tick`. A document whose `run.invocation` reads `null` or another value, as a document below format 8
   does, counts for nothing. Read a
   run's start from a document's own pair: `started_us` and `observed_us` count on that run's clock, so
   `observed_us - started_us` is the run's age at that tick on any wall clock. Compare no start across a wall
   clock that was set back. The
   check shows the run that published both documents and nothing later, so the read of the list right before
   the edit repeats it. The check also asks that the run that published the two documents still runs. Ahead of
   the first document's read take the unit's state and `InvocationID` from one reply
   (`systemctl show -p ActiveState -p InvocationID kestrike-reconciler` on `{reconciler_host}`) and record the
   `InvocationID`, as this item's hold records
   it at its first document. Behind the later document take both again from one reply of the same command. A
   reply that lacks one of the two is a reading that failed. The two documents count only while the
   unit reads `active` and its `InvocationID` equals the one recorded at the first document: one invocation of
   the unit then ran from ahead of the first document's read to behind the later one's, so it published the
   later document and it runs at the second read. An `InvocationID` that differs reads as a restart: the
   documents can be the earlier run's, and the new run owes its restart read, so take the check again on two
   documents of the new run. A unit in any other state than `active` is starting, stopping, stopped or waiting for its
   restart. A stopped unit keeps the `InvocationID` and the exit status of its last run while the service
   manager keeps the unit loaded, as it keeps an enabled unit and one that ended `failed`: class the unit by
   the fields its reply shows. Where the reply shows neither, the last run's end stands in the journal alone:
   the `Main process exited` line of a run that ended by a status above 0, and the service manager's
   `Stopping` and `Stopped` lines for the unit behind a run that a stop ended. The documents count for nothing,
   and the check is taken again once the unit reads `active`. Behind the last document this item takes, read
   `replacement#<shard>` and the shard record of every shard of the zone again, the shards whose receipt read
   absent, `Open` or `Issued` among them. Where a receipt appeared, or its phase, its volume, its generation
   or its attempt changed, as `kestrike-record` prints each, or a shard record's generation changed, take this
   count again. For a shard that every survey of the
   last `debt_max_us` read, and whose receipt, its attempt among its lines, and generation read the same on two
   reads of yours around a
   survey, as the first case tells a survey between two reads, the count this item takes from the records is
   never below what the loop charges a host at that survey: the loop holds one debt for a volume, on the host
   of the record's attach event where a survey read the record as the first case states, and otherwise on the
   host of its own attach record write, or of its call for that write that failed at its read of the record
   and sent no write, which the count of each host covers. A debt that the loop starts
   behind your last read stands in the gap that the head of this proof states. A host that this count
   leaves room passes, and a host that it leaves none can pass in the loop once a debt has ended. For a shard
   the directory omits, or one that a survey of that time left unread, the loop holds a debt up to
   `debt_max_us` after it started, also past the flip that ends the receipt, so the receipts of this read do
   not bound what it charges. Its debt keeps the host it already charges, which a write of the loop or an
   earlier read set, and the record can name another host. A read of the shard's records with no pending
   receipt that names the volume ends it. For each such shard, count one debt against each host this proof
   covers for each replacement volume that a receipt of the shard has named as created at any time within the
   last `debt_max_us`, a receipt that reads `Created` now included, whatever its record holds and whatever its
   receipt reads now, or stop and hold the pass for `debt_max_us`.
   The hold bounds the debts of a shard only while no tick reads that shard's records: a tick that reads them
   can start a debt for the shard, at its survey (`Debts::observe`) or at the attach record write of its step
   (`ZoneLoop::record_replacement`), where that write commits or can still commit. So hold
   only for a shard the directory omits: begin the hold no earlier than a document whose `directory_version`
   reads a version of `{directory_file}` that omits the shard, and keep the shard omitted until the hold has
   run. For a listed shard that surveys leave unread the hold bounds nothing: count each replacement that a
   receipt of it named as created within that time against every host this proof covers, as this item states,
   or wait
   until every survey of the last `debt_max_us` has read it. Count the hold from the later of two times: the
   time it began, and the running reconciler's own start. A reconciler that restarts inside the hold starts the
   count again: the new loop's restart read dates each debt it starts to the loop's first survey
   (`ZoneLoop::recall` in `failover/zone_loop/plan.rs`), the `started_us` of its documents, so such a debt can
   charge its host until `debt_max_us` behind that time, past the end of a hold counted from its beginning
   alone. At the hold's first document record the unit's `InvocationID`, from one reply with the unit's state
   as this item's check takes it
   (`systemctl show -p ActiveState -p InvocationID kestrike-reconciler` on `{reconciler_host}`), taken ahead of
   the document's read and again behind it. Keep the opening document whole and both replies as printed in
   `{evidence_store}`, beside the shard: the person who closes the hold, the same one or another behind a
   hand-over, takes there the record that names this shard and this hold, and a record of another hold shows
   no restart. The record holds the document whole and no single values copied from it, so a value that was
   copied wrongly is found at the close. Each reading of the `InvocationID` for the hold, the first and each
   closing one, is one reply
   of that command with the unit's state, and a reply that lacks one of the two is a reading that failed.
   `debt_max_us` is, here and wherever this item names it, `run.debt_max_us` of a document that counts, read
   at the start of each pass through this item, with a hold or with none:
   the bound as the running loop uses it, with every default applied
   ([the reconciler guide](../../agents/reconciler.md#status-output)). A hold takes its deadline from the
   bound of its own opening document. The value is the running unit's only
   where that document counts: both replies read `active` and print one `InvocationID`, and the document's
   `run.invocation` equals it, as
   [RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service)
   compares them. This item reads no `{config}` for the value. Behind a restart read it again, from a document
   of the new run that counts. Where the document does not count, or prints `null` for
   `run.debt_max_us`, as a document below format 8 does, stop the capacity proof and
   escalate to `{escalation_owner}`: the count of each replacement that this item states above takes the same
   value. The hold's
   deadline is
   `debt_max_us` above that document's `observed_us`, and it stands unless a restart behind the hold's beginning
   is shown. One thing shows a restart: the unit's `InvocationID` reads another value than the recorded one.
   The time since the hold began on the operator's own clock shows none and decides nothing, whatever the run
   age `observed_us - started_us` at the closing documents reads beside it; and where the `InvocationID` was
   not recorded at the first document, or cannot be read at a closing one, neither one run nor a restart is
   shown. The run age is a difference in microseconds of two readings of the loop's clock, which counts from
   the run's start and gives no time of day, and `debt_max_us` counts microseconds as well:
   `jq '.observed_us - .started_us'` on a document prints the run age, and either count divided by 1000000
   reads in seconds. An `InvocationID` that reads as recorded shows one run from the first document
   on, whatever a clock reads.
   The hold has run once two documents of distinct ticks show it, each counted by its own `run.invocation`
   between two replies as this item states, and each at a `directory_version` that still omits the shard. With no
   restart shown, both count for the recorded `InvocationID` and read an `observed_us` at or above the deadline.
   Behind a shown restart, both count for one new `InvocationID` whose replies read `active`, and each reads a run
   age of at least its own `run.debt_max_us`. The wait for the two has a bound, which shows no end of the hold:
   `debt_max_us` and three tick periods of elapsed time behind the read of the opening document or, behind a shown
   restart, behind the first reply that prints the new `InvocationID`. With no two such documents then, as under an
   active unit that publishes nothing new, and behind a second restart, stop the capacity proof, release
   `{directory_lock}` where this step holds it, and escalate to `{escalation_owner}`. Where neither one run
   nor a restart is shown, begin the hold again at a fresh document that omits the shard. A closing
   reply that reads another state than `active`, or prints no `InvocationID`, is such a reading; where the unit's
   reply fails again at the new beginning, stop the
   capacity proof and escalate to `{escalation_owner}`. Read the hold's end from these tick times and not from the
   time of the read: a document read behind the deadline can be of a tick that began ahead of it, and that tick
   shows nothing of the hold's end. A host with room for one
   more attach takes one role of the list. A host with a live attach there that this item counts a debt against
   takes the role in two cases (`Zone::headroom` in `failover/zone_loop/plan.rs`). In the first,
   `headroom.attachments` reads room beyond
   what the host owes, as for a host with no live attach: the loop gives the live attach a slot of its own,
   since the volume record holds an attach ahead of its attach request and the gauge counts attached volumes
   alone. In the second, the host's report lists the shard in the standby role on the shard's active volume
   and the gauge's free slots are at least what the host owes: the loop reads that entry as the gauge's count
   of the live attach. The listing is an entry of that shard and that volume whose `entries.role` reads
   `standby`, in the same report as the gauge; an entry whose `entries.phase` alone reads `standby` is no such
   listing. A host that passes neither case can pass in the loop once its debts have ended.
