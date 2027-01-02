# RB-handoff: planned handoff of one shard and host drain

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 141 |
| Status | DRAFT |
| Outcome | Each shard of the plan moved to its recorded standby on the same volume and serves warm there, or it moved to that standby and the target's warm load ended refused with no request to retire, behind which the target holds with the checkpoint still named and serves nothing, under every recorded cause and under none, unless the cause is `saved` or `limit` and the cold fallback clears the shard record's checkpoint for a cold start of the target's next incarnation (step 4), or that load ended refused with `entries.flip` true, a request to retire that [RB-retirement step 1](RB-retirement.md#step-1-confirm-the-request) takes, or it moved to that standby and nothing read gives step 4's service evidence, which is recorded as moved with the service unverified, or it resumed in place on its owner before the withdrawal, or, after a withdrawal whose transfer write did not move the record, its owner restarted once on its own tenure and serves there, or a confirmed non-enqueue (`Closed` or `Full`) stopped the procedure at step 2 with no action admitted for that submission, or the gate refused the handoff at step 2 and the procedure stopped there: the gate admitted no action for it and this procedure wrote nothing, a read of the shard record issued after the refusal names the owner at step 1's `(g, E)` or a tenure that another writer recorded since step 1's read, from which a handoff starts again at step 1, and the escalation stays open where the reason reads `receipts`; a drained host takes no new role, and a drain in which a designation gave it a standby role is not complete: it stays open at step 5's escalation. A handoff that the gate released shows that the target serves under the gate's checks (step 4); whether the target serves the bytes stored ahead of the handoff is shown by a read, ahead of any refill of its key, of a key known from ahead of the handoff. |
| Applies to / excludes | A planned transfer of one shard to the standby its record names, and a drain of one host (every shard it owns, one handoff at a time). Excludes a deploy wave's restarts in place ([RB-wave](RB-wave.md)) and the replacement of a host ([RB-host-replacement](RB-host-replacement.md)). |
| Entry conditions | The shard record names a standby on another host; the standby's pair is enrolled for its live attach of the active volume; no emergency stop of the zone waits at its accounts ([RB-emergency-stop](RB-emergency-stop.md) step 4); each client process of the shard has a holder for step C1, or lists the standby in its slot, or a second client process of the same service stands ready toward the standby (step C1); that holder has read each of step C1's five needs for that standby ahead of step 2, for a client process whose slot lists the standby as for one that is started toward it: such a client took the next hop for the standby's address from its host's `mappings` file at its own start, and the standby's configuration holds the client's line at the standby's start (needs 4 and 5), since the transfer write cannot be taken back and a client line that the standby's files lack takes a restart of that process: ahead of step 2 it is a waiting standby, and behind the transfer it is the shard's one owner. |
| Global abort | A step would name a replacement standby, create a volume, or act on an unknown transfer outcome before a record read issued after it. |
| Required access | `{directory_file}` and the zone's directory lock `{directory_lock}` on `{reconciler_host}` (the file's reads of steps 1 and 2 and the drain edit of step 5; the lock through steps 1 and 2, and in step 5 from check 2 through the edit); `{state_dir}` (the `status.json` reads of steps 1, C1, 4 and 5); `{report_viewer}`; `{store_read_role}`; for step 1's Deviation on a target that runs the owner program, read access to `{owner_config}` on the owner's host and on the target's, as the owner's user or as root, the two paths from `{owner_inventory}`; for step 4's Deviation on a stopped outgoing instance, `{ec2_read_role}` for the volume's row and the zone's instance control `{instance_control}` for the start. The handoff command's access, the controller's dispatch hold of step 5, and step 5's readbacks of the gate's actions and of each sent command's decision: `TBD - BLOCKS EXECUTION`. Step C1's access to each client host of the shard and to the target owner's configuration file: `TBD - BLOCKS EXECUTION`. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | IRREVERSIBLE (step 4's bind, in the two cases that the header of RB-bind-volume names; step 2's reopen of the deploy phase over a gate with no halt, and an abandon that its `halted` deviation reaches, both HIGH-BLAST-RADIUS and TWO-PERSON-REQUIRED under RB-wave; and, behind a transfer whose target refuses its load, the cold fallback's write: it clears the checkpoint, and no later step returns what the cold start gives up); the transfer of ownership is otherwise REVERSIBLE by a second handoff, which requires the target to serve as owner and the former owner to be named standby, and one that must reach the former owner is blocked (step 2); refusals include busy and owner-not-serving; non-serving target, step 4; the point of no return is the transfer write |
| Execution ownership | `{oncall}` executes. Step C1 is held by the operator of each client host of the shard, a person no parameter of the operator file names: `TBD - BLOCKS EXECUTION`. |
| Verification | For a confirmed non-enqueue at step 2: the enqueue result (readback: `TBD - BLOCKS EXECUTION`) is recorded as `Closed` or `Full` against the request's id, with no decision to record. For a handoff refused by the gate at step 2: the decision and its reason are recorded beside a read of the shard record issued after the refusal, which names the owner at step 1's `(g, E)` or another tenure that no write of this procedure made, and for `receipts` the escalation is acknowledged. For a moved shard: the shard record names the target owner at `E + 2` or above and the target's entry at the record's tenure gives the service evidence of step 4's Action, [the serving check](README.md#the-serving-check) among its readings; the former owner's exit reads `exited`, or the former owner keeps reporting `withdrawn` or `waiting` and that status is recorded, or its reports stopped and the missing exit is recorded: the record and the target's entry verify the service, whatever the former owner reports. For a moved shard with no such evidence (step 4): the shard record names the target owner, the target's refusing entry or its absence is recorded beside the checkpoint that the record names, the outcome is recorded as moved with the service unverified, beside any halt that was seen, the action's state where it was read and the road taken, and none of these shows a release. The gate verifies that handoff's action only once a report of the former owner showed the exit `withdrawn`, `waiting` or `exited` under the action's id in an entry for its shard whose `entries.withdrawal` read `planned` when the gate read the report as fresh, one tick of the gate read the record at exactly `E + 2` with the target's entry at that tenure reporting `entries.recovery.kind` `lineage` and `entries.recovery.outcome` `completed`, beside `entries.ended` `role-changed` where the target's report is of schema 10 or of a later one (step 4, condition 6), and a new standby is enrolled, with the shard row `Protected`, the target's entry counts a served read and `{wave_window_us}` has passed since the admission (step 4 lists every condition). The action or its retry keeps the slot while unreleased. The first successful rebuild after a reopen over a latched halt can also end an unreleased handoff its log leaves out (step 2's Deviation; [RB-wave](RB-wave.md) step 3 requires step 7's proofs and approval). Where this runbook names an approved `Abandon` as the end, it describes the operator's path: the command must be accepted for the still-unreleased action, the retry if it replaced the first action. Where a read shows that the rebuild ended the action, record that end, not an `Abandon` command. An abandoned request can still occupy the flight until the gate reads its end. For command abandonment use RB-wave step 7's applicable proof; the former owner's live host does not by itself exclude proof 3. The gate checks that the entry with the matching exit gives `planned` as its withdrawal cause, not that the former owner submitted its transfer write or that the write moved the record, so the release alone certifies neither a recovery expectation on the handoff nor an exact membership. For a shard that resumed in place: the shard record still names the original owner at its `(g, E)`, that owner passes the serving check, and the handoff's action is released by an approved `Abandon`; a retry that verifies has moved the shard, and the first branch then applies. For a shard whose owner restarted once on its own tenure, after a refused transfer write or an unknown one that left the record at its tenure (step 3): the shard record names the original owner at its generation and at a higher attempt counter, that owner passes the serving check, and the handoff's action is released by an approved `Abandon`. For a drained host: no shard record names it owner, and no record names it standby where step 5's check 5 named another host or none; a drain in which it gained such a role is recorded as open, with the gained role and the acknowledged escalation. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned action: a host to drain, a shard to move. The deploy rows `exit-restarting` and `exit-stuck` read this procedure's outcomes; `handoff-due` reads a flag of the owner's tenure and no outcome of this procedure, though a transfer that meets a device write with no posted success raises it (What the code does): an owner whose duties hold a capture policy and a roll cap starts the bound roll itself once its local checks hold (ROLL-START in `host/duties_roll.rs`), and an owner whose duties hold no capture policy or no roll cap starts none ([RB-route-deploy](RB-route-deploy.md)). |
| Evidence | The records before and after, each exit status with its operation id, tenure and withdrawal cause from the same exit form (`entries.exit` with its entry's tenure and withdrawal, or `entries.ended_exit` with its own; record `null` for an absent cause), in `{evidence_store}`. |

## What the code does

- The request binds one activated tenure `(shard, g, E)` and is sealed under the owner host's request key; a valid
  tag is availability evidence alone, and the shard record's compare-and-swap decides every ownership change
  (AVAILABILITY-ONLY in `failover/planned/request.rs`).
- The owner drains (`received`, `draining`): it stops fills, captures, stops mutations, seals and certifies. From
  the drain it leaves by a resume in place or by the withdrawal (RESUME-BEFORE-WITHDRAWAL in
  `failover/planned/machine.rs`): a passed deadline resumes `deadline`; a record naming another tenure, too little
  attempt room or a failed store request resumes `store`; a record without the required standby resumes
  `standby`; a transfer whose target's pair in the active volume's record states limits that
  cannot hold the owner's set resumes `target`, and one whose target's pair states none goes on with no comparison
  (`Planned::refusal`); a refused Publish or certify and a failed cut
  check resume `cut`. A resume consumes no attempt.
- A transfer withdraws only once the device has posted a success for every payload write and every checkpoint-unit
  write of the owner's tenure (`Planned::wrote_out` in `failover/planned/machine.rs`). That such a write lands no
  later is an assumption on a shared `io2` volume and no guarantee of the device. `docs/storage-assumptions.md`
  names that assumption COMPLETED-LANDS-NO-LATER. That such a write is then on the volume, and that a host's loss
  reverts none of it, is another assumption of that document, DURABLE. The stop of mutations gives up
  each payload write the owner has yet to submit (`Owner::drain` in `net/owner.rs`), and the owner reads the writes
  in the turn of the withdrawal. The request's deadline bounds the wait: with a write still open there the exit
  reads `resumed-deadline` and the owner serves on. Where the owner's authority ended ahead of the deadline, nothing
  reopens and no `resumed-deadline` is reported (`Owner::resume`): the exit reads `withdrawn`, and `waiting` once
  the owner reads the record at its own tenure.
- A write that ended with an error status, or with an end the driver made up at an abort, a timeout, a reset or a
  queue's end, ends planned transfers for the rest of that tenure. Each request whose target passes its checks then
  reads `resumed-cut`, ahead of the first drain stage where the write ended before it, and in the drain where the
  owner first reads the end there.
  The owner serves on and sets `entries.roll_due`, and its own roll then restarts it in place (ROLL-START in
  `host/duties_roll.rs`). The next tenure starts with no such write and takes a transfer. A tenure that cannot roll
  serves on, and no transfer of it succeeds: one with no roll cap, or one whose roll is held, as the `handoff-due`
  row of [RB-route-deploy](RB-route-deploy.md) lists. A tenure with no capture policy sets no flag here. While the
  roll of a tenure is held, that tenure takes no checkpoint as long as its log stands within half the journal's
  blocks of the cut it published (`Duties::publish_ahead`), so `checkpoint-stale` can
  fire on it behind 900 s.
- A same-host restart and a roll wait for no such write. The owner's own drain proves the stop of its device ahead
  of the next start (`teardown` in `host/serve.rs`). That a write of the ended owner without an observed completion
  cannot land behind that stop is an assumption, STOPPED-ENDS-LANDING of `docs/storage-assumptions.md`. A restart
  behind a killed process has no such drain and rests on
  the first disable of the controller behind the kill (STOPPED-ENDS-LANDING of `docs/storage-assumptions.md`). A start's
  proof under a mark of the running boot may make that disable; its landing cutoff is unmeasured. Otherwise the assumed
  end is the disable by the first connect behind the kill, where that connect finds the controller enabled, whether or
  not its start goes on to serve. On a
  shared `io2` volume that is an assumption, measured with one attached host alone. No step of this procedure rests
  on END-self, the statement that a restart's successful preempt of its own registration ends every attempt which
  that registration submitted before it: the statement was measured false on `io2` volumes with one host attached.
- A standby states the limits of its present process in its pair. It states them as it enrolls. Over a pair that
  is already enrolled it states them in the first view period whose role read shows the pair with other limits or
  with none: one write of the volume record, then the write-back of the shard record (`stand_by`,
  `VolumeRecord::enroll_stating`). Its vetting step runs ahead of that write, as ahead of an enrollment: a step
  that refuses the records writes the same limits with `admitted` `false`, which holds no owner's set, and ends
  the process with the step's fault. The owner program hands that wait the limits of its plan's storage on
  an `ebs` volume (`Plan::inputs`). From a standby's restart until that write the record states
  the limits of the process before it, and the owner compares those.
  A process enrolls and states only where its wait reaches a role read, in a composition whose park waits out
  the view period. The owner program ends the wait of a standby and of an unnamed role at its first view period,
  ahead of the role read (STANDBY-ENDS in the program's run): under it no restart enrolls a pair or writes
  limits, and a pair states what its enrollment stated.
- For this handoff the owner closes admission when its authority is withdrawn for `planned` with no flip request. In
  that turn (the “turn of its transfer write” below) it queues the transfer job on its lane or, if it lacks the
  certified read or the standby gate or the lane refuses the job, requests a restart without issuing the transfer
  write (`withdraw_for_transfer` in `host/duties_roll.rs`). It is the lane that calls `Client::transfer`
  (`Job::Transfer` in `host/lane.rs`), and only where its read of the active volume's record succeeds and shows all
  of this (`transferable`): the record is the active volume's own, names no other shard and reads neither retired
  nor deleted, it holds no recorded modification, it enrolls a pair for the target's live attach, and it pins a pair
  of the owner to the owner's live attach or to the ended entry the takeover fence marked
  (`VolumeRecord::preemptable` in `failover/records.rs`). Where the owner gives the limits of its set and the
  target's pair states limits, stated limits that do not hold that set (below) stop the call as well; a target that
  states none is compared with nothing. Where the shard's record names a spare, a replacement receipt that awaits
  its flip, or a read of that receipt that fails otherwise than by its absence, stops the call too
  (`admits_transfer`). The transfer write is an exact-version compare-and-swap
  that names the standby owner at `E + 1`, clears the standby and keeps the generation, the volume and the spare; it
  takes no replacement parameter and records no standby (`flip::transferred`, `Client::transfer`). Ahead of that
  write the transfer job reads the active volume's record and compares the limits the target's pair states
  there with the owner's: limits that cannot hold the owner's set refuse the write, and the owner restarts once
  on its own tenure (`admits_transfer`). A statement that commits between that read and the write is compared by
  neither. From
  `withdrawn` the owner leaves only by an exit or one restart (WITHDRAWN-EXITS-ONLY-TO-CLOSED). **The transfer
  write is the point of no return.**
- The target activates only through its own restart's acknowledged bump, at `E + 2`, and serves warm. Where the
  target's restart preempts the former owner's key, the target's fence rests on two assumptions of
  `docs/storage-assumptions.md`: END-foreign, that a successful preempt ends every attempt that the former owner's
  registration submitted before it, and NEW-EXCLUSION, that the reservation admits no new command from that
  registration after it. A transfer that completes does not prove either of them. The
  ordinary enrollment path then designates a new standby for the shard; this procedure has no standby step.
  The planner counts the former owner for that role from its first accepted report whose entry for the volume
  reads no standing serving machine, `entries.serving` `withdrawn` or `closed` or no serving state (DEPOSED-WAITS
  in `failover/zone_loop/plan.rs`). The owner withdraws in the turn of its transfer write, so the report it
  seals behind that turn reads `withdrawn` or `closed`, or holds no entry of the shard once its process has
  ended. The planner counts the former owner on each of the three. It counts it from the first such report
  whose advance counts for the first survey that reads the record's present tenure (`Zone::undated`): an
  advance the loop stamps in that survey, or one behind it that follows a read of the owner's report source
  that answered at or behind that survey, with a report, with the same report again or with no publication.
  The present tenure is the transfer's, the new owner at `E + 1`, until a survey reads the target's bump to
  `E + 2`, and the bump's from then on. The planner dates a former owner against that survey also where the
  shard's exposure clock stood open ahead of the transfer. The transfer is a change of the record's owner that
  the loop counts (MOVE-BOUND in `failover/zone_loop/plan.rs`): until a survey reads the target's served tenure,
  or 3,600 s pass, the planner ranks the former owner behind every host that did not own the shard. It names
  the former owner where no such host has room. It names it also where a hold, the silent share or the full
  start window of the tick stops the new attach of the host that rank gives and admits the former owner, whose
  attach is live or, under the share or the window, whose start the window already holds (`chooses` in
  `Zone::admit`).
  So a former
  owner whose agent sealed a report since the record's last change of owner or attempt is counted on the
  first survey that reads that change where the loop accepts the
  report in it; where the loop first reads the report later, with no answered read of the owner's report
  source since that survey, the planner counts the owner from its next advance behind an answered read.
  `status.json` shows no host's last advance, so no document shows that comparison. Read the former owner's
  own report twice instead: note its `writer.boot` and `sequence` once the shard record shows the new owner at
  its present attempt, and again after the target's bump to `E + 2`,
  and count the former owner once a later report of the same `writer.boot` carries a `sequence` higher by
  two. That count is an estimate, since the loop reads a host's latest publication alone and can pass over
  the first of the two. The shard record's standby naming the former owner proves that the planner counted
  it. A census entry naming it proves that a reservation exists, which another writer can have made, and
  shows this loop's count only where the entry stands at the shard record's target and the shard row reads
  `Enrolling` with no blocker.
  On a tick that still holds an earlier
  report, where no census entry of the shard names the former owner, the planner reserves another host that
  passes its filters, and with no other live, active host the
  shard row reads `NoCandidate` with `NoEligibleHost` until the later report arrives; where another host fails
  a later filter the row carries that filter's blocker, `Placement`, `DeviceFailureHold`, `PerHostCap`,
  `ControlPlaneUnavailable`, `NoEligibleHost`, `Headroom`, or `Closed` with `AttachClosed`. A census entry
  that names the former owner keeps its place on such a tick, until the later report arrives or the planner
  moves the entry from the host, as it does once the host reads `Lost`. At the shard record's
  target the entry takes no step (`Zone::enroll`): the shard row reads
  `Enrolling`, with `NoEligibleHost` where no earlier blocker of the plan stands. At an earlier target, which
  an owner bump leaves, the entry fixes the shard's start to the former owner (`Zone::incumbent`), and the row
  reads `NoCandidate` with `NoEligibleHost` whatever other hosts pass. Where the volume record
  closes the former owner's attach the row reads `Closed` with `AttachClosed`, and on a full volume the
  capacity end for its new attach waits (`Zone::crowded`).
- A former owner that cannot read its transfer's outcome keeps reporting the exit `withdrawn` or `waiting`. Beside
  `entries.withdrawal` `planned`, the gate reads it ended for admission once the shard record names another owner
  at a later tenure (`in_progress` in `failover/rollout/grade.rs`).
- A shard whose record states single reach (`Reach::Instance` or `Reach::Attached`) names no standby, since its
  record decodes only without one: it is given no standby need by
  `standbys::need` and refused by the flip with `SingleReach`, so it has no handoff target, and the loop ends,
  detaches and releases no attach beside it.
- After a refused or unknown transfer the owner reads the record from a view issued after the outcome: its own
  tenure restarts once (`restarting-transfer-refused`, `restarting-transfer-unknown`), a later tenure ends it
  `Deposed` (TRANSFER-OFF-POLL in `host/duties_roll.rs`).

**A planned restart of a host goes behind the drain of [step 5](#step-5-drain-a-host).** Once a shard's standby
nominates in one report, the loop ends the owner's attach (`Zone::fences` in `failover/zone_loop/plan.rs`), and an
owner that comes back behind that starts nowhere: the shard waits out the takeover fence, 620 s at the default
configuration, however short the restart was. In a simulation of the zone loop, ten hosts with four shards each
restarted one after another left a shard without service for 737 to 1,028 s in the mean, and with a handoff of
each owned shard ahead of its host's restart for 14 s. A standby nominates only where its host runs an agent that
takes syncs, which no program of this tree starts yet.

**A handoff off a host that stays `active` can leave a third attachment on the volume.** Where the loop names
another host than the former owner as the new standby, the former owner's attach stands with its pair:
`Zone::ends` in `failover/zone_loop/plan.rs` ends it only where that host reads lost, is `active` in the directory
no longer, or is stuck. It takes one of the instance's attachments and carries no role, and no row of the alarm
catalog counts it. The host's drain (step 5) ends it. [Sizing a
zone](../../sizing.md#what-each-owner-and-each-standby-takes) counts three attachments for each two roles.

### Step 1: Prove the target

- **Effect:** READ-ONLY
- **Precondition:** a shard to move.
- **Target proof:** the shard record ([reading a store record](README.md#reading-a-store-record)) names the
  owner, the standby (the target), `(g, E)` and a checkpoint; the active volume's record enrolls a pair for the
  target's live attach, and that pair's line in `kestrike-record` states the target's limits behind the word
  `limits` with `admitted` `true` (Deviation, for a pair that states none); and the target reads `active` in
  `{directory_file}`. The gate admits a handoff to any
  host that is not retired, a `draining` one included (`failover/zone_loop/deploy.rs`), so a target under another
  drain is refused here: the handoff would give a drained host a new role.
  For a new handoff, check two readings in the named standby's fresh report (`{report_viewer}`):
  the gate needs the fields of the wait's entry together (`entries.shard` and `entries.volume` match the shard and its
  active volume, `entries.phase` and `entries.role` are `standby`, `entries.named` is `true` and `entries.readiness`
  is other than `detached`) and room in the host's `headroom.recovery` (`used` below `limit`);
  if the gate reaches that gauge and finds `unavailable` or full (`used` equals `limit`), read
  `headroom` on the handoff command's `Refused` decision in `TickOutcome.decisions`
  (`ZoneLoop::deployed` readback: `TBD - BLOCKS EXECUTION`), not from `gate.reason` in `status.json`. Where this read
  already shows the gauge `unavailable` or full, send nothing and take the Deviation for a target that is not proven:
  release the lock, start again at step 1, and escalate at its interval.
- **Action:** read both records; read the target's report entry (`entries.phase` `standby`, role standby,
  `entries.named` true and `entries.readiness` other than `detached`: an entry in another phase, `parked`
  among them, is no standby to the gate, which refuses the handoff `enrolling`) and the shard row in
  `status.json` (`state` `Protected`); read the `build.digest` of the fresh report of the owner host and of the
  target ([reading a host report](README.md#reading-a-host-report)) and record both. The gate admits a handoff
  between two hosts on one build, and between two builds only under an installed release whose format list holds
  one set for each, where the two sets pass
  [the comparison of two builds](RB-rollback.md#the-comparison-of-two-builds) (step 2's Deviation, the third cause). Each digest names the build of the process that sealed its report, and the gate's inputs hold no other
  build of a host: where the shard's owner process, or the process that waits on its volume on the target, runs
  another build than its host's report names, the gate compares by the sealing builds. The read of those two
  processes' executables is `TBD - BLOCKS EXECUTION`. The comparison is of the two ends of this handoff alone.
  The checkpoint slot that the target loads is the owner's own: the owner withdraws only behind a checkpoint
  that its own tenure published, in its drain or ahead of it (W2 and `skips_capture` in
  `crates/kestrike/src/failover/planned/machine.rs`), so the slot holds a version that the owner process's build writes, which the comparison covers only where that process runs the
  build that its host's report names. A root pair, the header of a cached
  record or a form in the store that an earlier owner's build left is outside it, whether or not a host
  still reports that build, and the list of the builds that attached the device, which
  [RB-rollback](RB-rollback.md) step 1 reads for a rollback's target, is `TBD - BLOCKS EXECUTION` for a handoff's
  target.
- **Expected invariant:** the record leaves room for two attempt bumps: `E + 2` at most `ATTEMPTS_MAX`.
- **Timeout:** none.
- **Deviation:** a shard record that states single reach (`Reach::Instance` or `Reach::Attached`), or whose reach
  this read did not show: stop here, before any later step of this guide, release `{directory_lock}`, which this
  step holds from its read of `{directory_file}`, with no edit made under it, and escalate to `{escalation_owner}`
  with the shard row ([RB-blocker](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one)).
  On a shard of shared reach, no standby, or the target's entry reads ended or unenrolled: the target is not
  proven and the owner would resume `standby`, so send nothing and wait for enrollment. A shard row that does
  not read `Protected` beside a named, enrolled target withholds the request the same way and is no enrollment
  wait by itself: go by the row's state and blocker ([RB-blocker](RB-blocker.md) step 1). In both cases release
  `{directory_lock}` with no edit made under it, and only where no submission of this run is unaccounted for
  (step 2): an enrollment that waits for a new attach under the operator's zone hold needs the hold's clear,
  which takes that lock ([RB-zone-hold](RB-zone-hold.md) step 1). Start step 1 again
  under a fresh lock. Where the target is still not proven at that runbook's review interval, record the wait
  and escalate to `{escalation_owner}`. A fresh report of the owner host or of the target that names no
  `build.digest`: stop here, release `{directory_lock}` with no edit made under it, and escalate to
  `{escalation_owner}` with the host and its report's `writer.boot`. The gate refuses the handoff `stale` while
  that report stands (step 2's Deviation), and a process reads its executable once, so a later report of the
  same `writer.boot` names no build either.
  A target's pair whose line holds no word `limits` states none: no comparison holds the transfer to it (What the
  code does). A target whose limits cannot hold the owner's set then takes the shard, its warm load refuses the
  owner's checkpoint, and it serves none of the objects the owner held, where its start holds as where its cold
  fallback drops the checkpoint. So have the target's pair state its limits ahead of step 2.
  A target whose process runs a standby's wait writes them in its first view period (What the code does): wait out
  that period behind its start and read the line again.
  A target that runs the owner program writes none at any restart: compare the `volume_bytes`, `keys_max`,
  `object_bytes`, `owners` and `clock` of its owner file with the owner's: the three keys that size a plan's storage
  (`SIZING` of the owner's plan), the count of the owners that share the volume and the clock that dates a fill's life. Send nothing while one
  differs, and record that no comparison of the code held this handoff.
  Read the five keys once on each of the two hosts, at the path that `{owner_inventory}` gives for that host's
  owner file, as the owner's user or as root, since the owner refuses a configuration that its group or others
  can read:
  `grep -E '^(volume_bytes|keys_max|object_bytes|owners|clock)=' {owner_config}`.
  Each host prints one line for each key that its file holds, and the comparison holds where each key's line is
  equal on the two hosts; record the lines. None of the three sizing keys has a default: the owner's loader
  refuses a file that lacks one of them or holds one twice, so a configuration that it admits prints each of them
  once. `owners` has the default 1 and `clock` the default `fixture`: read a file that prints no such line as `owners=1` or `clock=fixture`, and record that. A file that
  prints anything else is no such configuration: send nothing, record what it prints and escalate to
  `{escalation_owner}`.
  Behind the end of a loss attempt on the same volume the loop names no host
  standby on an entry that the volume held at that time, the former owner's among them, until one tick and
  `detach_settle_us` have passed behind the survey that dated the end (`ZoneLoop::detach_reaches` in
  `failover/zone_loop/reclaim.rs`), since a detach request of the attempt can still name that host's instance. A host
  that returned to the volume behind a gone entry waits as long behind the first two surveys of a restarted loop. The
  gate refuses a handoff of the shard `no-standby` until then: wait, and read the record again. A record that names a
  spare whose receipt awaits its flip, and an active volume with a recorded modification, refuse the transfer write
  as well (`admits_transfer` in `host/lane.rs`): stop, and take the shard by its row.
  A target whose report reads `schema` 10 while the process that waits for the shard on it, or that process's
  supervisor, runs a build with the eight end labels of link version 10: stop here and release `{directory_lock}`
  with no edit made under it; the handoff would stay unverified (step 4, condition 6). Such a host is a target
  once both run a build that writes link version 11. The gate reads the build of neither (`Gate::handoff` in
  `failover/rollout/gate.rs`), and the read of the two builds is `TBD - BLOCKS EXECUTION`.
  What this runbook states of a report of schema 10 and of a build that writes link version 11 holds for a
  report of schema 11 or 12 and a build that writes link version 12 or 13, which carry the same ended exit and end labels:
  the gate reads these schemas by the same rules.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the records.

### Step 2: Request the handoff

- **Effect:** REVERSIBLE until the transfer write. Behind that write a second handoff alone returns the ownership, and
  what a cold start of the target gives up does not return (step 4). A reopen of the deploy phase and an abandon that
  the Deviation reaches keep the class that [RB-wave](RB-wave.md) steps 3 and 7 give them, IRREVERSIBLE
- **Precondition:** step 1 on a fresh read. `{directory_lock}` is held from step 1's read of `{directory_file}`
  until this step's decision and its admitted target are recorded, so no drain edit lands between the target's
  proof and its admission. `zone_hold` reads `false` in `{directory_file}`, read under that lock by a filter that
  prints `version` and `zone_hold` alone, and the zone's document reads `holds.operator` false at a
  `directory_version` equal to that file's `version`. Where the file reads true, send no
  request: under the operator's zone hold the gate admits no new handoff, and refuses it `operator-hold` where
  its tick reaches that check. Release `{directory_lock}` with no decision to record, since the
  clear of the hold takes that lock ([RB-zone-hold](RB-zone-hold.md) step 1), wait for the clear and start again
  at step 1; where the hold still stands at that runbook's review interval, record the wait and escalate to
  `{escalation_owner}`. Where the file reads false and the document reads true or another version, the admission
  of the file's version is awaited: release the lock the same way, wait three tick periods for a document at the
  file's version and start again at step 1, and past that wait, or under a null version, go by
  [RB-control-plane](RB-control-plane.md) step 1, which reads a refused directory. The reading spares a request the gate would refuse and fences nothing: the gate refuses a handoff
  under a hold set behind it.
  A submission of this run is unaccounted for until a read shows its decision or a confirmed non-enqueue
  (Action): while it is queued, or its enqueue result is unknown, a later tick can still admit it. The lock stays
  held while one is unaccounted for, and each release of `{directory_lock}` that this step names applies only
  where none is.
  Single reach: this handoff step is for a shard of shared reach (`Reach::Shared`); for a shard whose record states
  single reach (`Reach::Instance` or `Reach::Attached`), send no request, release `{directory_lock}` with no
  decision to record, stop and escalate as [RB-blocker's single-reach
  stop](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one) states.
- **Target proof:** the request names the shard and the `(g, E)` of step 1's read.
- **Action:** `TBD - BLOCKS EXECUTION`. The request is the deploy gate's
  `Command::Handoff { id, shard, generation, attempts }` through `ZoneLoop::command`
  (`failover/zone_loop/deploy.rs`), delivered as one sealed request to the
  owner; no production command reaches it and its signer is unnamed (GD-1's prerequisite).
  Open each submission's entry ahead of the call that sends it, with `{directory_lock}` held: the request's id,
  the shard and the `(g, E)` it names, and the time, with the enqueue result not read. Where that entry cannot
  be written, send nothing and escalate to `{escalation_owner}`, and where no submission of this run is
  unaccounted for, release `{directory_lock}` with no decision to record and stop: the call can queue the command
  before it returns, so a send with no entry can leave a queued request that no record names. An entry whose
  enqueue result stays not read marks an unaccounted submission until a read shows its decision or confirms non-enqueue, whether or not its call was made. A
  run whose records cannot show that each of its sends has such an entry, as behind a gap in them or a
  responder who left with a send under way, counts as holding a submission that is unaccounted for: it keeps
  the lock and, if the responder leaves, is handed over so (Deviation). Such a submission may lack a request id or a time on record; without a recorded time the
  bound of the decision wait cannot be counted: escalate to `{escalation_owner}` at once, hand the run over by its
  records as they stand if leaving, and keep the lock until a read accounts for the submission itself, not just
  its shard.
  Record the enqueue result of each submission, against the request's id, before the decision is read; Evidence
  gives the records and their order. The enqueue result is the answer of `ZoneLoop::command`: it refuses a
  `Handoff` `Closed` while the deploy phase is closed and `Full` while `COMMANDS_MAX` commands wait, and
  otherwise queues it (`CommandRefusal` in `failover/zone_loop/deploy.rs`). The next tick whose deploy phase
  runs decides a queued command (`ZoneLoop::deployed`). The readbacks of the enqueue result and of the command's
  decision read `TBD - BLOCKS EXECUTION`: no production command sends the request, and none reads the outcome
  that `ZoneLoop::deployed` returns.
  If present, that outcome is the last one the open phase stored: its deploy decisions are in command order,
  each with a detail or none beside it, and it names the time of its tick, which another tick can share, but no
  tick number; a refusal names no id of the request it refused, and the ids in its detail are those of the move,
  the exit or the other unreleased action that the detail names (`TickOutcome`, `Decision` and `Detail` in
  `failover/rollout/gate.rs`); a tick that ran no deploy phase can leave the earlier outcome in place, store
  one with no decision, or leave none. So a decision is this submission's only where the read ties it to the deploy phase
  that took the submission from the queue and to the submission's place among that phase's commands. That tie
  is part of the decision's readback, and without it the submission stays unaccounted for.
- **Expected invariant:** at most `{wave_handoffs}` transfers in flight; an owner and its standby are never in
  flight together (APART in `failover/rollout/gate.rs`), beside the residual of a shard the directory omits that
  [RB-wave](RB-wave.md)'s What the code does states. Where the fresh reports of the owner host and of the target
  name two builds, the gate admits the handoff only under an installed release whose format list holds one set
  for each: a gate rebuilt from the controller's action log alone holds no release until it accepts a `Start` or
  a `Rollback`, so such a handoff reads `Refused` with `digest` there (Deviation, the third cause). Apart from
  that comparison of the two ends, the gate admits a handoff only where, for each shard the owner host owns, the
  shard record write range of the build that the standby's fresh report names holds the record's stored format
  (`standby_ready`; Deviation, the second cause, with its one exception).
- **Timeout:** the request's deadline, `{handoff_deadline}`: `TBD - BLOCKS EXECUTION` until the owner sets it.
  The value has a floor, the time of the drain it bounds: a transfer that has not withdrawn inside its deadline resumes
  `resumed-deadline`. The owner counts a request from its receipt, under the lesser of this value and the cap that its
  program sets for requests (`Deadline::of` in `failover/planned/machine.rs`), so a value above that cap gives a drain
  no more time. The 10 seconds of an owner's own roll are no such cap. No program of this tree takes requests; the
  one that first does states its cap here. One value holds for every restart and handoff of a deploy phase. The loop
  sends an action again behind the larger of this value and one report period plus a tick, on a tick on which the
  gate still delivers it. It opens no deploy phase whose `{wave_progress_us}` is shorter than that interval in
  whole ticks and two ticks more, less a microsecond (`OpenRefusal::RetryWindow`). Where the shard record names a checkpoint of the owner's tenure, the tenure's log stands at
  most half its delta region above that record's cut, 8,193 blocks of a region of 16,387, 32,769 of one of 65,539 and
  131,073 of one of 262,147 ([The delta region of a volume](../../sizing.md#the-delta-region-of-a-volume)), and no
  capture pass runs at the request, the drain
  runs no capture pass (`publication_stands` in `host/duties_roll.rs`): the floor is the stop of mutations, the
  seal of the journal's open block and one certify of the store. A capture pass under way at the request ends
  unpublished over such a checkpoint (`drop_for_exit` in the same file): it ends on its next turn with no command
  of it at the device and, where a worker encodes its units, behind that job, the request starts behind that end, and a pass whose Publish is sent is waited for. The
  tenure's time ceiling starts a pass once more than a quarter of its delta region stands above its checkpoint's cut,
  4,096, 16,384 or 65,536 blocks of those three regions. Where no such checkpoint stands, the drain takes
  the capture pass that runs already, a transfer as its own and a restart by starting behind it, or starts one. A restart waits for that pass for four fifths of its deadline, 8 seconds of 10 (`Deadline::waits` in `failover/planned/machine.rs`). Then it drops a pass that is unpublished and takes the checkpoint that the record names, the one that the tenure's start loaded among them, while the log leaves the blocks one pass lets in or a quarter of the region (`stands_apart` in `host/duties_roll.rs`). So a restart asked inside the first pass behind a start ends inside the 10 seconds, but for two cases. Past that reach the request waits on for the pass ([A larger owner](../../sizing.md#a-larger-owner) names the loads that pass it). And where `entries.pressure.ancestry` reads 4, which the ticket `chain-at-cap` reports, a tenure over a loaded checkpoint keeps its pass, since the next tenure would find no place for its suffix: a request that ends `resumed-deadline` there is sent again once `entries.checkpoint` names a capture of the tenure. Asked with no pass under way, a restart takes the tenure's own checkpoint within that same reach and stops fills for its certify alone. Past the reach it runs a pass of its own where the tenure's last pass took less than the deadline has left; otherwise it ends `resumed-deadline` ahead of any stop of fills, and the owner's line names the stage `replay` with the seconds of a pass ([RB-blocker](RB-blocker.md#a-planned-restart-held-on-the-next-starts-composition)): send it again behind the next pass. There, and behind a Publish that is sent, the floor is the pass that is left: behind a walk of the
  pool's slots, one write command and one read-back command for each run of up to 64 units on an
  EBS volume, of one unit and one more for each 41 residents of the shard:
  `2 * ceil((1 + ceil(residents / 41)) / 64)` commands, 700 for a shard of 917,504 residents, whose units the
  recovery share of 64 MiB a second admits in 2.7 s. A tenure publishes ahead of its journal's bound while
  fills go on, twice the blocks its capture pass lets in at the pace of its changes and the margin ahead of that
  bound and at most half the region (`Duties::publish_ahead`), and a tenure that restarted warm with its capacity
  more than the margin under its bound publishes at its open, so behind its first
  publication near the bound such a shard stands in the first case; it stands in the second until that
  publication, and a tenure whose pass lets in more than the whole region stands in the second wherever its log has passed half the
  region above its checkpoint's cut. A roll that comes due while a capture pass runs drops that pass over a checkpoint
  that stands so, once its other start conditions hold, and waits for the pass's end over any other. An exit that dropped a pass takes the checkpoint it dropped it for where the log has passed the half meanwhile, while the log leaves the blocks one pass lets in or a quarter of the region, and past that it runs a pass of its own or, a restart with no time for one, ends as above (`stands_apart` in the same file); the roll's cap of 10 seconds counts from the roll's own start and holds no part of that wait. A restart request that the owner receives inside 60 seconds of a restart's `resumed-deadline` waits for a pass whose Publish is sent, runs no pass over a checkpoint that stands within its reach, and drops a pass whose Publish is unsent there. Its reach is wider than the half: twice the half, 16,386, 65,538 or 262,146 blocks of the three regions, less the blocks one pass lets in at the tenure's pace and the log's margin, 1,024 blocks in each of the three, and never less than the half (`stands_apart` in the same file), the widest at which the next tenure's first pass fits the room the restart leaves it. Past that reach the request waits for the pass under way as a first request does. A transfer sent again reads the half. On a rotating disk an exit that meets a slow pass whose Publish is unsent reads the wider reach at its first request ([A larger owner](../../sizing.md#a-larger-owner)).
  The wait for the command's decision has an escalation bound of its own, counted from the submission's recorded
  time, for which the tree fixes no value: `TBD - BLOCKS EXECUTION` until the owner sets it. No count of ticks
  bounds that wait: a tick that formed no zone view decides no command and leaves each one queued
  (`ZoneLoop::deployed` in `failover/zone_loop/deploy.rs`), and the queue is the open phase's own memory
  (`Deploy` in the same file), so a loop that starts again decides none of it. Such a submission stays
  unaccounted for through the escalation of the Deviation.
  The read that would end such a hold reads `TBD - BLOCKS EXECUTION` (Deviation).
  A wait for the `HostMoved` of a standing move behind a refusal `busy`, `host-move` or `store` has `{wave_progress_us}` from the `observed_us` of the deciding tick, and a controller restart or a rebuilt gate starts that count again (Deviation).
- **Deviation:** the command's decision reads `Refused` with a reason (the decision, not the published `gate`): read
  it and stop. Where the gate holds no row under the sent id, it looks under the retry id derived from that id for a
  row whose `retry` is above zero (`Gate::replayed`). That row answers `unknown` unless its `retry` is 1, it is a
  transfer, and its shard, generation and attempt count match the command. A refusal other than `unknown` shows that
  the lookup selected neither a row under the sent id nor such a retry row under the derived id. Where the gate holds
  a row under the sent id, it reads that row first, whatever its kind, and refuses `unknown` if it is not this handoff
  of this shard at this `(g, E)`. The gate looks the id up before any other check and keeps each handoff's row as its
  receipt, a released one for its whole life and an abandoned one until the
  tick that drops its row ([RB-wave](RB-wave.md), HANDED; `Gate::command` and `Gate::shed` in
  `failover/rollout/gate.rs`), so a resend of the same command refuses `unknown` again while the lookup selects the
  same row: send under a new id. An id names one handoff for good, a dropped row's id included: the gate holds nothing
  of a dropped row, and would decide a `Handoff` under its id as a new command. A gate that takes its predecessor's handover holds the row of each unreleased or abandoned handoff (`Gate::handover`, `Gate::parted`): a copy under that id reads `Admitted` with a receipt's detail and admits nothing, so send no copy under it; it takes no receipt of a handoff its predecessor verified, so a copy of that one is decided as new: `moved`, unless a refusal below returns first. Rebuilt with no handover it holds each logged handoff as a row. A copy that waits in the loop's queue at a reopen over a gate with no halt is the case of [RB-wave](RB-wave.md) step 3's precondition on such a reopen: no `Handoff` waits in the queue at that reopen. The gate of a reopen over a latched halt holds each receipt of the gate it replaces and answers a copy from it, the receipt of an unreleased handoff that the log of its first successful rebuild leaves out included ([RB-wave](RB-wave.md) step 3). A copy of this handoff under an id the gate holds for it reads `Admitted` with the held
  action and a detail that marks a receipt (`Detail::Receipt` in the same file): that copy admitted nothing, and
  the action carries its stored admission time and target;
  an `Admitted` handoff with no such mark is an admission of the deciding tick. The lookup runs
  ahead of the receipts' bound, so at `MAX_HOSTS` receipts a copy under a held id still answers so. On a rebuilt gate
  a copy under the id of a row the rebuild restored answers from that row, whose time is the rebuild's
  reading of its own clock. A copy under
  the id of a handoff whose retry the gate holds with no row of the handoff itself answers from the retry's row
  (`Gate::row`). No refusal shows that the record still stands
  at step 1's `(g, E)`: `receipts`, `rebuilding`, `halted` and a zone hold return before the gate reads the shard
  record, and `moved` says the record names another tenure (`Gate::handoff` in the same file). An owner's roll or a
  takeover can write one between step 1's read and the command. So read the shard record again after every refusal
  and record it; where it names another owner or another `(g, E)` than step 1's, a resend names a tenure the
  record left, and a handoff of the shard starts again at step 1 under a new id. `Refused` with `receipts` has two causes. One is the bound of the handoff receipts: the gate holds `MAX_HOSTS` (4096) handoff receipts, a retry with the handoff it replaced counting
  as one (RECEIPTS in `failover/rollout/gate.rs`). It keeps the receipt of a verified handoff for its life, and a gate that takes its handover takes none of those (`Gate::parted`); the receipt of an abandoned handoff leaves on the tick that drops its row. So the receipt of a verified handoff leaves only with its gate. Reopen the deploy phase over a gate with no halt once a year or at 3,000 handoffs behind the last such reopen, whichever comes first, as [RB-wave](RB-wave.md) step 3 states that reopen and its approval. The year and the count 3,000 are assumed, the count about three quarters of the bound. A rebuild holds the same bound: a log is refused `Length` where the rows the gate holds, merged with the log's, would hold more than `MAX_HOSTS` receipts, as a log that adds two receipts does on a gate one below the bound (`Gate::rebuild`); that refusal takes the rebuild rule of [RB-wave](RB-wave.md) step 3. The other is the budget of rows: the gate's abandoned and unreleased actions together number `MAX_HOSTS` (`Gate::check_in_place`). An unreleased action leaves that count when it verifies, and an abandoned one on
  the tick that drops its row ([RB-wave](RB-wave.md), HANDED; step 4 of RB-wave names what moves a row while
  the gate stands at the bound). `status.json` tells the two apart in the first document of a tick above the one whose deploy phase decided the command: where `gate.unreleased` and `gate.abandoned_rows` together read `gate.rows_max`, the second cause stands and the first is not ruled out, and where they read below it, the first stands. The decision names neither, and no step here frees a row: record the
  decision, leave the shard where the read after the refusal shows it, escalate to `{escalation_owner}` with the
  decision, that read and the zone, and stop until the escalation decides. `Refused` with `busy` has five
  causes (`Gate::check` in `failover/rollout/gate.rs`): the owner host stands under the controller's move
  outside the gate, which a host that took a shard over during its move does until the move's `HostMoved`
  ([RB-wave](RB-wave.md) step 3); a report of the owner host shows an exit in progress or an
  active roll on any of its entries; the owner host is the host or the target of another unreleased action, as it
  is after it handed off a shard until the gate releases that handoff's action (step 4); the target host is the
  host or the target of another unreleased action; or another unreleased action stands on this shard, which a
  restart or a handoff of the shard does that the gate admitted on the host this owner took the shard over from
  and has not released. The decision's detail names the first of the five that the
  gate matched, in that order (`Detail` in the same file): the move by its host and its id; for the first entry
  of that report that shows either, the exit by its host, shard, id and status, or, where that entry shows no
  exit in progress, the roll by its host and shard, each with whether the gate read the report fresh or stale;
  the unreleased action by its id and the host it holds, the owner host or the target; or the shard's unreleased
  action by its id and the shard. The action that a detail names can also be an abandoned one whose request the gate has not read ended: it holds its host in the gate's flight, and the gate admits no action on that host or on the target of its transfer, until a tick reads that end ([RB-wave](RB-wave.md), POSITIVE-RELEASE). Wait for the move, the
  exit or roll the detail names to end, or for the named action's release, or for the end of a named abandoned
  action's request, and send again. Except for the `waiting` cases referred to RB-blocker below, a wait for a
  named exit or roll ends, whether the detail read the report fresh or stale, when a fresh report of the owner
  host shows no entry with an exit in progress or with `entries.roll_active` true. An exit read ended for
  admission (What the code does) is not in progress. Until that read, keep reading and send no further request
  for the shard. An exit that reads `waiting` beside a withdrawal other than `planned` can last as
  long as a hold, so do not wait it out: record the handoff as refused `busy` with the decision and its detail, take
  the shard of that exit by [RB-blocker step 1](RB-blocker.md#step-1-find-the-blocked-shard), and start again at step
  1 once a later report of that host no longer shows that exit in progress. Where that exit reads `waiting` and the
  withdrawal beside it is unread, record that fact and take the same referral to RB-blocker: do not wait and do not
  send again. A wait for a named move takes the bound of
  the wait for a `HostMoved`
  behind `store`, below, counted and started again as that one is: past it with the named move still standing, record
  the handoff as refused `busy`, with no resend, with the decision and its detail, and escalate to
  `{escalation_owner}`. The shard's unreleased
  action stays through the `Resume` of the `takeover` halt that the change of owner latched
  ([RB-wave](RB-wave.md) step 5), until its own evidence or an `Abandon` releases it.
  `Refused` with `owner-in-flight`: an owner in flight stands beside its standby: the sending host, the target, or a
  standby host in flight as well. [RB-wave](RB-wave.md#what-the-code-does), What the code does, states what puts a
  host in flight. Read the shard records that name the sending host or its target standby, and the reports of their
  owners: an exit that reads `waiting` beside a withdrawal other than `planned` can keep an owner in flight for the
  life of its hold. Where no such owner is in flight, read the zone's other shard records and the reports of their
  hosts for an owner and a standby in flight together. Where these reads show no such pair, record the decision and
  escalate to `{escalation_owner}`.
  `Refused` with `standby-in-flight`: check the standbys named by the shards the outgoing host owns;
  a standby host whose own exit stays `waiting` beside a withdrawal other than `planned` can remain in flight while
  the gate still sees that entry, and a standby that is the target of another unreleased handoff counts as in flight
  too.
  `Refused` with `host-cap`: the gate holds 4,096 unreleased actions
  ([RB-wave step 3](RB-wave.md#step-3-watch-the-wave), Deviation), or, with the sending host counted once, more than
  `{wave_hosts}` hosts would take a place under the cap ([RB-wave](RB-wave.md#what-the-code-does), What the code does,
  states which host takes one). For the second, look for a host of the zone whose exit stays `waiting` beside a
  withdrawal other than `planned`, since its report can keep that host in
  the count for the life of the hold.
  `Refused` with `handoff-cap`: with the requested handoff included, the transfer count exceeds `{wave_handoffs}`;
  even after another host's handoff is abandoned, its exit can count as a transfer for the life of a hold
  if the report keeps showing `waiting` beside a withdrawal other than `planned`.
  `Refused` with `spacing`: the gate admitted another action on the owner host, released or not, or first rebuilt, less than
  `{wave_spacing_us}` ago; wait out the rest and send again. The admission checks read the whole owner host: a
  ready standby for every shard it owns, and a serving owner with no roll due or active for every shard it stands
  by for. So a refusal `no-standby`, `enrolling`, `headroom`, `placement`, `owner-not-serving`, `roll` or `stale`
  can stem from another shard of that host than the one step 1 proved: read the rows of the host's other shards
  in `status.json` before a resend. `Refused` with `digest` or `incompatible` has three causes, the first and
  the third for both reasons and the second for `incompatible` alone (`Gate::open` and `Gate::check` in
  `failover/rollout/gate.rs`). The decision's detail names the third (`Detail::Digest` and `Detail::Incompatible`
  in the same file); a decision with no detail does not say which of the first two it met, so read the inputs of
  both. The first is the zone's build input, which holds every handoff of the zone, whatever shard it names. A
  release is installed, and a fresh report of a listed host names a build that the release lists no format set
  for, or lists two sets that differ for, which reads `digest`, or a build whose listed set fails [the comparison of two builds](RB-rollback.md#the-comparison-of-two-builds) with the target's, in the direction of the command that installed the release, which reads `incompatible` (`Gate::host_halt`; the gate passes
  over a report that is not fresh and a report that names no build). While a rebuilt gate holds an unfinished
  wave or an unreleased action, the tick latches a standing halt input ahead of its commands (`Gate::latch`): the
  handoff reads `halted`, and the published `gate` reads `Halted` with the reason the tick latched, `digest` or
  `incompatible` where the build input is the first it read (the `halted` branch below). The handoff's own
  decision reads `digest` or `incompatible` where the gate holds no halt as it decides the handoff. A gate
  that is not engaged (`Gate::engaged`), as under a finished release with every action released, latches no
  halt for a build: the published `gate` keeps reading `Done`, and each handoff reads the input's reason
  (`failover::rollout::tests::rules::a_finished_release_refuses_a_handoff_while_a_host_reports_a_build_outside_its_sets`).
  A `Resume` under a new order that the same batch carries ahead of the handoff clears the halt, where a copy of a `Resume` that the gate already decided reads its first answer and clears nothing ([RB-wave](RB-wave.md), ORDERED): the handoff then reads the
  reason of the first halt input that still stands, and the tick latches that input again behind its commands.
  Record the decision and the `build.digest` of each listed host's fresh report (`{report_viewer}`), and leave
  the shard on its owner. A resend is refused the same way while such a report stands fresh, and no step of
  this procedure ends that: the build mix is the wave's or the rollback's to end ([RB-wave](RB-wave.md),
  [RB-rollback](RB-rollback.md)), so escalate to `{escalation_owner}` with the decision and the digests. The
  second cause holds with or without a release: the gate counts the standby of each shard the owner host owns
  ready only where the shard record write range of the build that standby's fresh report names holds that
  record's stored format (`standby_ready` in the same file). The range is the one the installed release lists
  for that build, and formats 2 to 4 for a build the release lists no set for, for a report that names no build
  and where no release is installed. One exception stands for a standby's build that the release lists no set
  for, and for every build where no release is installed: a standby whose fresh report names the build that the
  fresh report of the record's owner names is ready for a record that this owner's report shows it serving,
  whatever the record's stored format (`takes` in the same file). A set that the release lists for that build
  decides as above, and an owner whose report names no build gives no exception. The check reads every shard
  the owner host owns, so the record can be
  another shard's than the one step 1 proved. Read the `format:` line of the shard record of each shard the
  owner host owns ([reading a store record](README.md#reading-a-store-record)) and the `build.digest` of the
  fresh report of each such shard's standby. Record the decision with each such format and digest, and leave
  the shard on its owner: a resend is refused the same way while that standby's report names such a build.
  Escalate to `{escalation_owner}` with the decision, the shard, its stored format and the standby's digest; a
  stored format of 5, 6 or 7 beside a standby whose listed build writes formats 2 to 4 is the park over a wide
  shard record that [RB-wave](RB-wave.md) states (What the code does, and step 1), and beside a standby for
  whose build the gate reads no set, as where no release is installed, it lies outside the range the gate
  counts in that set's place, whatever that build writes, unless the exception above holds: the refusal then
  shows a standby on another build than its owner's, an owner whose report names no build, or a record of the
  owner host that its report does not show served. Where a report or a shard record of these reads cannot be read, the cause is not
  shown: record that, leave the shard on its owner and escalate the same way. The third cause is the handoff's
  own two ends (`ends_read` in the same file): the fresh reports of the owner host and of the target name two
  builds, and the gate holds no one format set for one of them, which reads `digest`, or the two sets it holds
  fail that comparison, which reads `incompatible`. The gate holds a format set for a
  build from the format list of an installed release alone. So with no release installed, as on a gate that was
  rebuilt from the controller's action log alone and has installed no `Start` since, two ends on two builds read
  `digest` whatever the two builds are, and two ends on one build pass this check. The detail tells the two
  readings apart. A `digest` detail names the target with its `build.digest` and stands for a gate that holds no
  release: under an installed release the zone's build input answers first, with no detail, for a build that the
  list holds no one set for. An `incompatible` detail names the target with its `build.digest`, the first family
  that fails and the side, the target's build (`PresentReads`) or the owner host's (`TargetReads`), whose read
  range does not hold every version the other writes. Record the decision, its detail and the `build.digest` of
  both fresh reports, and leave the shard on its owner: a resend is refused the same way while the two reports
  name those builds. For `digest`, no step of this procedure installs a release. The gate compares two builds
  only behind the `Start` of a release whose format list holds one set for each, which is a deploy wave with its
  own approvals and its own restarts ([RB-wave](RB-wave.md), from step 1), and behind it the handoff can still
  read `incompatible`. Escalate to `{escalation_owner}` with the decision, its detail and both digests, also
  where no approved release lists both builds. For `incompatible` the build mix is the wave's or the rollback's
  to end, so escalate the same way. A fresh report of the owner host or of the target that names no build reads
  `stale` at the same check, with no detail, and `stale` has other causes: read the `build.digest` of both hosts
  after the refusal. Where one names none, escalate to `{escalation_owner}` with the host, and send again only
  behind a fresh report of a new `writer.boot` of that host that names a digest. The same comparison holds an
  admitted handoff's copies and its retry (step 3).
  `Refused` with `authorization`: the gate's held wave names another zone than its view, and under that reading the gate admits no handoff and delivers no request ([RB-wave](RB-wave.md) step 4); send no copy and escalate to `{escalation_owner}`. `Refused` with `halted`: a halt is latched in the gate, which refuses every
  handoff under a new id while it stands (`Gate::handoff` in `failover/rollout/gate.rs`); follow
  [RB-wave](RB-wave.md) steps 5 to 7 and send again after the `Resume`. `Refused` with `host-move`: the
  standby the record names is under the controller's move outside the gate ([RB-wave](RB-wave.md) step 3;
  `Gate::handoff`). Wait for that move's end, which the controller's `Command::HostMoved` records, and send
  again. That wait takes the bound of the wait for a `HostMoved` behind `store`, below, counted and started again as that one is: past it with the standby's move still standing, record the handoff as refused `host-move`, with no resend, with the decision, and escalate to `{escalation_owner}`. `Refused` with `store`: the zone's store input, or the gate's rule beside a move outside the gate. `complete.store` read false on the deciding tick shows the store input; read true it tells neither from the other. The store input is a failed store read, which reads
  `complete.store` false, or a directory shard whose record the tick read absent under a slot of the standby
  census, which reads `complete.store` true (`ShardView::unread`); it holds ahead of every other check of the
  handoff and clears by itself once the read answers and the record stands ([RB-wave](RB-wave.md) step 4). The
  rule beside a move: a move outside the gate stands
  under some host of the zone and the gate's view holds no verified inventory of the zone's shard records, so
  the gate cannot show that no shard record pairs that host with the owner host, and it refuses a handoff that
  every other check admits ([RB-wave](RB-wave.md), What the code does; `Gate::check`). Read the deciding tick's store input first. Where `complete.store` reads false on that tick, or its document shows a directory shard whose record the tick read absent under a census slot, the refusal is the store input, whatever the list of moves shows: the gate reads the store input ahead of the rule beside a move. Wait for it to clear and send again, and where the list also shows a move, that move is a second blocker, which the wait below still applies to. Where that tick's store input read whole, read the gate's list of moves (`Gate::host_moves`; its readback is `TBD - BLOCKS EXECUTION`, [RB-wave](RB-wave.md) Required access). The list shows the moves that stand behind the whole tick, so a `HostMoved` that the same batch holds behind the handoff can have ended the move that refused it. Where it lists a move, record the decision and the listed moves, release `{directory_lock}` and wait for the `HostMoved` of each standing move, which the controller sends once that move has ended and which [RB-wave](RB-wave.md) step 4 escalates where the controller cannot send it, then start again at step 1 and send again; a `store` that repeats with no move standing is the store input. That wait has a bound of its own: `{wave_progress_us}` ([RB-wave](RB-wave.md) step 3) from the recorded time of the deciding tick, the `observed_us` of its document. The count reads the gate's clock, as the bounds of [RB-wave](RB-wave.md) step 3 on a move do, and does not carry across a controller restart or a rebuilt gate, whose clock may be another host's or another boot's: either starts it again, at the `observed_us` of the first reading behind it that lists the move. Past it with a move still listed, record the handoff as refused `store`, with no resend, with the decision and the moves the list still shows, and escalate to `{escalation_owner}`; a later run of this procedure starts again at step 1.
  Where the store input read whole and the list shows no move, or the deciding tick's store input cannot be
  read, the cause is not shown: record that and name no cause from the list alone. Where that tick's store input
  read whole and the list shows no move, prove step 1 again and send again. Where that tick's store input cannot
  be read, send again only once a later tick's store input reads whole and the list shows no move, behind a new
  proof of step 1; while either read shows a blocker, the wait above for that blocker applies.
  In both cases the list counts only where the gate's rebuilt flag is true at the read. The gate of a reopen over a
  latched halt, where the earlier gate has rebuilt or inherited its seed through one or more halted reopens, starts
  with that gate's standing moves, their evidence lapsed (`Gate::succeeding`). Ahead of its first successful rebuild it has restored no move from the controller's
  list; it lists those still standing, with no time. A rebuild refused after a success keeps any standing moves but
  clears the flag. While the rebuilt flag is false that list counts as unread and shows no end of a move. On the first
  open in a new process, on a reopen over a gate with no halt, or over a gate that has neither rebuilt nor taken over an
  earlier gate's moves, a gate ahead of its first rebuild holds none of the controller's standing moves (`Gate::rebuild` in `failover/rollout/gate.rs`), so
  its empty list shows no end of a move and counts as unread.
  `Refused` with `inventory`: a fresh report of the owner host or of the target lists a volume of a shard
  the directory omits whose `entries.volume_state` reads neither `retired` nor `deleted`, an unread state
  included (`Gate::check`), so the gate cannot read that shard's pair; or the report the loop holds of any zone
  host, fresh or stale, a retired host's included, lists such a volume, or listed it on an earlier tick of this
  gate, which keeps the name, and the zone's volume listing shows the owner host's instance or the
  target's attached to that volume, or cannot show that volume's attachments (for each of the two hosts apart,
  the gate does not read the listing where that host's own fresh report lists the volume solely as `retired`
  or `deleted`); or the gate holds an unreleased
  action on a shard the directory omits with that action's volume unnamed, or its names passed their bound,
  each of which refuses every handoff ([RB-wave](RB-wave.md) step 4 states the four causes). Record the decision, release
  `{directory_lock}`, read the reports and the attachment listings and escalate as [RB-wave](RB-wave.md) step 4
  states for `inventory`, and once the directory lists the shard again or a fresh report reads the volume
  retired or deleted and no fresh report lists that volume in a state that may hold a role, or that step's two reads show the end of the
  attachment of the owner host and of the target, start again at step 1, under a fresh lock and read, while the
  escalation stands as that step states. An entry that only leaves the reports ends no naming, and the gate
  refuses the handoff again. The retired or deleted reading has one exception: where the gate holds an unreleased action bound to that volume on the omitted shard and no fresh report lists that shard's volume in a state that may hold a role, the reading ends the name and starts the third cause's refusal of every handoff and restart of the zone ([RB-wave](RB-wave.md) step 4), so start again only once that cause has ended. A fresh entry that may hold a role keeps the pair named, and the named-volume checks still decide the handoff. The admitted target reads `draining`
  in `{directory_file}`, read under the same lock: the handoff gives a drained host a new role. Its action stands in
  the gate while unreleased; the target's `draining` state alone does not prevent verification. The first successful
  rebuild after a reopen over a latched halt can also end an unreleased handoff its log leaves out (step 2's
  Deviation; [RB-wave](RB-wave.md) step 3 requires step 7's proofs and approval). For an action that will not verify,
  the operator's one command is an approved `Abandon` accepted for the still-unreleased action. The admission still
  calls for escalation; on the `draining` reading alone the target proof for a live host reads
  `TBD - BLOCKS EXECUTION` ([RB-wave](RB-wave.md) step 7): escalate to `{escalation_owner}`, and move the shard off
  that host by a later handoff (step 5).
  The enqueue result reads `Closed` or `Full`, a confirmed non-enqueue: the loop queued nothing, and no tick
  decides that submission. Record the result against the request's id, with no decision to record. Where
  another submission of this run is unaccounted for, the branch below governs the run: keep `{directory_lock}`
  and keep reading, and neither stop nor start again at step 1. Where none is, release `{directory_lock}`, as
  the Precondition binds every release of this step, and stop.
  A handoff of the shard starts again at step 1 once a read shows the refusal's
  end. Behind `Closed`, the controller's record must show this loop process's deploy phase is open ([RB-wave](RB-wave.md) step 3). Behind `Full` it is the
  outcome showing a later batch of decisions from this loop (`ZoneLoop::deployed`), whose readback reads `TBD - BLOCKS EXECUTION`
  (Action). Behind either, escalate to `{escalation_owner}` with the result.
  A submission is unaccounted for (no read shows its decision or a confirmed non-enqueue): keep
  `{directory_lock}` and keep reading for its decision or a confirmed non-enqueue. Past the bound of the decision wait (Timeout), escalate
  to `{escalation_owner}` with the request's id and its enqueue result, and keep the lock and keep reading.
  While a submission of this run is unaccounted for, this branch governs every other branch of this Deviation:
  each result or decision is recorded and escalated as its own branch states, and no branch stops the run,
  releases `{directory_lock}` or starts again at step 1.
  Where the loop that queued the request has started again, no later tick decides a submission still queued at restart; the restart does not show whether an earlier tick decided the request
  (Timeout). It then stays unaccounted for until a read shows its decision: neither absence from the queue
  and the rebuilt gate nor an action under its id suffices by itself to identify this submission's outcome;
  record the decision if read, with the action's target for an `Admitted` decision (Evidence). That
  read reads `TBD - BLOCKS EXECUTION`, and the lock stays held until it shows: a restart of the loop alone, a
  later `Closed` or `Full` and elapsed time end nothing.
  A responder who leaves the procedure while a submission of this run is unaccounted for hands the run to the
  `{oncall}` who takes it, by this run's records and the submission's request id if recorded, with no release
  of `{directory_lock}` between the two holds, and escalates to `{escalation_owner}`. The
  `{oncall}` who takes the run reads its last record before any act. The act that passes a held
  `{directory_lock}` to another holder reads `TBD - BLOCKS EXECUTION`.
- **Retry or reconcile:** a delivery error leaves the action in the gate, which resends the same operation under a
  new sequence (UNKNOWN-DELIVERY); do not submit a second handoff for the shard.
  A resend, like the first copy, leaves only while the gate reads the action deliverable (`Gate::deliverable`), so a standing move outside the gate can withhold either (step 3's Deviation).
  A resend follows a read, never elapsed time alone. Where the Deviation has the responder wait and send again,
  the resend follows a read that shows the end of what the refusal waits for, or, behind `Refused` with
  `spacing`, the rest of `{wave_spacing_us}` since the earlier admission on the owner host; where no read shows
  that admission's time, the whole bound counted from the read of the `spacing` decision covers the rest, and no
  count runs from the time a document publishes for the deciding tick, which can stand ahead of an admission
  that tick made. While a submission of this run is unaccounted for, send no further request for the shard. No
  record of this step is edited on a timer (Evidence).
  The latest admission time used at refusal for another id on the owner host counts toward the rest only as a read of the gate that refused the command
  shows it: a time taken from the controller's log or from an earlier gate is no such read, and the whole bound
  counted from the read of the `spacing` decision then applies.
- **Rollback or roll-forward:** before the withdrawal the owner resumes in place.
- **Evidence:** for each submission, in this order: the request id, the shard and the `(g, E)` it names, and the
  time; the enqueue result against that id; if you read this submission's decision, the time at which you read it, on the clock that gave the submission's time, the deciding tick, its outcome time, and the decision with its detail, if any, and beside a receipt the returned action's admission time; and, if admitted, the returned action's target
  with its actual `state` in `{directory_file}`, read before the lock is released (`active` on the expected path). The gate
  takes the target from the record's standby at admission, which can differ from step 1's when the loop designated
  another standby at the same `(g, E)`; steps 3 and 4 compare against that target. A handoff that must reach the
  step 1 standby reads `TBD - BLOCKS EXECUTION`, because the command cannot refuse a changed standby. A record
  that no read showed is written as not read, and stays so until a read shows it. Each submission's entry is
  opened ahead of the call that sends it (Action). Each hand-over of the run is recorded with both persons, its
  time, the step and the branch the run stands at and the holder of `{directory_lock}` behind it.
  A run whose records cannot show that each of its sends has its entry (Action) records that finding as an
  entry of its own, with the request id and the time written as not read where no record shows them, and the
  read that accounts for that submission is recorded in that entry. The read of a `spacing` decision is
  recorded with its time, which the whole bound of Retry or reconcile counts from when the refusing gate's earlier admission time is not shown.

### Step 3: Watch the exit

- **Effect:** READ-ONLY
- **Precondition:** step 2.
- **Target proof:** the owner's entry for the shard whose `entries.exit.operation` reads the id of step 2's
  `Admitted` action at `entries.tenure` `(g, 2E)`; or, in a report of schema 10, an entry for the shard on the
  owner's host whose `entries.ended_exit.operation` reads that id and whose `entries.ended_exit.tenure` reads
  `(g, 2E)`. Read the status and the withdrawal cause from the same one of the two, and never take the entry's
  own `entries.tenure` for an ended exit's. `entries.exit` alone serves a report of schema 9, a process that
  still runs and the `resumed-*` statuses, which no ended exit holds.
- **Action:** on each report of the owner's host read each entry for the shard. Where the owner's entry shows
  `entries.exit`, read its operation and status with the entry's tenure and `entries.withdrawal`. Where any entry shows
  `entries.ended_exit`, a standby's among them, read that field's operation, status, tenure and withdrawal together,
  whatever the entry's own role
  ([reading a host report](README.md#reading-a-host-report)). Under the id of step 2's action the status reads
  `received`, `draining`, then `withdrawn`, `waiting` and `exited`, or `resumed-<reason>`, or
  `restarting-<reason>`, or `overtaken`. Within one owner process, the entry holds the last accepted request and its
  current status until the owner accepts a different operation; a new owner process starts with no exit. So a status
  under another operation id is another request's,
  an earlier or a later one, and says nothing of this handoff. The gate reads the same way: it matches every status on the action's id (`handled` and `resumed` in
  `failover/rollout/gate.rs`).
  A status counts for this handoff only from the owner's entry for the shard whose `entries.tenure` stands at
  the action's tenure, `(g, 2E)` for step 2's `(g, E)`, under the id this step watches, that of step 2's action
  or of its retry (Deviation): the same id on another shard's entry, at another tenure or with the tenure not
  read supplies no status of this handoff. In schema 10 a status at or past the withdrawal counts as well from
  `entries.ended_exit` of an entry for the shard on the owner's host, where that field's own operation reads
  the id and its own tenure reads `(g, 2E)`, whatever `entries.tenure` the entry itself reads: once the owner's
  process has ended, the exit stands there alone. The gate's `handled` reads the same entry: it reads `entries.exit`
  on an entry for the shard at the action's tenure, in the owner's fresh report (`admitted_entries` in
  `failover/rollout/grade.rs`; [step 4](#step-4-verify-the-target-serves)'s condition 2). Where the shard
  record names the target, also read the target's entry for the shard and its active volume, in its fresh
  report, against every field of the held-load form in the Target proof of [RB-hold-device](RB-hold-device.md)
  step D1, ahead of the Deviation's exception for that form. Here the record must name the target as owner.
  Take the first entry for that shard and volume with role unset or `owner`, if present; `entries.ended_exit`
  does not affect the comparison. From this step until the shard's record names another host owner whose entry
  at the record's tenure reads `entries.recovery.outcome` `completed` and which passes
  [the serving check](README.md#the-serving-check) (step 4's Action), an `Abandon` of the action or no
  `Abandon`, do not stop, start or reboot the outgoing owner's instance. One start is the exception: where the
  instance is stopped already and the shard record still names that host
  owner, go to step 4's Deviation from here, whatever step 4's Precondition asks, and start the instance only as
  that Deviation states. A stop ends that owner's reports, which carry the exit this step reads. And the target
  completes its recovery by preempting that host's registration as the reservation's holder: a boot ended that
  registration on the kernel's driver; on the cache's own driver, through which an owner attaches, a hard reboot
  left it standing, and so did a stop and a start, read on one volume alone
  ([the row REGISTRATION-END](../../storage-assumptions.md#the-assumptions)), and where a boot has ended it the
  target's restart finds nobody
  holding, refuses `unheld` and parks (`hold-no-holder`,
  [RB-blocker](RB-blocker.md#a-restart-that-finds-nobody-holding)). This end is the one shard's: a host that still
  owns another shard of shared reach keeps running.
- **Expected invariant:** `resumed-*` leaves the owner serving at its tenure. `withdrawn` means the owner's authority
  withdrew while the request was received or draining. Only a withdrawal for the plan (`entries.withdrawal`
  `planned`) with no flip request can lead to a transfer job queued in that turn. The owner needs the certified read,
  the standby gate and a lane that accepts the job (`withdraw_for_transfer` in `host/duties_roll.rs`). Queueing is the
  submission in the retry's withdrawal turn below; the store call is the lane's and requires its enrollment check to
  pass (`Job::Transfer` in `host/lane.rs`). Even after a transfer write of unknown outcome,
  a later tenure of this shard can yield `exited` (`host/duties_roll.rs`); after a refused one it yields
  `overtaken`, and `exited` from a build that writes link version 10. The owner reports `overtaken` where
  it read a later tenure of the shard that is another writer's: behind a first answer to its transfer write
  that was a refusal, or in a view it sent ahead of that write and adopted while the write had no answer. For any
  other withdrawal cause this owner submitted no transfer write. That says nothing of where the shard record
  stands: `flipped`, `newer-fence` and `later-tenure` mean the withdrawal observed a later tenure of the shard
  (`Cause::shows_successor`), and a retirement cause (`report`, `force-detach`, `attachment`, `modification`,
  `restart-check`, `exhausted`) requests the flip (`Cause::requests_flip`). Read the shard record and follow that
  cause's runbook. Nothing in the product sets the modification mark of a volume record, so the cause
  `modification` shows a record that a writer outside the product marked.
- **Timeout:** `{handoff_deadline}` while the status reads `received` or `draining`: a deadline that passes there
  resumes the owner in place, `resumed-deadline` (`Planned::draining` in `failover/planned/machine.rs`). From
  `withdrawn` on the deadline bounds nothing (`Planned::status`,
  `Planned::withdrawn`): the bound is the `exit-stuck` ticket, after 90 reports of `withdrawn` or `waiting`.
- **Deviation:** `restarting-transfer-unknown`: follow [RB-unknown-write](RB-unknown-write.md) and read the
  shard record before any act; no retry of the transfer write. The old owner proceeds only by its same-host restart
  when a record read issued after the outcome still names its tenure; a record naming the target at `E + 1` ends it
  `Deposed`, and the target's restart takes over.
  `restarting-transfer-refused`: the owner requested one restart on its own tenure; the status does not show a bump
  (`perform` and `withdraw_for_transfer` in `host/duties_roll.rs`). If a tick reads this status for the unverified
  action at its admitted tenure in the former owner's fresh report, through `entries.exit` or `entries.ended_exit`,
  the gate latches `Latched::Refused` unless `Latched::Taken` or `Latched::Displaced` already stands or is read. Each
  of these readings overrides conditions 2 and 6 for this action on this gate, even after `Resume` (`refused`,
  `Latched::against` and `Admitted::read` in `failover/rollout/gate.rs`). The operator's read does not show that the
  gate read it. With no reading against the action and no bump by the former owner, a takeover from the admitted
  tenure can write `E + 1`; the target's next bump can give condition 6 if the gate reads completed `lineage` at
  `E + 2` with the end label its report schema requires. Condition 2 and the rest of step 4 are still required. A bump
  by the former owner gives a separate reason for the gate to hold
  the handoff's action: an owner that restarted on its own tenure holds `E + 1` itself, so the target completes no
  lineage recovery at `E + 2`, and the action never reads verified (`recovered` in `failover/rollout/grade.rs`),
  whether the shard stays or the target later takes it over (step 4's Deviation). It keeps its handoff slot as
  step 4 states. The first successful rebuild after a reopen over a latched halt can also end an unreleased handoff
  its log leaves out (step 2's Deviation; [RB-wave](RB-wave.md) step 3 requires step 7's proofs and approval). Where a
  read shows that end and the halt still stands, [RB-wave](RB-wave.md) steps 5 and 6 govern the halt. On the
  operator's path the action ends by an approved `Abandon` that the gate accepts while its target stands unreleased
  ([RB-wave](RB-wave.md) step 7); for a live host whose action will not verify, the target proof of that abandon
  reads `TBD - BLOCKS EXECUTION`. The `Abandon` releases the action and leaves the halt latched (`Command::Abandon`
  in `failover/rollout/gate.rs`): once the gate reads `Halted` with `progress-unverified` it refuses every handoff
  under a new id `halted`, in the whole zone, until an approved `Resume` ([RB-wave](RB-wave.md) step 6) that
  follows the `Abandon`. A tick latches a halt once more after it took its commands (`Gate::tick`), so a `Resume`
  the gate takes on an earlier tick than the `Abandon` is undone in that tick: the same halt latches again while
  the action stands unreleased. The same holds after `restarting-transfer-unknown` when the record still names the
  owner's tenure. A refusal can also reach the gate behind the record. Where a tick read the record under the target, at step 2's generation and above step 2's attempt counter, while the gate's own record of owners still held step 2's owner at step 2's `(g, E)` and the gate held this handoff sent and neither refused, resumed in place nor taken over, the handoff explained that owner change and the gate recorded the target as the shard's owner (`Gate::explains`). A gate that had recorded the owner's restart at `E + 1` first reads the target's ownership as a takeover on that tick, as below. The tick that first reads the owner's `restarting-transfer-refused` on its entry at the admitted tenure then reads a takeover of the shard. With no halt standing and no other halt reason on that tick it halts `takeover` there, a tick refused at the kept-baseline bound included; under a halt of another reason it notes the reading, and the gate halts `takeover` once behind the `Resume` that ends that halt; under a standing `takeover` halt it notes nothing. A `Resume` that the tick of the reading decides leaves the halt latched. The handoff keeps its slot (`Gate::grade_all`, `Gate::refuse`): escalate as [step 4](#step-4-verify-the-target-serves)'s Deviation states for a takeover; [RB-wave](RB-wave.md) step 5 names the halt.
  An owner that is lost after that restart changes the record and not the action's end: the record's standby
  takes the shard over at `E + 2`, the attempt counter a completed transfer ends on. That standby is the target
  while no designation behind the restart has named another host. Where the
  gate read the owner's `restarting-transfer-refused` for this operation (`Latched::Refused` in
  `failover/rollout/gate.rs`) or the owner's record at `E + 1`, no transfer of the gate explains that owner
  change (`Gate::explains`): a tick that reads the record under the target with no halt standing, and no other
  halt read ahead of it, halts `takeover` whatever the target's entry reports, and a tick under a standing halt of another reason
  notes the change, for which the
  gate halts `takeover` once behind the `Resume` that ends that halt, ahead of any admission (`Gate::note`). The gate notes the change while it is engaged, which it is while this handoff's action stands unreleased (`Gate::engaged`), and it notes a change against a kept baseline whether it is engaged or not. Under that halt the tick takes the target as the owner of a shard with no kept baseline; a
  kept baseline stands, is compared behind that `Resume` and can halt the gate then. Beside that comparison the gate
  grades the target's entry there as [step 4](#step-4-verify-the-target-serves)'s Deviation states. The grade halts
  `takeover` where the entry reads `entries.recovery.kind` `takeover`, other than on an entry
  that matches the held-load form in the Target proof of [RB-hold-device](RB-hold-device.md) step D1, which gives
  no takeover grade whatever its recovery kind. The slot stays held in either case. Where the entry reads no
  kind, or the `restart` or `lineage` of a restart the target ran after its takeover, the grade halts nothing and
  releases nothing: no entry of this history gives step 4's condition 6, so the action still ends by the approved
  `Abandon`.
  If the last status read under step 2's id was `draining`, `withdrawn` or `waiting` and the original owner's host now
  reports an owner entry for the same shard and active volume one attempt above the admission (`entries.tenure`
  `(g, 2(E + 1))`) with `entries.exit` null, this fits a same-host restart. Read any `entries.ended_exit` at its own
  operation and tenure. If the withdrawal was `planned` with no flip request and the owner could not submit the
  transfer job after closing admission, it requests the restart without a shard reread. The entry does not identify
  the transfer outcome. Before any other act, read the shard record for the current `(g, owner, E)`, captured and
  decoded as [RB-unknown-write](RB-unknown-write.md) steps 1 and 2 state. Take that capture and that decode alone and
  not that procedure:
  the evidence that opens it, an answer that never came or its alarm, can be absent here, since the owner
  may never have sent the write. Do not retry the transfer write.
  `overtaken`: the owner read a later tenure of the shard, which another writer recorded, behind a first answer
  to its transfer write that was a refusal or in a view it sent ahead of that write and adopted while the write
  had no answer (Expected invariant). The label shows neither which of the two it was nor the write's own
  outcome: record the exit as `overtaken` and the later tenure as another writer's. The label reads in
  `entries.exit` or, in schema 10, in `entries.ended_exit`, each under its own operation and tenure. The gate
  halts `takeover` once for the action and keeps its slot, whatever the target's entry reports; under a halt
  that already stands it halts `takeover` behind the `Resume` that ends that halt. The action never verifies
  behind this label, so this step does not go on to step 4: read the shard record, follow
  [RB-wave](RB-wave.md) step 5 for the halt and escalate to `{escalation_owner}`.
  `restarting-planned` is never this handoff's status. A transfer's withdrawal leads to `exited`, `overtaken`,
  `restarting-transfer-refused` or `restarting-transfer-unknown` and to no other restart; the machine restarts
  `planned` only for a requested same-host restart or a roll (`Planned::withdrawn` in
  `failover/planned/machine.rs`). The entry's `entries.exit.operation` then names another request than step 2's: a
  same-host restart, which the deploy gate sends for a wave's action.
  `resumed-cut` can mean that a device write of the owner's tenure ended without a posted success (What the code
  does). The label does not tell it, twice in a row either: a refused Publish, a refused certify and a failed cut
  check read the same. An `entries.roll_due` that reads true from the resume on fits such a write and does not prove
  it, since a bound of the tenure sets the flag as well. The owner's own roll then moves the record to `(g, E + 1)`
  under the same owner, one view period behind the resume at the earliest, and the gate's retry reads `moved`; a
  retry that reaches the owner ahead of that restart reads `resumed-cut` again. End this handoff, as the passage on a
  second resume below states, and start again at step 1 at the new tenure. Where the owner's tenure stands and
  `entries.roll_active` stays false, read what holds the roll in the `handoff-due` row of
  [RB-route-deploy](RB-route-deploy.md). This runbook holds no step that restarts one owner outside a wave:
  `TBD - BLOCKS EXECUTION`.
  `resumed-*`: read the reason. `resumed-target` reads that the target's recorded limits cannot hold
  the owner's set: the owner compared them ahead of the stop of fills or at an acknowledgment ahead of the
  withdrawal, consumed no attempt and serves on. The gate's one retry toward the same target resumes again and halts
  `resumed-twice`.
  Read the target's limits on its pair's line of the active volume's record in `kestrike-record`, behind the word `limits`, beside the owner's own.
  A `largest_units` below the owner's is an `object_bytes` in the target's owner file below the owner's. An `admitted` of `false` is a target whose vetting step refused the records as it stated its limits; its exit names what the step refused.
  A target whose process runs a standby's wait (What the code does) writes its pair in its first view period: set the target's `object_bytes` to the owner's value or above, or repair what its vetting step refused, restart the target's process, wait for its pair to state the new limits with `admitted` `true`, and start again at step 1.
  A target that runs the owner program writes no pair at any restart, so wait for none: its pair states limits again only at an enrollment for a new attach of its host, by a process whose wait runs. The handoff toward that target stays refused: escalate to `{escalation_owner}` with both pairs' lines, and follow [RB-wave](RB-wave.md) step 5 for the retry's `resumed-twice` halt.
  A target that restarted with limits that hold the set is refused on the limits of the process before it from that restart until the write of its first view period.
  A statement that the target writes behind the owner's last comparison meets the transfer job's own comparison (What the code does): the exit then reads `restarting-transfer-refused`, above.
  The gate keeps the action and admits its one retry by itself, with no further
  command, once `{wave_retry_us}` has passed since it read the resume and while the record still names the owner,
  the tenure and the target (`Gate::retry` in `failover/rollout/gate.rs`); until then it reads `Held` with
  `resumed`, or `moved` when the record changed. Where the gate holds the handoff's target as the shard's owner, as the passage on a refusal behind the record states above, the tick that first reads the resume in place reads a takeover of the shard and halts or notes as it does for a first `restarting-transfer-refused`, and the handoff keeps its slot (`Gate::grade_all`). From then on the gate checks the retry on each tick on which it
  reaches the retry (`Gate::advance`): a gate that waits for its rebuild, holds a latched halt or stands under a
  zone hold reaches no retry on that tick, it reaches none for an action whose resume it has not read, and a
  retry scan ends at the first retry it admits. A
  late check that reaches the inventory tests refuses the retry `inventory` while a fresh report of the owner
  host or of the target lists a volume of a shard the directory omits whose `entries.volume_state` reads neither
  `retired` nor `deleted` (`Gate::check_in_place`), and under each other cause of step 2's `inventory`: for either
  the owner host or the target, the volume listing shows its instance attached to a volume named under such a
  shard, or cannot show that volume's attachments, unless that host's fresh report lists the volume solely as
  `retired` or `deleted`; the gate holds an unreleased action on such a shard with that action's volume unnamed,
  or its names passed their bound. Behind those checks the gate refuses the retry `store` beside a move outside the
  gate on a view without the verified inventory of the zone's shard records, as step 2 states for a first
  handoff: behind the zone loop that refusal ends only at the `HostMoved` of each standing move, and the store's
  reads do not clear it ([RB-wave](RB-wave.md) step 4). The published `gate` pair is the zone's one answer for the tick and names no
  action: a latched
  halt and a zone input read ahead of every retry, and of several resumed actions the pair reads the refusal of the first in admission order (`Gate::advance`), or `store` where that refusal waits beside a standing move outside the gate, on a view without the verified inventory of the zone's shard records, so `Held` with `inventory` alone does not show that this
  handoff's retry was refused. Read non-admission of the retry, and nothing of a refusal, from this observation:
  the rebuilt gate's action list shows step 2's action unreleased, with no matching retry under the id the gate derives from it
  (`Gate::unreleased` and `retry_identity` in `failover/rollout/gate.rs`); its readback reads
  `TBD - BLOCKS EXECUTION`. A copy of step 2's `Handoff` is no such observation by its decision alone: where the
  gate holds the retry and no row of step 2's action, the copy reads `Admitted` with the retry's action
  (`Gate::row`), so read the returned action's `retry` first, and a count of 1 shows the retry admitted. The
  list shows that much of the tick it is read on and no more: it holds no reading
  of a resume, which this step's Action reads from the owner's entry as `resumed-<reason>` under the id of
  step 2's action, and it shows no cause for a retry it does not hold. The published pair is no such reading:
  a zone hold such as
  `control-plane` or `store`, a `moved`, an earlier refusal of this retry such as `headroom`, or the refusal of
  another resumed handoff can stand in it. A report is none either: an entry of such a volume in the fresh
  report of the owner host, or of the target of step 2's `Admitted` action, shows a cause the check refuses,
  and the owner's entry reads the first operation's `resumed-<reason>` both while the gate refuses the retry
  and after the gate admitted the retry and sent it, until the retry's copy reaches the owner. While the gate's
  record is unread, the retry counts as admitted and sent, and its transfer write as submitted with an unknown
  outcome: an owner that takes the retry can withdraw and submit that write in one turn (Expected invariant).
  Send no new `Handoff`, send an `Abandon` only under [RB-wave](RB-wave.md) step 7's proofs, and read the
  shard record before any other act
  ([RB-unknown-write](RB-unknown-write.md)). That state has a bound of reads and none of time. It ends when
  the gate's record shows the retry not admitted, when the owner's report names the retry's id, which this step
  then watches, or when a shard-record read names a tenure later than step 2's `(g, E)`. The time a sent copy
  can stay in transit is the bound of
  [RB-activation](RB-activation.md#step-7-a-planned-request-in-transit-has-a-bound), which reads
  `TBD - BLOCKS EXECUTION`: until it is stated, escalate to `{escalation_owner}` once the state has stood for
  `{wave_hold_alarm_us}`, and keep reading. Here “submit that write in one turn” means queue the retry's transfer job.
  Count its write as submitted with an unknown outcome because the lane may already have called the store, not because
  the queueing shows that it did (`Job::Transfer` in `host/lane.rs`). The gate's record holds no reason of a refusal
  (`Admitted` in
  `failover/rollout/gate.rs`), so no reading shows that the gate refused this retry `inventory`. Two reads show
  a possible blocker and no more: the gate's record shows the retry not admitted, and a fresh report of the
  owner host, or of the target of step 2's `Admitted` action, holds an entry of such a volume, a cause the
  check refuses. Read the shard record first, against the owner, the `(g, E)` and the standby step 2's action
  was admitted at: the gate refuses the retry `moved` ahead of its other checks where the record names another
  owner, tenure or standby (`Gate::retry`), and that case goes to [RB-wave](RB-wave.md) step 4's `moved` and
  not to this route. Then make a third read: a shard-record read issued after the read of the gate's record
  names step 2's owner at its `(g, E)` with its target as standby, and a record that names another owner,
  another `(g, E)` or another standby goes to
  [RB-wave](RB-wave.md) step 4's `moved`; a change of another field moves nothing, and a record that cannot be
  read is no proof of a move.
  RB-wave step 4 takes that referral only where the published `gate` pair reads `Held` with `moved`: its
  Precondition asks `gate.state` `Held`, and its `moved` input asks that reason, as RB-wave step 7's proof 2 does outside a latched `takeover` halt of a resumed handoff. A
  latched halt and a zone input are read ahead of every retry, and of several resumed actions the pair reads
  the refusal of the first in admission order (`Gate::advance`), so the pair can read `Halted`, `Held` with
  another reason, `Verifying` or `Admitting` while the record stands changed. Under `Halted` or such a `Held`
  follow the step the pair names, RB-wave step 5 for the
  halt or step 4 under the hold's own reason; under `Verifying` or `Admitting` follow no other step. In each
  case keep this step's record open: the action stays unreleased and
  keeps its handoff slot, so send no new `Handoff` and no `Abandon`, and read the pair and the shard record
  again on each tick. The wait ends when the pair reads `Held` with `moved`, which RB-wave step 4 then takes,
  or when a shard-record read names step 2's owner, `(g, E)` and standby again, which returns the retry to this
  step's wait. Where neither shows within `{wave_hold_alarm_us}` of the read that found the record changed,
  escalate to `{escalation_owner}` with both shard-record reads, the owner's `resumed-<reason>` entry and the
  pair as read, and keep reading.
  Where the record stands as admitted and both reads hold: the action stays unreleased and
  the gate checks its retry again on each tick on which it reaches the retry, no new `Handoff` is sent, the
  retry's id below applies once the
  gate admits the retry, and the reports are read and escalated as [RB-wave](RB-wave.md) step 4 states for
  `inventory`, with the escalation naming the refusal as one that no reading shows: a zone hold or another
  refusal of this retry can stand beside the entry. The
  retry is a request of its own under another operation id,
  which the gate derives from step 2's id (`retry_identity` in `failover/rollout/gate.rs`); the readback of that
  id, the gate's action list, reads `TBD - BLOCKS EXECUTION`. Watch the retry from this step's start under its own
  id. Until the retry reaches the owner, the entry still reads the first operation's `resumed-<reason>`: that is
  the first resume, not a second one. A second resume halts the gate `resumed-twice`. That halt ends the same way:
  an approved `Abandon` of the action, which releases its retry, then an approved `Resume`. Ending the handoff
  before its retry needs an approved `Abandon` of the action too. The target proof of either abandon is
  [RB-wave](RB-wave.md) step 7's. For a live host that step holds a proof for a resumed action under a `moved`
  hold and for a retry under a `resumed-twice` halt, each read first from the owner's report of the operation;
  while the gate reads `Held` with `resumed`, the target proof reads `TBD - BLOCKS EXECUTION`.
  Where the status of a rebuilt gate counts an unreleased transfer (`gate.rebuilt` true beside `gate.transfers` above 0) and no report names its operation, record the count and get the controller's record of that transfer's admission ahead of naming its shard or deciding whether a copy of its request can be sent: the status names no action.
  Step 2's decision reads `Admitted`, and no report of the owner shows an entry whose `entries.exit.operation`
  reads that action's id and whose shard and tenure match the action, nor one whose `entries.ended_exit` reads that id at the action's tenure: this step's record reads "admission, no matching owner receipt observed".
  Here and in the wait on the retry above, a report shows the id of step 2's action, or of its retry, for this
  action only in the owner's entry for the shard whose `entries.tenure` stands at the action's tenure,
  `(g, 2E)` for step 2's `(g, E)`, or in the `entries.ended_exit` of an entry for the shard on the owner's
  host at that field's own tenure `(g, 2E)`: the same id on another shard's entry or at another
  tenure is no receipt of it. `Admitted` alone does not show that this decision admitted the action: a
  `Handoff` under an id the gate holds for a transfer of the same shard at the same `(g, E)` reads
  `Admitted` with the held action, a released or an abandoned one included, and admits nothing new (`Decision`
  in `failover/rollout/gate.rs`). Classify by history only if the detail is unread. So read the decision's
  receipt mark first (step 2's Deviation): where the detail marks a receipt, record the decision as a known
  receipt, whatever the earlier records show; where a read shows the decision with no such mark, record an
  admission of the deciding tick; where no read shows which it is and step 2's Evidence shows an earlier
  admission of the returned action, record the decision as its receipt; where an earlier submission may have
  admitted it, record only a possible receipt and keep the run at step 2 while any submission is unaccounted
  for; count the bound below from the returned action's admission. A receipt admits and sends nothing of its
  own: where the records of that earlier submission show its action released or abandoned, no copy is in
  transit under this decision and the wait below does not start. Record the receipt with that action's end as
  those records show it, send nothing further under the id, and go on from where those records end: at step 3
  for a retry still to watch, at step 4 only where its Precondition and
  Target proof hold, and at step 1 under a new id behind an `Abandon`, where the shard is still to move.
  Three limits bind this receipt. Count the decision as the earlier submission's receipt only if the records trace the returned action to that admission. An action that its retry replaced is released while the retry stands (`Gate::retry` in
  `failover/rollout/gate.rs`): where those records show an unreleased retry or leave one possible, follow the
  paragraph above on the retry, watching an identified retry under its own id and counting its copy as in
  transit only until an ending read. And an `Abandon` in those records opens step 1 under a new id only where they hold
  the abandoned action's accounts ([RB-emergency-stop](RB-emergency-stop.md) step 4), the transfer write its
  former owner may have submitted among them, under the retry's operation id where the `Abandon` ended a retry
  that had replaced the action: behind a release, step 4 requires its Precondition and Target proof; where an `Abandon` is relied on
  without those accounts, or where no retry remains to watch behind a release and step 4's Precondition does
  not hold, send nothing further, record what those records show and escalate to `{escalation_owner}`.
  The decision shows the admission and nothing of a delivery: the action's first copy leaves on a later tick than
  its admission (LOGGED-FIRST in `failover/zone_loop/deploy.rs`) and only while `Gate::deliverable` holds
  (`failover/rollout/gate.rs`), and no read of this step tells a copy not yet sent from one in transit or from
  one the owner did not take. A copy also waits while, for a shard that the owner's host owns, the handed shard
  among them, the tick's volume listing holds no row of that shard's active volume that reads whole and shows the
  instance of that shard's standby, which for the handed shard is the target (`standby_ready` in
  `failover/rollout/gate.rs`): a row that cannot be read holds it `control-plane` and a row without the instance
  `enrolling`, so the row of another shard of that host holds the copy as the handed shard's row does, and a zone
  whose listing
  stays unread holds every copy, and its wave, for as long. A standing move outside the gate holds a copy as well, a first one and a resend alike: while the gate's list shows a move and its view holds no verified inventory of the zone's shard records, the gate withholds the copy `store` where every other check admits it ([RB-wave](RB-wave.md) step 4 states that rule, its end at the `HostMoved` of each standing move, and that it stops no progress bound). A copy and a retry also wait while the two ends of
  the handoff fail step 2's third cause on the tick's reports (`ends_read`): `incompatible` or `digest`, or
  `stale` for an end that names no build. On a gate that holds no release, as one rebuilt from the controller's
  action log alone, an admitted handoff between two hosts on two builds is held `digest` whatever the two builds
  are. That handoff is unreleased, so the gate refuses the `Start` of every release `busy` while it stands: a
  `Start` is no way on for an admitted handoff. It is released on its own evidence where a copy left ahead of the
  rebuild, or by an approved `Abandon` ([RB-wave](RB-wave.md) step 7), whose proof for a live owner that no copy
  reached reads `TBD - BLOCKS EXECUTION`. Escalate to `{escalation_owner}` with the action's id and both digests;
  a held handoff that has not resumed can halt the gate `progress-unverified` past `{wave_progress_us}`
  ([RB-wave](RB-wave.md) step 5). For cases not routed above, use these counts. With the detail read, take the
  first matching acceptance for the withdrawal: Where a read shows that the decision carries no receipt mark,
  read the decisions of its tick for an accepted `Abandon` of the same id behind the handoff, tied to that
  command as step 2's Action ties a decision: such an `Abandon` withdrew the admission in that tick, so no
  copy leaves, the request counts as not sent and the wait below does not start. In every other case the
  request counts as sent and in transit: send no second `Handoff` for the shard (step 2's Retry or reconcile),
  send an `Abandon` only under [RB-wave](RB-wave.md) step 7's proofs, and read the shard record before any
  other act. Detail unread: keep the in-transit count; send no second `Handoff` for the
  shard (step 2's Retry or reconcile), send an `Abandon` only under [RB-wave](RB-wave.md) step 7's proofs, and
  read the shard record before any other act. The state ends when the owner's entry for the shard at the admitted tenure names the action's id,
  which this step then watches, or when a shard-record read names a tenure later than step 2's `(g, E)`.
  While the state stands, the owner reads live and its report holds its entry of the shard at step 2's `(g, E)`
  with no exit of the action in progress, the zone loop takes the shard's standby steps again where the
  target reads lost or its attach of the active volume ended, where the record names another standby than the
  target or none, where the target's live attach holds no enrolled pair, and where another host's census entry
  displaces a target that reads live again (`held` in `failover/zone_loop/deploy.rs`). The silence of the
  target's host beside a healthy instance ends no hold by itself, since a copy of the request that left ahead of
  it can still be taken. A report that lacks that entry, or that the loop could not read, keeps the hold, and so does a report that holds in that entry's place the final entry of an incarnation that ended held, which can stand at that `(g, E)` and shows nothing of the action's exit (`VolumeEntry::held_shape`; `idle` in `failover/zone_loop/deploy.rs`). The hold ends on the owner's own entry with no exit of the action in progress, on a shard record that leaves step 2's `(owner, g, E)` or on a command that ends the action, and no halt of the gate ends it: under the final entry of a refused restart or of a hold on an unloadable load the gate halts `restart-refused` on the tick that reads the entry, and under a report with no entry of the shard or the final entry of a hold on a collided or metadata-failed load it halts `progress-unverified` at the action's progress bound where no other halt stands. The lifted hold is no designation. Behind a lost or ended target the loop
  reserves another host where one qualifies, and the shard has another standby, while the action waits for its
  `Abandon`, once a shard-record read at step 2's `(owner, g, E)` names it; until that read the shard has none.
  Behind a live target with no enrolled pair the loop keeps that target the one candidate while no other host
  holds the shard's census entry, and the request can
  still be delivered once the pair enrolls. While the record names another standby than the target, the deploy
  phase sends no copy of the request (`Gate::deliverable`). A copy already in transit that reaches the owner
  then resumes `standby` in place where the owner reads that record before its certify commits (What the code
  does); a designation that commits between the certify and the transfer write makes the store refuse that write,
  and the owner restarts once on its own tenure (`restarting-transfer-refused`), or reads
  `restarting-transfer-unknown` where the write's reply is lost.
  It ends too where the owner's entry for the shard names, in place of the action's id, the id of the action's
  retry: the gate admits one retry by itself behind a resume it read, under the id it derives from step 2's
  (`Gate::retry` and `retry_identity` in `failover/rollout/gate.rs`; the readback of that id reads
  `TBD - BLOCKS EXECUTION`), and the paragraph above on the retry then applies. An entry under an id that no
  read shows to be the retry's does not establish receipt of the retry (Action). A later tenure shows no receipt and no release.
  Record that read: where the record names the target and step 4's Precondition holds, go on at step 4;
  otherwise record the owner and the tenure it names, send nothing further and escalate to
  `{escalation_owner}`, and the action or its retry keeps the handoff slot while unreleased; approval alone does not show an
  accepted `Abandon`
  ([RB-wave](RB-wave.md) step 7).
  The wait on the retry above ends at a later tenure in the same way: record that read and route it as this
  paragraph does.
  While it is unreleased the action keeps its handoff slot, and past `{wave_progress_us}` the gate
  can halt `progress-unverified` ([RB-wave](RB-wave.md) step 5), which shows no delivery either: escalate to
  `{escalation_owner}` there, and keep reading.
  Where `{wave_progress_us}` has passed since the admission with none of these ends read and the published `gate` pair
  reads no such halt or was not read, escalate to `{escalation_owner}` all the same, with the last report read,
  the shard-record read and the pair as read or that it was not read, and keep reading. That count from the
  admission is the operator's own limit at this step. Step 4's Timeout sets one more, from the time at which step 2
  read the admission: both bind, and the one that passes first asks for the escalation. Where no record gives the time
  of the admission itself, count from the submission that admitted the action or may have admitted it, which stands
  ahead of the admission. The gate's count is another: it runs from the first tick within inventory bounds behind the
  admission on which the gate stands rebuilt with no halt and no zone hold, or from the rebuild itself for an action
  that it restored from the controller's log
  ([RB-wave](RB-wave.md) step 3), so its halt can still lie ahead. The gate latches that
  halt for this action only on an observed tick that holds no other halt and has no resume in place recorded for this action: a tick of a rebuilt gate, or in the rebuild wait the fitting tick that decides a `Resume` of a standing halt
  (`Gate::action_halt`, `Gate::latch` and `Gate::tick` in `failover/rollout/gate.rs`).
- **Retry or reconcile:** none for the operator; the gate retries a resumed handoff once.
- **Rollback or roll-forward:** a resumed owner serves at its tenure; the gate's retry or an `Abandon` settles the
  action.
- **Evidence:** the status sequence, each status with the operation id and tenure it was read under and the withdrawal
  cause from that same exit form (the entry's `entries.withdrawal` for `entries.exit`, the ended exit's own withdrawal
  for `entries.ended_exit`; record `null` for an absent cause); where no report
  showed step 2's action id for its shard at its admitted tenure, "admission, no matching owner receipt observed",
  with the last report read, if any, and the shard-record read.
  A report counts for this record as the Deviation counts it, by the owner's entry for the shard at the
  action's tenure or by an ended exit at that tenure, and the record says which of the two fields gave each status. Where the Deviation records the gate's receipt or possible receipt in place of a new admission,
  this record reads so. Where the wait after `Admitted` with no matching owner receipt ended, the record names its end: the
  report that named the action's id or its retry's, or the shard-record read at the later tenure. Behind the escalation past the progress bound it holds the
  `gate` pair as read, or that it was not read.

### Step C1: Start the shard's clients toward the target

- **Effect:** REVERSIBLE
- **Precondition:** a read of the shard record issued behind the withdrawal that step 3 watched names the
  target owner. The target is another owner process, on another host, and answers at the address of its own
  network interface. A client process reaches the hosts that its one slot lists and no other: its
  configuration holds one slot, with one client and one peer for each host the slot lists, and a process
  takes one start
  ([the hosted client's guide](../../agents/hosted-client.md#one-owner-a-process-and-what-one-owner-holds)).
  A client process whose slot lists the target follows the shard there with no restart, where its host's
  `mappings` file held the next hop for the target's address at its own start and the target's configuration
  held the client's line at the target's start (needs 4 and 5 below); this step starts nothing for it. So from the
  withdrawal on, each client process whose slot does not list the target reads nothing of the shard,
  whatever the target serves. A unit over `kestrike-client` that names one `--peer` is such a process: its one slot lists its one
  peer. Three things end that: this step's start of the process toward the target; a
  second client process of the same service that stood ready toward the target ahead of the handoff (Expected
  invariant); or the shard's return to the former owner (Rollback or roll-forward). Behind a takeover no
  step 3 ran: this step then opens on a read of the shard record that names the new owner, beside a shard row
  in `status.json` that reads the class `Served`. The admission, the Timeout and the release of step 4 do not
  apply, and the generation is the record's own.
- **Target proof:** the shard record names the target owner at the admitted generation, and each process this
  step starts is a client of the moved shard: its unit's `--shard` is the record's shard and its `--peer` is
  the former owner's address ([a client host](../../client-host.md#the-unit)). The former owner's address,
  to hold the word against: `TBD - BLOCKS EXECUTION`, as need 1 states. The list of a shard's client
  hosts: `TBD - BLOCKS EXECUTION`. No record, host report or field of `status.json` names a client.
- **Action:** `TBD - BLOCKS EXECUTION`. On each client host of the shard the client's unit is stopped and
  started with the target's values in its words. The start needs five things:
  1. The target's address, for `--peer`: `TBD - BLOCKS EXECUTION`. The shard record names the target by its
     fleet host number, and `{directory_file}` lists a host's `instance`, `zone`, `partition`, `color` and
     `state`. No record, host report, field of `status.json` or command prints the address of an owner
     process's network interface.
  2. The target's base port, for the port of `--peer`: the `port` line of the target owner's configuration
     file, on the target's host.
  3. The target's endpoint identifier, for `--endpoint`: the `endpoint` line of the same file.
  4. A next hop for the target's address in the client host's `mappings` file. A client's bind writes that
     file from its `--peer` words, and a start whose peer has no next hop there fails. A bind takes more
     than one `--peer`, and a start that names one `--peer` looks up its own peer's hop alone: a bind made ahead of the host's first
     client start in the boot can record the standby's hop beside the owner's, and the start of this step
     then needs no further bind. A bind that leaves one hop unresolved is refused whole, and the run that
     shows a bind of both addresses and a start over its file reads `TBD - BLOCKS EXECUTION`. On a host where a
     hosted client ran in the present boot a bind waits on the Entry conditions of
     [RB-bind-volume](RB-bind-volume.md): each such client leaves its stop unresolved there, and the owner of
     that runbook's escalation lifts the bar. The bind for this start: `TBD - BLOCKS EXECUTION`.
  5. The client's own lines in the target's files: a `client.<n>` line of the target owner's configuration
     file with the client's principal and address, and the principal's key in the key file that
     configuration names. The target reads both at its start alone, so a line added later takes a restart of
     the target. That start looks up a next hop for each client's address in the target's own `mappings`
     file, as a client's start does for its peer, so a client address that the target's bind did not record
     takes a bind of the target's host ([RB-bind-volume](RB-bind-volume.md)) beside the restart. The read
     that shows them: `TBD - BLOCKS EXECUTION`.
- **Expected invariant:** each started client's endpoint row counts a new activating READY, whose shard is the
  record's and whose tenure is the target's, and a get of a stored key ends `Complete`. A unit over
  `kestrike-client` prints no endpoint row, and its `READY` line shows its dataplane alone: its word `get`
  shows the read, where the fill set stands at the target. Its word `miss` completes no read and raises no
  count. That completed read is
  the one step 4's condition 4 waits on: the target's `entries.served` counts the reads of its tenure that
  completed, and `grade` in `failover/rollout/grade.rs` grades no transfer healthy while the count stands at 0. A
  second client process that stood ready toward the target needs no start here. The hosted configuration
  takes it as one more process with one peer, on a network interface, an arena and a CPU of its own. The
  target's files name that process's own address, as need 5 states for a started one. With no
  session its requests end `OwnerUnavailable`, and it serves the shard from the target's first READY. It
  holds for this one move: the shard's next standby is another host at another address.
- **Timeout:** the `{wave_progress_us}` of the handoff's action, shared with step 4, and with the operator's own
  limits, the one that step 3's Deviation counts from the admission and the one that step 4's Timeout sets. The
  gate counts it from the first tick within inventory bounds behind the action's
  admission on which the gate stands rebuilt with no halt and no zone hold, or from the rebuild itself for an action
  that it restored from the
  controller's log
  ([RB-wave](RB-wave.md) step 3), whether or not a copy of the request has left by then, and this step reads no
  document that shows either start:
  the halt `progress-unverified` can end this step's wait, and it releases nothing. At the first of the operator's
  own limits escalate as step 4's Deviation states, with such a halt read or not. A halt that stands
  ahead of it keeps its place, as `load-damage` does behind a target that refused its warm load: such a halt ends this
  step's wait too, and step 4 takes the target.
- **Deviation:** no holder for a client whose slot does not list the target, or one of the five things is
  missing, the hop or the line of a client whose slot lists the target among them: those clients stay at the
  former owner, and where no client of the shard reaches the target it completes no read. The action then stays
  unreleased, and where no halt stands ahead of it the gate can halt `progress-unverified` past `{wave_progress_us}`.
  A gate with a standing halt refuses every handoff of the zone `halted` (step 3's Deviation states the
  `Abandon` and the `Resume` that end it). On any standing halt end the wait and take
  [RB-wave step 5](RB-wave.md#step-5-a-halted-wave) for the reason shown: do not wait for `progress-unverified` or for
  a client's read. Escalate to `{escalation_owner}` with the record and the clients'
  words. A client the target does not admit, for its address, its principal or its endpoint identifier, opens
  no session, and with no session its requests end `OwnerUnavailable`. A target that has not come up, or
  that holds, gives the same ending: read the shard's row for the class `Served` ahead of a second start.
- **Retry or reconcile:** a start refused for its words or its mappings changed nothing at the target; read
  the refusal's line ([a client host](../../client-host.md#the-days-lines)) before a second start.
- **Rollback or roll-forward:** a second handoff returns the shard to the former owner only where the target serves as
  owner, the shard record names the former owner standby and the gate admits the action (step 4). A handoff that must
  reach the former owner and no other host reads `TBD - BLOCKS EXECUTION` (step 2). Each client that
  still names the former owner then reads the shard again. A drained
  or retired former owner takes no shard back, so behind step 5 and behind
  [RB-host-replacement](RB-host-replacement.md) only a client's start or a second client process ends the
  state.
- **Evidence:** each client unit's words before and after, its `READY` line with its `run`, and the first get
  that ended `Complete` at the target, in `{evidence_store}`.

### Step 4: Verify the target serves

- **Effect:** READ-ONLY for every read of this step. REVERSIBLE for the start of a stopped outgoing instance that the Deviation gives, behind its three reads. A bind that the Deviation asks keeps the class of [RB-bind-volume](RB-bind-volume.md) step 3
- **Precondition:** step 3 read the owner's matching exit, in `entries.exit` or in `entries.ended_exit`, as `exited` (a later tenure, not proof of the
  transfer write); or its reports stopped before one read `exited`, and the shard
  record names the target owner. In the second case the record names the target and does not show which write
  named it: where no read showed the transfer write's own outcome, the write is not attributable
  (Expected invariant). This step verifies the target, with the missing exit recorded as missing. A report of
  schema 9 shows the exit only where a seal read the exiting process's last status, so a handoff with no fault
  can leave none: the action then stays unverified while condition 2 is unread. The action or its retry keeps its
  handoff slot while unreleased. The first successful rebuild after a reopen over a latched halt can also end an
  unreleased handoff its log leaves out (step 2's Deviation; [RB-wave](RB-wave.md) step 3 requires step 7's proofs and
  approval). By command, an approved `Abandon` accepted for its unreleased target ends the action unverified; an
  abandoned request can remain in flight until the gate reads its end. Use step 7's applicable target proof: the
  former owner's live host does not by itself bar proof 3. On a report turn (configured report period: 10 s to under
  100 s with the timer defaults), the ordinary status row supplies the exit only while within its age limit from
  receipt and before a later accepted status for the same volume, even `Starting`, replaces it. The host agent can
  still report an ended tenure's last status when an unsealed count of refused capture starts, failed reads, failed
  writes or unanswered commands retains it for
  a seal, and can retain the exit as `entries.ended_exit` for a later process. The first `Starting` status of a later
  process, which carries no exit, does not end these retained readings. A later process's status whose own
  stamped entry for this volume encodes and reads `received` under another operation id takes the retained exit out in
  the turn that accepts it, also ahead of any seal. Do not use a missing exit by itself to rule out a fault or to
  judge the transfer write's outcome. That gap stands for a former owner whose agent seals schema 9. An agent that seals schema
  10 closes it where that agent seals the exit as `entries.ended_exit` in an entry of a later process of the volume
  and the gate reads condition 2 from that report while fresh, except where the gate's reading
  of the target (condition 6) came from a report of schema 9: beside that reading the gate counts
  `entries.exit` alone. Step C1 was taken for each of the shard's clients, or the client's slot lists the
  target, with the next hop for the target's address in its host's `mappings` file at its own start and its
  line in the target's configuration at the target's start, or a second client process stood ready for it. Where the
  shard record names the target owner and the target serves nothing, this step owes neither an exit nor step C1's end:
  its reads and the reads of its Deviation are open on the record alone, and they show no release.
- **Target proof:** the shard record names the target owner.
- **Action:** take [the serving check](README.md#the-serving-check) of the target. In the later of its two entries read
  `entries.recovery.outcome` `completed` and `entries.served` above 0, with the record at `E + 2` or above and the
  entry's `entries.tenure` `(g, a)` at the record's
  own tenure, `a` twice the record's attempt counter: the gate accepts a record the target bumped again within the
  generation (`grade` and `at_record` in `failover/rollout/grade.rs`). Read `entries.recovery.kind` against the
  record's attempt counter. At `E + 2` a completed transfer's target reads `lineage`: its first restart from the
  tenure the transfer wrote finds the former owner's pair holding the device, bumps the record and then preempts
  that holder (the lineage arm, steps 5 to 9 of `failover/restart.rs`). The kind describes the target's
  activation and leaves open which write moved the record: the grade's documentation names two writes that give that
  reading at `E + 2`, the transfer's and a takeover write of the withdrawn owner's tenure that ran no further
  (`recovered` in `failover/rollout/grade.rs`). `restart` at `E + 2` says the target's own
  pair already held the device at `E + 1`, which a transfer's write does not leave it. Above `E + 2` the entry
  reports the target's later recovery, `restart` after a completed transfer, `lineage` where the target's
  lineage arm held at its preempt and its rerun took the arm again, or `restart` at `E + 3` as its first
  completed recovery, behind a hold at the arm's Report #2 (the paragraph below condition 6).
  Read the shard row in `status.json` and the new standby's own report entry for the shard, role standby with
  `entries.named` true, as condition 5 reads them. Read the target's entry also against every field of the
  held-load form in the Target proof of [RB-hold-device](RB-hold-device.md) step D1, ahead of the Deviation's
  exception for that form. Take the first entry in the target's fresh report for the shard and its active
  volume with role unset or `owner`, if present; `entries.ended_exit` does not affect the comparison.
- **Expected invariant:** the generation and the active volume are unchanged. The gate releases the handoff's
  action as verified only if this gate has latched neither `Latched::Taken`, `Latched::Refused` nor
  `Latched::Displaced` for it. Each overrides conditions 2 and 6 for this action on this gate, even after an approved
  `Resume` (`Latched::against`, `Admitted::read` and `Gate::command` in `failover/rollout/gate.rs`). With those
  readings absent, `Gate::grade_all` verifies the unreleased action on the first tick not refused for exceeding a
  bound on which all of these hold, the target's entry holds `entries.retention` and states `entries.read_defects` 0,
  and that entry shows none of the four readings below the list (`grade` in `failover/rollout/grade.rs` and
  `Gate::grade_all` in `failover/rollout/gate.rs`):
  1. `{wave_window_us}` has passed since the admission;
  2. on that tick or an earlier one not refused for exceeding a bound, a report of the former owner showed the exit
     `withdrawn`, `waiting` or `exited` under this handoff's operation id, in an entry for the shard whose
     `entries.withdrawal` read `planned` (`handled` in `failover/rollout/gate.rs` must read that report while fresh).
     An `entries.ended_exit` of schema 10 gives the same reading at its own tenure and cause. The former owner's
     agent seals it in each entry of a later process of the volume until a later process of the volume reports
     an exit request of its own, at `received` too, until a record names that host owner past the exit's next
     tenure (at a later generation, or at the exit's generation more than one attempt above its tenure) once a
     sealed report has carried the exit, or until that agent restarts
     (`Agent::leave`, `Agent::passed` and `Left::sealed` in `host/agent.rs`). The two forms pair with condition 6 by its reading: a matching `entries.exit` counts
     beside a reading of either schema, and a matching `entries.ended_exit` only beside a reading made in a
     report of schema 10 and labeled `role-changed` (`Latched::releases` in `failover/rollout/gate.rs`). The gate checks the
     withdrawal cause of the entry with the matching exit, not that the former owner submitted
     its transfer write or that the write moved the record: the same exit beside another cause, or beside none,
     does not give this condition;
  3. the shard record stands at the admitted generation and at `E + 2` or above, and names the target owner;
  4. a fresh report of the target, later than the one the gate read at the admission (another boot or a higher
     sequence), holds the target's owner entry for the shard and its active volume at the record's tenure, with
     `entries.serving` `serving`, `entries.phase` neither `held` nor `parked`, nothing withheld, no refusal, no
     withdrawal and `entries.served` above 0;
  5. a new standby is enrolled: the record names a standby whose live attach of the active volume holds an enrolled
     pair, the shard row reads `Protected`, and that standby's fresh report lists the shard and the volume with
     `entries.phase` `standby`, role standby, `entries.named` true and `entries.readiness` other than
     `detached` (`standby_of` in `failover/rollout/grade.rs`), and the shard record write range that the installed release lists
     for the digest of that report holds the record's stored format, a report that carries no digest, a digest with
     no listed set, and every report on a gate with no installed release, counting for formats 2 to 4 (`standby_writes` in
     `failover/rollout/gate.rs`). The transfer write clears the record's standby, so this waits for the
     ordinary enrollment;
  6. on that tick or an earlier one not refused for exceeding a bound, the gate read the shard record at the admitted
     generation and at exactly `E + 2`, naming the target owner, with a fresh report of the target that held its entry
     for the shard and its active volume at that tenure with `entries.recovery.kind` `lineage` and
     `entries.recovery.outcome` `completed` (`recovered` in `failover/rollout/grade.rs`); an entry that matches the
     held-load form in the Target proof
     of [RB-hold-device](RB-hold-device.md) step D1 gives no such reading, whatever its recovery kind. In a target's report of schema 10 that entry must also read
     `entries.ended` `role-changed`: beside `takeover` the gate halts (Deviation), and beside another label or
     none it gives no reading. The label reads `role-changed` only where the target's wait began settled or
     read two different records of the shard under one `(g, owner, E)` ahead of the transfer, and only from a
     process and a supervisor whose build holds the label. So a good
     handoff waits for an approved `Abandon` ([RB-wave](RB-wave.md) step 7, blocked as the paragraph below
     this list states) when any of these holds: the target's wait began unsettled and read no such pair, as
     behind its supervisor's start; its earlier run ended with no label; a start of its owner process ended
     ahead of that bump, as where the store did not answer it, and the entry reads that start's end; or its owner process or supervisor
     still runs a build with the eight end labels of link version 10 under an agent that seals schema 10. A host
     whose agent seals schema 10 is a handoff target once each owner process and supervisor on it that can take
     the shard runs a build that writes link version 11 (step 1). A target whose supervisor kept `takeover`
     from an earlier attempt halts the gate although the transfer committed. In
     a target's report of schema 9 the kind alone gives the reading, so a target on a former build can verify
     behind its own takeover. The
     gate
     keeps this reading and the one of condition 2 once a
     tick made them, in either order (`Latched` in `failover/rollout/gate.rs`), so the release may come on a later tick, where the
     record stands above `E + 2` and the entry reports the target's later restart, and under a later report of
     another schema: a reading made in a report of schema 9 stays one after the target's agent seals schema 10.
     The `schema` of the report that gave the reading at `E + 2` shows which rule graded it; where that report
     was not observed, record the rule as unknown.

  Condition 6 fails closed. In schema 9 no reading but that one tells a completed transfer from a takeover by the target after
  the owner restarted on its own tenure (step 3's Deviation): both leave the record naming the target at `E + 2`
  or above. So a target's entry that reports no `entries.recovery.kind`, one that reads `restart` at `E + 2`, and
  a record the gate first read above `E + 2`, as after ticks that formed no observation or read no record of the
  shard while the target bumped again, each leave the action unreleased whatever else holds. So does a target
  whose lineage arm held after its bump, on a gate that read every tick: a refusal of the arm after its
  acknowledged bump consumed one `E` and the rerun takes the arm again at the next `E`, and a bump of unknown
  outcome may commit after its attempt held (DEVICE-FAILURE-HOLD in `failover/restart.rs`), so the target's first
  completed lineage recovery stands at `E + 3` or above and the record passed `E + 2` with no reading of
  condition 6 to make; behind a hold at Report #2 the rerun takes the plain arm and reads `restart` there. While the hold lasts it is the procedure of its own signal. A Register, a preempt or a
  Report #2 of the arm that did not complete pages `hold-recorded-holder`
  ([RB-hold-device](RB-hold-device.md#the-lineage-arm-refused)). A bump of unknown outcome pages
  `unknown-recovery-write` under check `bump` ([RB-unknown-write](RB-unknown-write.md)). A Report #2 that refused
  on what it shows fires no row and reads as the blocker `RecordedHolderHold`
  ([RB-blocker](RB-blocker.md#a-recorded-holder-hold)). A failed reread of the arm is a store hold
  ([RB-blocker](RB-blocker.md#a-restart-held-on-a-store-error)): the client reads every failed read
  `unavailable`. Where the hold's entry reaches a report the readings below this list apply. A gate that took its predecessor's record holds its readings, against the action too. A gate rebuilt from the controller's log alone holds neither kept reading for an action it restores (`Gate::rebuild` in `failover/rollout/gate.rs`): it releases the action only where it reads condition 2 and condition 6 itself.
  [RB-wave](RB-wave.md) step 7 governs `Abandon`; target ownership and a matching `exited` do not prove
  the transfer write committed. While the former owner's host is live,
  proof 3 of RB-wave step 7 is the one that can hold for this action, with no stop of that host: a shard-record read
  names another host owner at a tenure later than the action's, and that owner's entry at the record's tenure reads
  `entries.recovery.outcome` `completed` and passes [the serving check](README.md#the-serving-check). Where it does not
  hold, none of that step's proofs holds: escalate to `{escalation_owner}`. The action's id in the target proof of
  that `Abandon` reads `TBD - BLOCKS EXECUTION`.

  Which write committed is recorded apart from the other three records of this step (Evidence). Where no
  evidence of the transfer write's own outcome stands, this step's record reads "write not attributable". A
  target that owns the shard is no such evidence. Neither is the kind `lineage`, nor the gate's release of the
  action, whose verification requires that reading (condition 6): two writes give it at `E + 2` (Action). For this record an
  exit that read `exited` under this handoff's operation id is by itself no evidence of the transfer write's
  own outcome: the owner reports that status behind an acknowledged transfer write, behind a transfer write
  whose outcome was unknown and, from a build that writes link version 10, behind one that was refused, once it read a record of the shard at a later `(g, E)`,
  whatever host that record names (`Planned::withdrawn`, `Planned::status` and `ExitTracker::observe_handoff`),
  and behind no transfer write at all, where its authority withdrew for another cause than the plan while the
  request was received or draining and, with the request still tracked and unended, it read the shard at a
  higher generation or, in the same generation, at a higher attempt under another owner (`ExitTracker::observe_with`).
  One reading of this step does name the write at the observed tenure: where the record names the target at
  the admitted generation and the grade's entry for the shard and active volume in the target's fresh report
  stands at the record's tenure and shows either service at `E + 1` or the kind `takeover`, this step's
  record names the takeover's write there, as in the Deviation below (`took_over` in `failover/rollout/grade.rs`).
  A takeover read above `E + 1` names the write of the tenure it is read at and no earlier one: which write
  first moved the record out of step 2's `(g, E)` then stays "write not attributable" unless another read
  shows it. An exit that read `overtaken` under the operation id shows that the later tenure the owner read is
  another writer's, behind a refused first answer to the transfer write or in a view adopted ahead of every
  answer (step 3's Expected invariant): this step's record reads that the transfer write did not write that
  tenure, and it names no writer of the later tenure on that label.

  Four readings of the target's entry end the grade before these conditions are read, and halt the gate while the
  action stands unreleased (`took_over` and `unhealthy` in `failover/rollout/grade.rs`, `Gate::action_halt` in
  `failover/rollout/gate.rs`), the takeover ahead of the other three: `entries.recovery.kind` `takeover`, while the
  record names the target owner at the
  admitted generation and the entry stands at the record's tenure, halts `takeover` at any attempt counter above
  `E` (the Deviation below); `entries.hold` `held`, or `entries.recovery.outcome` `refused`, except under the
  `entries.recovery.kind` `fresh` on an entry that names no `entries.tenure` and reads `entries.phase` `starting`,
  halts `restart-refused` (a refusal of kind `fresh` on an entry with no tenure in phase `starting` is a fresh first
  acquisition's, of the volume the record names now, and grades nothing of the admitted action; the same refusal
  on an entry that names a tenure, or that reads another phase or none, halts as every other refusal does, and a
  hold halts beside every refusal, that one among them); an
  `entries.withdrawal` other than `planned` halts `withdrawal`; and, once the record stands at
  the admitted generation and at `E + 2` or above with the entry at the record's tenure, an `entries.load_refusal`,
  an `entries.read_defects` above 0, an `entries.retention` with `first_damage` set, `suffix_damage` above 0 or
  `omitted` above 0 or null, an unknown count, or an `entries.metadata` `open` with no `entries.retention`, which is a cold open of a target
  whose transfer's write named a checkpoint (`Action::saved` reads true for every transfer), halts `load-damage`.
  `omitted` counts the entries the target's load left out at its conversion for one of the three causes that
  [RB-wave](RB-wave.md#the-code-at-step-5) names in the code at step 5. An entry whose own deadline had finally passed at the load, under a clock reading the
  recovery trusts, counts in `expired` beside it and halts nothing, whatever its share of the load. The gate
  therefore does not see a fault that ends most members early, or all of them where a client reads a refill, as a
  trusted clock does that runs ahead on the target or ran behind on the host that wrote the members
  ([RB-wave](RB-wave.md) step 5). Read `expired` beside `omitted` and record both: where the lifetimes that the
  shard's clients set and the time since the shard's last writes do not explain `expired`, send no further
  `Handoff` toward that target and no `Start`, and escalate to `{escalation_owner}` with the entry and the shard
  record. Where `expired`
  reads null the count is unknown: `omitted` then holds those entries too, and above 0 it halts.
  The gate releases the action at neither of the two ends of a target whose warm load ended refused. Read
  `entries.flip` of its entry first: true, it is a request to retire, on which the process parks, and
  [RB-retirement step 1](RB-retirement.md#step-1-confirm-the-request) takes it. With no such request the target holds
  where the refused load's entry (`entries.metadata` `unloadable`) reads `entries.load_cause` `clock` or names no
  cause, as it does for a slot of a later version than the build reads: the bring-up ends held, the shard record
  still names the checkpoint, the target serves nothing,
  and each next start that reaches its warm load is refused again while the cause stands. A start can refuse ahead of
  that load: at `ATTEMPTS_MAX` it asks for retirement. A load refused with the cause
  `saved` or `limit` holds the same way unless the target's composition calls the cold fallback (`decide` and
  `fall_back`, module `host::fallback`), each condition of its drop holds
  ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load) lists them) and the drop's one
  exact-version write commits. The shard record's checkpoint, cut and ancestry are then cleared, which a read of the
  record shows: the refusing incarnation ends held. Where it unwound behind the commit it ends `Rerun(Unwound)`, and on
  a lab host no next start follows by itself: where the `run` ends, it ends with status 9, behind which the supervisor starts no child
  and the unit stays down until an operator has made the `reset` ([RB-activation](RB-activation.md) states what follows
  status 9). A `run` that keeps its custody has not ended
  ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load) states how it reads). The `reset` empties the store's records, so no start behind it reads the cleared record or the named
  checkpoint. Where the target's next incarnation reaches its bootstrap with no `reset` ahead of it, that bootstrap is
  cold: at a higher `E`, on the same volume, with an empty index that refills from the origin. It can still refuse, ahead
  of its bootstrap or at it: the clear does not ensure that it opens. A cold open over the cleared record gives
  up what the refused checkpoint held and also the entries that only the suffixes of that checkpoint's replay
  ancestry would recover, which the refused checkpoint did not hold. On this tree the crate's test build and a
  lab build under `kestrike_lab` run a composition that calls the fallback (`incarnate` of
  `host/incarnation.rs`), and no shipped binary runs one. Read those fields with condition 4,
  and follow [RB-wave](RB-wave.md) step 5 for the halt.
  The gate releases the transfer only on an entry that holds `entries.retention`, the account the target's warm
  load records, and that states `entries.read_defects` 0. An entry that reads `entries.metadata` `collided` or
  `metadata-failed` with no `entries.load_refusal` and otherwise matches the held-load form in the Target proof of
  [RB-hold-device](RB-hold-device.md) step D1 ends the grade inconclusive ahead of the four readings, so none of
  them halts the gate on it (`graded` in `failover/rollout/grade.rs`).
  Until its release the action keeps its slot, the gate refuses a `Start`, a `Rollback` and a
  further `Handoff` of the same host `busy`, and so it does while a retry that took the action's place stands
  unreleased and while an abandoned request is in flight, until its end is read. Where an earlier check refuses such
  a command first, the refusal names that check's reason. The bound alone does not show that the gate's halt `progress-unverified` stands; escalate without waiting for
  `progress-unverified` (Deviation below). On any standing halt end the wait and take
  [RB-wave step 5](RB-wave.md#step-5-a-halted-wave) for the reason shown: do not wait for `progress-unverified` or for
  a client's read.

  A target whose load's members have all ended. Nothing is built for this state, and the gate reads it by its standing conditions. A target whose load installed nothing and omitted nothing is released behind one completed read at its current tenure, `entries.served` above 0 in its entry at the record's tenure (condition 4), which may be a read of a refill, where every other condition of the release holds. A target that nobody reads halts `progress-unverified`, where no other halt stands, on the first tick that evaluates the bound and lies past `{wave_progress_us}` from the start of the gate's count for the action, the first tick within inventory bounds behind the admission on which the gate stands rebuilt with no halt and no zone hold, or the rebuild itself for an action that it restored from the controller's log ([RB-wave](RB-wave.md) step 3), and is not ahead of the end of the action's observation window, `{wave_window_us}`, which starts anew where a later gate takes the action over or restores it from the log, and not where a live reopen of the deploy phase over a halted gate keeps that action's row (`Gate::succeeding` in `failover/rollout/gate.rs`); `entries.retention.expired` above 0 beside `installed` 0 and `omitted` 0 says that its members had ended, and the same account with `omitted` above 0 halts `load-damage`, whatever the target served. Record the three counts and `entries.served` with the halt. The act is the act of RB-wave step 5 for a shard whose members have all ended, in its order: ahead of any put, `expired` read against the lifetimes that the shard's clients set, with an escalation and no put and no `Resume` where they do not explain it; a read of the shard, by its clients or by the operator's own put and get under the shard's one kept key, which no client names, in the form that step gives, with no INVALIDATE of that key behind it; a sealed report of the target that shows `entries.served` above 0 in its entry at the record's current tenure; and then the `Resume` (RB-wave step 6). At a handoff the read has to reach the target: a read that the former owner counted, a get that ends `Missing`, a put that is refused and a read that an entry at an earlier tenure counts release nothing. For a target whose load installed members the gate reads the same condition, a completed read of a recovered entry or of a refill; this step states that as the gate's behavior on this tree, and the put and the get are the act for a load that installed nothing and omitted nothing, and for no other. A release behind a read of a refill is recorded as that, and it is no warm recovery of the shard and counts as none. A member that ends behind the load counts in `installed` and is not told by `expired`, and no alarm row reads the count.

  An operator's zone hold
  set behind the request takes nothing back: under `holds.operator` a moved shard whose next standby needs a new
  attach, as behind a `draining` former owner where no other eligible host holds a live attach of the active
  volume that a whole listing of the volume's attachments shows, waits for that standby as [RB-zone-hold](RB-zone-hold.md) step 2 reads its row: the hold withholds
  that attach, and the action stays unreleased while no new standby is enrolled.
- **Timeout:** `{wave_progress_us}` for the handoff's action or retry ([RB-wave](RB-wave.md) step 3), for the target's
  service, the new standby and every other condition of verification. No published gate pair shows when the gate's own
  count of it begins: for a new action at the first post-admission tick within inventory bounds on which the gate
  stands rebuilt with no halt and no zone hold, and for an action that the gate restored from the controller's log at
  the rebuild, also under a hold. So the operator keeps a limit of his own, `{wave_progress_us}` from the time at
  which step 2 read the admission, or from the submission's time where its record gives no such read. Both are on the
  clock of his records; the gate's own admission time is on the clock of one run of the controller, so this limit does
  not count from it. Beside this limit stands the one that step 3's Deviation counts from the admission, by the time
  that a record of his gives for the admission itself: both bind, and the one that passes first asks for the
  escalation.
  A retry moves the limit only where a record gives the time at which its admission was read. Who takes the
  run over takes the limit with it, and where a record gives none of these times he escalates at once. He escalates at
  the limit as the Deviation states. The gate's bound
  does not replace a standing halt. Past that bound, on an observed tick that evaluates the progress bound, a seeded gate with no halt can latch
  `progress-unverified` for this action if it is still unverified with no resume recorded and neither an earlier
  watched action nor this action's own grade gives a halt (`Gate::action_halt` and `Gate::latch` in
  `failover/rollout/gate.rs`). A fitting tick in the rebuild wait can evaluate the bound behind a `Resume` of a
  standing halt.
- **Deviation:** the target refuses `Local::Ended`: see [a transfer to an ended target](#a-transfer-to-an-ended-target).
  The shard record names the target owner and the target's entry does not read `serving`, with or without that
  refusal: read the shard record and the record of its active volume, and where the volume's record names
  another shard follow [its branch](#an-active-volume-whose-record-names-another-shard). A record that cannot
  be read or decoded is unknown, and no clean pair.
  The outgoing owner's instance was stopped ahead of the target's completed recovery: read the shard record.
  Where it names another host owner, leave the instance stopped until that owner's entry at the record's tenure reads
  `entries.recovery.outcome` `completed` and passes [the serving check](README.md#the-serving-check). From then on its
  start ends no registration that the shard needs; each other shard of shared reach whose record moved from the
  stopped host to another owner holds the start the same way. A shard of `Instance` reach that the stopped host
  owns holds the start too: read [step I1 of RB-blocker](RB-blocker.md#step-i1-read-the-owners-instance) ahead
  of it, and escalate to `{escalation_owner}` with both shard records. Where the record names the target, the
  target's restart
  preempts the standing registration, as this step's Action reads it; the stopped host seals no further report, so
  an action whose exit no tick read goes by proof 1 of [RB-wave](RB-wave.md) step 7. Where the shard record still
  names the stopped host owner, that host's start is the shard's way back, behind three reads: the shard record
  names the stopped host owner; in the record of the shard's active volume that host's latest `event:` line
  reads the kind `attach`; and
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <volume id>` lists that
  host's instance under `Attachments` with `State`
  `attached`. Where the three hold and no other shard holds the start, start the instance. The boot returns the
  volume's controller to the kernel's driver, so the owner's restart waits for the bind: the unit of
  [the bind at boot](RB-bind-volume.md#the-bind-at-boot) makes it for the one state directory that it serves,
  where it is enabled and its run exits 0; a person makes every other bind as that section states, with the
  owner's service stopped until the bind has returned. A restart ahead of the bind refuses `driver` and holds,
  the next one
  behind it goes on, and that hold is no fault of the device. The owner's restart then meets its own
  registration as the holder, takes the next
  tenure by its own bump and opens warm (`failover/restart.rs`, steps 5 to 9), and its entry then reads
  `entries.recovery.outcome` `completed` and `entries.serving` `serving` at that tenure. The handoff's action
  stays unreleased behind it, as step 3's Deviation states for an owner that restarted on its own tenure:
  escalate for its `Abandon` once the shard serves. On the cache's own
  driver, the one that an owner's restart admits (`Driver::KernelBinding` in
  that file), a stop and a start of the instance left the holder's row standing and holding in four runs on one
  volume, and the owner's one start behind each opened warm; on the kernel's driver the row was gone at the start
  (the row REGISTRATION-END, as step 3 cites it). The start needs no zone loop. The takeover needs a running one
  and commits behind that loop's mark alone, which stands no sooner than 620 s behind its detach of the stopped
  host at the
  default `detach_settle_us` and `tick_us` ([the sizing page](../../sizing.md#when-a-host-or-a-volume-is-lost)).
  An owner's restart that reads nobody holding behind the start parks: follow
  [RB-blocker](RB-blocker.md#a-restart-that-finds-nobody-holding). Where the owner does not pass
  [the serving check](README.md#the-serving-check) behind the start, make the first two reads again: where the stopped host's latest `event:` line
  reads another kind than `attach`, the attach ended: record that end. It does not show whether it came ahead of the
  restart or behind it, and only the restart's own evidence shows that it parked. The standby's
  takeover is the way in either case. Where one of the three reads fails, or
  another shard holds the start, the shard waits for the takeover of the standby the record names, which commits
  only behind the zone loop's fence of the stopped host
  and its mark ([RB-host-replacement](RB-host-replacement.md) step 4's Precondition states that rule): read the
  active volume record for the stopped host's
  ended entry and the mark behind it, the shard record for the standby as owner one attempt above the stopped
  owner's tenure, and that standby's entry at the record's tenure, which this Deviation reads as a takeover. A
  moved shard whose owner parked `unheld` holds the start no longer, since nobody holds there. Where the shard
  still waits once `{wave_progress_us}` has passed, or no zone loop runs, escalate to `{escalation_owner}` with
  the shard record, the volume record and the record of each shard that holds the start.
  An outgoing host that was booted, planned or not: take no act on it but, where the shard record still names
  that host owner, the bind of its volume as above, and read the record in the same two ways. Where the boot
  left the registration, as a hard reboot did on the cache's own driver, the target's restart, the
  booted owner's own restart or, behind the loop's fence of that host, the standby's takeover goes on. Where the
  boot ended it, as on the kernel's driver, a restart that reads nobody holding parks, a takeover that reads nobody
  holding refuses `Holder(Unresolved)` behind its write of the shard record, and no code opens the shard from that
  table: follow [RB-blocker](RB-blocker.md#a-restart-that-finds-nobody-holding). A shard of single reach that the
  stopped host owns has no takeover: take it by
  [step I1 of RB-blocker](RB-blocker.md#step-i1-read-the-owners-instance).
  The target serves at `E + 1` without its own bump: the gate grades it `Takeover`; escalate.
  The target's entry at the record's tenure reads `entries.recovery.kind` `takeover`, at `E + 1` or above: the
  target holds the shard by a takeover, not by the transfer, and the gate grades it `Takeover` and keeps the action's
  slot, other than on an entry that matches the held-load form in the Target proof of
  [RB-hold-device](RB-hold-device.md) step D1, which gives no takeover grade whatever its recovery kind; escalate.
  A record at `E + 2` with this reading is an owner that restarted on its own tenure, for one after
  a transfer write that did not commit (step 3), and was then lost: its named standby, the target, took the shard
  over. Where the gate read that owner's `restarting-transfer-refused` for the operation or its record at
  `E + 1`, the owner change itself halts `takeover` as step 3's Deviation states, whatever the target's entry
  reports. Where step 3's condition for an explained owner change holds, the handoff explains that change and the tick halts for no owner change of the shard, whatever its other halt inputs read (`Gate::explains`); a later tick that first reads the owner's `restarting-transfer-refused` at the admitted tenure, or its resume in place, reads a takeover of the shard and halts `takeover`, as step 3's Deviation states. Above `E + 1` the grade reads a takeover from the kind alone (`took_over` in `failover/rollout/grade.rs`), and that reading halts again behind a `Resume` while the action stands unreleased. In schema 10 the gate also
  halts `takeover` once for the action, and keeps its slot, where the target's `lineage` entry reads
  `entries.ended` `takeover` (`graded` in `failover/rollout/grade.rs`) or the owner's exit for the operation reads
  `overtaken` (`overtaken` and `Debt` in `failover/rollout/gate.rs`): a target
  that took the shard over there and reports no `entries.recovery.kind`, or
  that restarted after its takeover and reports `restart` or `lineage`, halts nothing on that reading alone.
  Under a halt of another reason that already stands, each of the three readings halts `takeover` behind the
  `Resume` that ends that halt. A
  target's supervisor starts each run behind the takeover's end under the label `takeover` until a run serves
  or ends `role-changed`, and starts the run behind a held end under `held`. The gate halts and releases
  nothing on a report whose `entries.ended` reads `held`, and the run behind that run's end, where it is no
  hold, reads `takeover` again. A
  further change read under a standing `takeover` halt stays silent for a shard with no kept baseline once a tick that fits the gate's kept-baseline bound has read it ahead of the tick that decides the `Resume`. A kept baseline, and a change that only ticks refused at that bound have read, are compared behind the `Resume` and can halt the gate `takeover` again where the record then still names another owner, so read `gate.state` and `gate.reason` again behind each `Resume` ([RB-wave](RB-wave.md) step 6). That restart reads `lineage` if it completed by
  preempting the former owner's recorded holder, or `restart` if it completed with the target's own pair holding
  at Report #1. A takeover from the owner's restarted tenure writes `E + 2`; the target's next restart bump at
  `E + 3` is too late for condition 6. A takeover from the admitted tenure writes `E + 1`; the next restart bump
  is at `E + 2`, where completed `lineage` can meet condition 6. A matching exit without `entries.withdrawal`
  `planned` does not give condition 2. A takeover whose own write stands at `E + 2` or above, as one from the owner's
  restarted tenure does, is not released by the gate either: its next restart bump stands at `E + 3` or above, so
  none of its entries gives condition 6's reading, and the action keeps its slot. Two cases escalate as for the
  takeover, and neither waits for a halt of the gate. The first: a read of this handoff shows that the target may
  have taken the shard over, be it the target serving at `E + 1` with no restart of its own, an entry of the target
  with the kind `takeover`, or, in a target's report of schema 10, its `lineage` or `restart` entry beside an
  `entries.ended` other than `role-changed`. That case escalates also where the gate has released the action, since
  the release shows no author of the write (Expected invariant). The second: the action or its retry stands
  unverified at the first of the operator's own limits, `{wave_progress_us}` behind its admission, counted as step
  3's Deviation counts it, or the one that the Timeout names, whether or not the published `gate` pair reads `Halted`
  with `progress-unverified`; and where the gate halts `progress-unverified` ahead of both limits, that halt is the
  time to escalate. The gate's bound counts from neither of these times but from the tick or the rebuild that the
  Timeout names ([RB-wave](RB-wave.md) step 3), so a limit can pass first, and its end proves no halt. Where that
  count never starts or its halt is never published, the escalation at the operator's limit stands all the same.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** a second handoff to the former owner, once the shard record names it standby
  and the gate admits the action. Enrollment alone gives neither. Until a survey reads the target's served tenure,
  or 3,600 s pass, the planner ranks the former owner behind every host that did not own the shard, so the
  standby it names is another host wherever one has room. Where the record names another host standby, no handoff
  returns the shard to the former owner while that standby stays named, and the step rolls forward on the
  target's service. The gate refuses a handoff beside an unreleased action
  on the same host, target or shard, and one whose present owner's entry does not read serving with nothing
  withheld and no refusal, or whose standby is taking the shard over (`owner-not-serving`; `beside`, `usable` and
  `ShardFact::fencing` in `failover/rollout/gate.rs`). A second
  handoff that the loop counts within 3,600 s of the first, with no served tenure of the target read between
  the two, is the shard's second counted change: the loop then names no standby for the shard's standby need
  and its row reads `MoveBound`, until a survey reads a served tenure or 3,600 s pass behind that handoff,
  whichever comes first (`moved-unserved` in [RB-route-standby-capacity](RB-route-standby-capacity.md)). A loop
  that started between the two handoffs holds no count of the first. The page `moved-unserved` fires for that
  count on a loop outside its warm-up hold. A loop under the hold, as the reconciler service of this tree is for
  a run whose every admitted directory listed a host, counts the shard in `part.moved_unserved` and pages nobody.
  A second handoff back requires the target to serve as owner and the former owner to be named standby. Apply steps 1
  and 2 to that handoff. The gate takes the standby that the record names at its decision, and a designation can
  change it at the same `(g, E)`: a handoff that must reach the former owner and no other host reads
  `TBD - BLOCKS EXECUTION` (step 2). Read the reason in the gate's `Refused` decision for a `Handoff` back under a new
  id: if
  earlier checks pass, `busy` while the first action occupies the target, or `owner-not-serving` after release if the
  target's fresh report has no owner entry for this shard and active volume at the record's tenure or the first such
  entry is not `serving`, reads `entries.phase` `held` or `parked`, is withheld or has a refusal. Until the target
  serves, send no handoff back: for a restart
  hold follow the matching signal above; for `Local::Ended` read
  [the ended-target section](#a-transfer-to-an-ended-target) with
  [the `need-fresh` conditions](RB-route-recovery.md#reading-owner-attach-ended-beside-need-fresh); for a refused load
  whose entry reads `entries.flip` true take [RB-retirement step 1](RB-retirement.md#step-1-confirm-the-request), and
  for one with no request to retire use [RB-blocker](RB-blocker.md) step 3 on its step 2 fields or
  [RB-route-recovery](RB-route-recovery.md) on
  `load-refused` or `load-refused-clock`; for host loss follow
  [RB-route-standby-capacity](RB-route-standby-capacity.md) on `need-fresh` or [RB-blocker](RB-blocker.md) on its
  entry conditions ([Q1](RB-blocker.md#step-q1-read-the-premise) on `Protected` with `QuorumUnreachable`); without a
  matching route escalate to `{escalation_owner}` with the shard-record read.
- **Evidence:** four records, kept apart: the current owner and tenure, as the shard record names them; the
  service on that owner, as this step's Action reads the target's entry, or, where that evidence is missing, that the
  shard moved with its service unverified, beside any halt that was seen; the disposition of the gate's handoff
  slot, held while the gate's action list shows the action, or its retry under the derived id (step 3),
  unreleased, and freed by that action's release or, behind an approved `Abandon`, by the gate's reading of an end of its request, or that it was not read (the
  list's readback reads `TBD - BLOCKS EXECUTION`); and which write committed, or
  "write not attributable" where the committing write is not shown, with any evidence that the transfer did not commit (Expected invariant).
  Beside them, the target's entry and the record.
  The slot's disposition is taken from the list only where the list is read from a gate that has rebuilt: a
  gate ahead of its first rebuild lists no action that it has yet to restore, so its list counts as not read. The
  rebuilt flag must be true at the read. Ahead of its first successful rebuild the first gate in a new process, or the
  gate of a reopen over a gate with no halt or over a gate that neither rebuilt nor took over an earlier gate's rows,
  holds no action and its list is empty. The gate of a reopen over a latched halt whose earlier gate had rebuilt, or had
  itself taken over such rows, starts with that gate's rows; before its first
  successful rebuild it lists those still unreleased, with no row yet restored from the controller's log. A
  list that shows neither the action nor its retry names no cause: record the slot as not shown held, and a
  release or an `Abandon` as the cause only where a read shows it, not from the `Accepted` decision of an
  `Abandon` of this action alone; an approval alone shows no decision.
  The `Accepted` decision of an `Abandon` counts here only where a read ties it to that command, as step 2's
  Action ties a decision, and by itself it names no cause: the gate answers `Accepted` both where the `Abandon`
  ends its unreleased target (the retry for a replaced action) and where that target was already released or
  abandoned, which it leaves as it was (`Gate::command` and `Gate::replayed` in `failover/rollout/gate.rs`),
  and a tick not refused for exceeding a bound grades its actions ahead of its commands (`Gate::tick`), so
  an earlier list showing that target unreleased does not by itself tell the two apart.

### Step 5: Drain a host

- **Effect:** REVERSIBLE
- **Precondition:** the host to drain is listed `active` in the directory. The checks below run in this order, and
  the edit follows the last one with `{directory_lock}` still held:
  1. The controller's hold is on and read back before any other check. From its start, through the checks and
     the edit and then while the host reads `draining`, the controller sends no handoff for a shard whose record
     names the host standby. The controller's hold that keeps such handoffs unsent for the whole draining state,
     and its readback: `TBD - BLOCKS EXECUTION`; the gate accepts a `draining` target and refuses none
     (`ZoneLoop::gate_view` in `failover/zone_loop/deploy.rs` leaves out a retired host alone), so without that
     hold a command sent after the checks below makes the drained host an owner. The hold is shared: the
     controller records no claim for this drain, another drain or a host replacement can rely on the same hold,
     and no step of this drain ends it.
  2. Take `{directory_lock}`, and keep it through checks 3 to 5, the target proof and the edit. Under the lock,
     `zone_hold` reads `false` in `{directory_file}`, by a filter that prints `version` and `zone_hold` alone.
     Where it reads `true` or cannot be read, make no edit: release the lock, keep the controller's hold on as
     check 4's wait does, record in this drain's Evidence that the drain waits at this check and who keeps the
     controller's hold, wait for the clear by [RB-zone-hold](RB-zone-hold.md), which takes that lock, and start
     again at this check; where the hold still stands at that runbook's review interval, or the file stays
     unread, escalate to `{escalation_owner}` with that record. Under a set hold the gate admits no handoff from the drained host.
  3. Under the lock, every handoff command the controller sent has its decision read: a command with no decision
     read still waits in the loop's queue (`ZoneLoop::command`), and a later tick admits it toward the host after
     the edit.
  4. Under the lock and after check 3, read the gate's actions: no unreleased handoff of the deploy gate targets the
     host. Each handoff admitted toward it has verified, or was abandoned with its accounts
     ([RB-emergency-stop](RB-emergency-stop.md) step 4). The readback of the gate's actions reads
     `TBD - BLOCKS EXECUTION`. When an unreleased handoff targets the host, release the lock, keep the hold, wait
     for that handoff's release and start again at check 2, whose read of `zone_hold` is made again under the
     lock taken anew.
  5. Under the lock, read the zone's shard records ([reading a store record](README.md#reading-a-store-record)) and
     record which name the host owner and which name it standby.
     Where a record the host owns states single reach (`Reach::Instance` or `Reach::Attached`), or its reach is
     unread, make no edit: release `{directory_lock}` and keep the controller's hold on, as check 4's wait does.
     The controller records no claim of one operation, so a hold that another drain or a host replacement relies
     on is this same hold, and it stays on. Keep the records as evidence and escalate to `{escalation_owner}`,
     saying in the escalation that the hold stays on, who keeps it and until when. The release of this drain's
     claim alone, which is no global off, reads `TBD - BLOCKS EXECUTION`. Such a shard has no standby to take its
     tenure.

  The order is part of the proof. A handoff by steps 1 and 2 holds `{directory_lock}` from step 1's read of
  `{directory_file}` until step 2's decision is recorded, so the reads under the lock see every handoff admitted on
  an `active` reading of the host, and a step 1 or step 2 that takes the lock later reads the host `draining`. A
  read of the gate taken before the hold or before the lock misses a handoff admitted after it, and that handoff is
  still on its way at the edit: an admitted handoff leaves for its owner on a later tick than its admission
  (LOGGED-FIRST in `failover/zone_loop/deploy.rs`), each copy leaves while `Gate::deliverable` holds
  (`failover/rollout/gate.rs`), and the gate's view, which that check reads, keeps a `draining` host as a target, so
  the request would make the drained host an owner after this step's edit.
- **Target proof:** read under the lock check 2 took: the host's number and instance in `{directory_file}`, and
  the proof [editing the directory file](README.md#editing-the-directory-file) asks.
- **Action:** with that lock still held, set the host's `state` to `draining` as
  [editing the directory file](README.md#editing-the-directory-file) states. Then, once `status.json` shows the new
  `directory_version`, read the zone's shard records again after the edit and compare them with check 5's read. A
  record that names the host owner where check 5 named another host is a transfer or a takeover that committed
  between the two reads; it shows only in this second read. A record that names the host standby where check 5
  named another host or none is a role gained across the edit (Expected invariant): record it and escalate to
  `{escalation_owner}`. No step sheds it (`TBD - BLOCKS EXECUTION`, as Retry or reconcile states), so the drain is
  not complete while that record names the host standby. Hand off each shard the host owns, one at a time, with
  steps 1 to 4, step C1 among them: a drained host takes no shard back, so each client process of a moved shard
  is started toward its target, or lists the target in its slot, with what step C1 states such a client needs
  of its own host and of the target's, or a second client process stood ready toward it; wait for the moved shard's
  new standby (its row `Protected`) and for the release of the moved
  shard's action, which needs every condition of step 4, before the next handoff from the host; where a retry took
  the action's place, for the release of the retry, which needs the same. Verification under step 4 ends its flight. An approved `Abandon` or the first successful rebuild after a reopen over a latched halt can end
  it unverified as step 2's Deviation and [RB-wave](RB-wave.md) steps 3 and 7 state; such an end is no release that
  this step waits for and opens no next handoff from the host: escalate to `{escalation_owner}` with the read that
  shows it. An abandoned request stays in flight until the gate reads its end. Record the slot's disposition as step 4's Evidence directs: `Accepted` alone
  does not distinguish the ends, and `Abandon` does not clear a halt. Where no earlier check refuses the new handoff
  (`Gate::busy` and `Gate::check_in_place`), the gate refuses that handoff `busy` until the release, and `spacing`
  until `{wave_spacing_us}` has passed since the earlier admission step 2 uses (the latest under another id on the
  host, a retry included) and, where a gate opened anew first
  rebuilt behind that admission, since that rebuild.
  While the host drains, do not stop, start or reboot its instance: each shard it still owns is handed off from the
  registration it holds, as step 3 states, so the instance keeps running until no shard record names the host owner
  and each shard handed off from it reads as step 3's rule asks: its record names another host owner whose entry
  reads `completed` and which passes [the serving check](README.md#the-serving-check). The start of an instance that is stopped already goes by
  step 4's Deviation.
- **Expected invariant:** a draining host keeps the roles it holds, and a survey that reads it `draining` starts no
  standby enrollment on it: `Zone::choose` in `failover/zone_loop/plan.rs` takes an `active` host, or a `draining`
  one only to keep the standby role its record names (`DirectoryState::Draining`). Once the production gate opens,
  the loop ends the host's live attaches outside the owner and standby roles: `Zone::ends` reads a host that is not
  `active` as retiring and ends such an attach when it binds an instance and its recorded pair, if it has one,
  holds the attach's own key or a spent one (`end_ready`). It ends one whose enrolled pair the record holds only once
  the record's owner reads live and its report entry reads serving at the record's tenure (`end_deferred`): behind a
  transfer the target's restart preempts the former owner's pair on that live attach. Every standby attach the reconciler records has that
  form (`Reconciler::record_standby` binds each live entry, and `VolumeRecord::enroll` takes a pair only under its
  attach's key). A tick later than the one that spans the edit gives the host no standby role (DRAIN-YIELDS in
  `failover/zone_loop/plan.rs`): a census entry's host that the directory lists `draining` and the shard record,
  at `E` above 0, names neither owner nor standby takes no attach record, attach request or designation, and the
  plan ends its live attach of the active volume (`Zone::ends`). A draining slot host whose attach takes no end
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
  names standby keeps that role and its census entry while it holds a live attach. On this tree those steps are
  behind `StandbyGate`. One
  designation can still land across the edit: the loop carries out a designation it planned on the survey before
  the edit with no further read of the directory (`Reconciler::designate` reads the volume record, the shard
  record and the census), so the tick that spans the edit can name the host standby. That tick has ended once a
  document shows the new `directory_version`, which is why the Action's second read waits for it. The drain moves no
  owner off the host by itself.
- **Timeout:** one tick for the directory; `status.json` `directory_version` shows the new version.
- **Deviation:** a document that counts reads `refused` or `unread` under `directory_read.outcome`: the loop
  refused the file, or could not read it, and the two take different acts; follow
  the README's rule for a refused file, which acts on `directory_read` alone and waits three tick periods where
  this step's timeout is shorter.
- **Retry or reconcile:** the drain ends when no shard record names the host owner and none names it standby where
  check 5 named another host or none; it does not end the standby roles the host held at check 5. The loop keeps a
  draining host's standby roles while the host reports and holds its attach (`need` in `failover/standbys.rs` asks
  for a standby only when the named one is lost, and a draining host that reports is not). Only its retirement
  ([RB-host-replacement](RB-host-replacement.md) step 4) lets enrollment replace them; a step that sheds a standby
  role from a draining host does not exist in the code: `TBD - BLOCKS EXECUTION`. So while a record names the host
  owner or standby and the host reads `draining`, the loss of a shard's owner nominates it and it takes the shard
  over, which the controller's hold on handoffs does not prevent: read the zone's shard records again on each
  later pass and hand off every shard the host came to own. A record that names the host
  standby where check 5 named another host or none is a standby role the host gained while it reads `draining`, in
  the Action's read or on a later pass: record it and escalate to `{escalation_owner}`; the Expected invariant
  allows it only in the tick that spans the edit, and a later tick gives the host none (DRAIN-YIELDS), so say in
  the escalation which read first showed the role. The drain then
  stays open and is not reported complete, until a later read shows that record naming another standby or none, or
  the Rollback leaves it unfinished.
- **Rollback or roll-forward:** set the host `active` again in a later version. That ends the drain unfinished and
  sheds no role: the host keeps each role its records name.
- **Evidence:** the two directory versions, the shard-record reads of check 5, of the Action and of each later
  pass, and each standby role the host gained with its escalation.

## A transfer to an ended target

The owner's volume check of the target and the transfer write are two requests, so a transfer can commit naming
a target whose attach of the active volume just ended (ENDED-GRANTS-NOTHING in `host/lane.rs`). The named owner's
restart then refuses `Local::Ended` and parks, and the park publishes nothing behind the `Starting` status of its
incarnation: a standby's takeover can end this park, and the silence opens that takeover. A restart refused for want
of a holder, whose park a takeover can end without restoring service, publishes its refusal instead (the entry of 2026-12-26 in
[Decisions](../../DECISIONS.md) that opens "A restart that refuses `Check::Unheld` parks"). No
shipped binary runs `incarnate` of `host/incarnation.rs` on this tree to show it. One case differs, an active
volume whose record names another shard:
[its branch below](#an-active-volume-whose-record-names-another-shard) states it.
The zone counts `need-fresh` and `owner-attach-ended`
fire for the shard: the loop prefers eligible hosts with a live attach to the retained volume among candidates equal
on its earlier ranking keys; if designated, a third host (attached fresh if needed) can recover it by takeover. The
outgoing owner (listed `active` in the directory and read live) can win the shard record back by a takeover too. Where
its own live attach still holds the reservation, that takeover refuses behind its write of the record and asks for a
restart on the same host: look for that restart in its report, and for no completed takeover. The cost of the park is the
host's health bit: once the loop names a standby for the shard, the agent reads the parked owner silent
once the role's silence clock is more than `RESTART_GRACE_US` old, or unreported where it holds no status of
the role, and the bit turns false (HOST-HEALTH in `host/agent.rs`; [the health bit of a host](RB-blocker.md#the-health-bit-of-a-host) states
both states and the time each counts from). One target stands outside that cost. A target that had sent a nomination
of the transferred tenure ahead of the transfer's commit carries the agent's takeover mark, since the transfer
leaves the record that a takeover leaves: its park leaves the bit true, and the bit opens no takeover of the
shard until the mark ends as that rule states. The standbys of
the host's other shards keep each one whose tenure the host's unhealthy heartbeat lists on an active volume. The guides of the recovery and
standby-capacity routes read the two rows. Behind a gated handoff this shard alone does not fire `need-fresh` where the loop
designates a taker within two statuses: the row counts three statuses in a row with a positive zone count, which
another shard's fresh need can keep positive, and the count names no shard. Where the gate reads the taker's takeover ahead of
the action's progress bound ([RB-wave](RB-wave.md) step 3) and under no other halt, it halts `takeover`. Past that bound it halts
`progress-unverified` first, notes the takeover and halts `takeover` behind the `Resume` that ends that halt.
`wave-halted` pages for the first halt and not for a change of reason: read `gate.reason` and the shard
record's owner. The action keeps its slot until an approved `Abandon`, which leaves the halt latched and which
an approved `Resume`, decided no earlier than the `Abandon`, follows ([RB-wave](RB-wave.md) steps 5, 7 and 6).
While the former owner's host is live, no proof of RB-wave step 7 holds for this action and the target proof
of that `Abandon` reads `TBD - BLOCKS EXECUTION`: escalate to `{escalation_owner}`.

### An active volume whose record names another shard

This branch holds where the record of the shard's active volume names another shard while the shard record
names the parked process's host owner and that volume active: the two records contradict each other
(`VolumeMismatch::ForeignShard` of `volume_state` in `failover/flip.rs`). Its reads and its act hold for every
owner's process over such a pair of records, and its consequences are stated for a transfer's target. These
differ from the paragraph above:

- A target whose role read returned the two records so reads the retired role: it runs no restart and refuses
  no `Local::Ended`, and its park takes a parked status with no entry from its start. A park that began with
  no status takes one at its own first role read, where that read returns the two records so (ONE-EXIT in
  `host/incarnation.rs`). Where neither read does, as for a name that lands behind the park's first role
  read, the park takes none and publishes nothing, and the health bit follows
  [the rule of a park that publishes nothing](RB-blocker.md#what-the-code-does).
- The agent sets that parked status, which holds no entry, aside from its silence rule only while its last
  receipt of the status is at most `STALE_US` (3 s) old (`healthy` in `host/agent.rs`). So
  a parked process whose parked status the agent took within the last 3 s does not turn the host's health bit
  false by its silence, and one whose status is older reads silent on the terms of
  [every parked process](RB-blocker.md#what-the-code-does). The park publishes that status while its role
  reads return a volume record that names another shard or fail on a usable store client.
- A survey of the zone loop that shows the name plans no attach step and no step of the shard's enrollment,
  and a takeover whose step 1 reads the two records so refuses (HOLD-UNDER-NAMED-SHARD in
  `failover/flip.rs`). The rule holds at a read: work that passed its last read of the volume's record ahead
  of the name can still land.

The reads that show the state: read the shard record, `shard#<shard>`, and the record of the volume that its
`active:` line names, `volume#<volume id>`, each as
[reading a store record](README.md#reading-a-store-record) states. The state stands where the shard record's
`owner:` line names the parked process's host and the volume record's `shard:` line names a shard other than
the one read. A volume record whose `shard:` line reads `none`, or names the shard read, is outside this
branch, and a cleared name alone does not return the case to the paragraph above. Where that record's `state:`
line reads `retired` or `deleted` while the shard record names the volume active, the two records contradict
each other as well (`VolumeMismatch::RetiredNamedActive` of `volume_state`): escalate it by the act below.
The two are separate reads of two items. They show the records as each was read, and neither what the
park took at its own reads nor what the agent holds. A parked status with no entry seals no entry in a host
report, so a report shows neither. This branch needs no further read.

The act: escalate to `{escalation_owner}` with both readings, each with its `ver:` line, and write neither
record by hand. The reads show that the two records disagree, and not which of them a write would correct.
The escalation rests on the two reads alone, whatever the park took.

What ends the park follows what it took. A park that took a parked status for the name ends with no
operator's act: its first role read that returns both records with a volume record that names this shard or
none clears the parked status and ends the park `Rerun::RoleChanged`, whatever role that read returns. A park
reads its role once a view period, and a read that fails on a usable store client keeps it. A park that took
no status for the name does not end on the name's leaving: it ends as
[RB-blocker](RB-blocker.md#what-the-code-does) lists for every park. A correction of the shard record alone,
to another owner or another active volume, leaves the name on this volume's record and ends neither park by
itself. The end of a park starts no process and
recovers nothing. The start of a next incarnation is its supervisor's act, and no supervisor ships on this
tree; an operator's stop and start of an owner process reads `TBD - BLOCKS EXECUTION`. The agent keeps the
last status it took of the volume until a later status of the volume replaces it or a sync drops the row
(`receive` and `sync` in `host/agent.rs`). So a `Parked` row can outlast its park. The agent sets the ended process aside
while its last receipt of that row is at most `STALE_US` (3 s) old, and behind that it reads the process silent
on the terms of [every parked process](RB-blocker.md#what-the-code-does). A park that ended ahead
of the agent's first take of a parked status leaves the agent with what it held: that incarnation's `Starting`
row where the agent took that status, an earlier row of the volume or none, each under the silence rule. A next
incarnation reads its role anew and runs the sequence that role selects, and this branch predicts no outcome
of it.
