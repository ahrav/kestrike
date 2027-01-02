# RB-zone-return: return a zone after an outage

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 63 |
| Status | DRAFT |
| Outcome | A return stopped before a batch or before the hold clears (a deviation of step 2) or at an unverified batch (a deviation of step 3 or step 4): the verified batches run, the hosts not yet started stay stopped, `holds.operator` is recorded as the run last read it, and what stopped it is recorded with the runbook, the escalation or the pending read it stands at: a shard row, a count, a record, a listed volume or a receipt, by step 2's Deviation; a shard that held or parked, in [RB-blocker](RB-blocker.md); an owner entry that serves with a withhold or a refusal label, pending by step 4's Deviation; and an owner entry that serves without a warm load, a host that does not run or report, an origin rate past its budget, or a rate that leaves the batch decision "not established", at its escalation. A return that cannot read back its claim on an inherited hold at step 1 leaves the hold set, releases the lock and stops; no further host starts, and the return does not stop the hosts already started, whether step 4 has verified them or not. Every return records its claim at step 1, under its own hold as under an inherited one, and reads it back there ahead of its first start of a host: a return that cannot read back its claim under its own hold writes no flag on that pass, leaves the hold as read, releases the lock and stops at step 1, and no host starts; where that pass read `zone_hold` `false`, the zone stands with no hold and the two persons tell `{escalation_owner}`. A return that stops at step 1 ahead of a set, or at step 5 on a flag already clear, where its operations in `{evidence_store}` under the lock take in sum longer than the time that the operator file gives for them, writes no flag on that pass and is not complete; no further host starts, and the return does not stop the hosts already started. On a completed return, every host of the zone runs again, and each shard of the zone serves on the host its record names: its recorded owner by a same-host restart, or a host that returned earlier and took the shard over while its owner was still down. Each fences its coverage before its first admission and serves warm at an unchanged generation; no volume was created. A shard whose `Replacing` row waits for the operator hold alone, a named row of step 2, is the exception: its volume is lost, it serves nothing, and in a build whose gate is open the shard's replacement goes on once step 5 has cleared the hold. A host whose instance reads `terminated` stays down. |
| Applies to / excludes | The return of one zone's hosts after they stopped together. Excludes the loss of one host ([RB-blocker](RB-blocker.md)), a volume loss ([RB-correlated-hold](RB-correlated-hold.md)), an impaired volume ([RB-hold-device](RB-hold-device.md)) and a retirement request ([RB-retirement](RB-retirement.md)). |
| Entry conditions | The zone's hosts are stopped or unreachable, and the cause is repaired. Two readings from before the outage are on record: the zone's origin request rate as `{origin_baseline}`, with the window it was measured over, its coverage of that window, the selector as the source resolved it and its scope, and the zone's shard records as `{zone_baseline}`, which step 2 compares. An unplanned outage leaves no time to take either, so each comes from a snapshot the operator keeps current; the producer of the shard-record snapshot: `TBD - BLOCKS EXECUTION` (no job of this tree writes it). For a zone that holds a record of `Instance` reach, the snapshot of `{zone_baseline}` also holds, for the owner's host of each such record, the instance id and the launch time the provider listed at that read; the producer of that part: `TBD - BLOCKS EXECUTION` (no job of this tree writes it). That part states the time of that provider listing as well, which step 2 takes as the time of the read of `{zone_baseline}`. A game day takes both before its injection. |
| Global abort | A shard row of the zone reads `Replacing`, `ReplacementHeld` or `ReplacementExhausted`: the replacement of a lost active volume, started, held or exhausted, which classes the shard cold (a `Replacing` row that step 2 names is no abort, and neither is the cold start of its replacement behind step 5's clear); the zone's origin request rate passes `{origin_load_budget}` above `{origin_baseline}`; a step would start every host at once or start a shard cold. |
| Required access | `{state_dir}`; `{directory_file}` and the zone's directory lock `{directory_lock}` on `{reconciler_host}` (the hold of steps 1 and 5); the state and `InvocationID` of the unit `kestrike-reconciler` on `{reconciler_host}`, read by the command that step 2 of RB-zone-hold names (step 1, every hold sample and step 5); `{evidence_store}` to read the runs' Evidence for the reason and the setter of a hold read under the lock (steps 1 and 5), and to write this run's claim (step 1) and its end (at step 1's rollback or step 5's completion), both under its own hold as under an inherited one, and the abandonment record of this run and its record of going on as step 1 of RB-zone-hold states them, each under that lock and through that step's searches, with RB-zone-hold's search under the lock by its execution's name at any `version` ahead of its first claim and its search by `zone` and directory `version` to read that claim back under the lock (step 1) and to read other runs' Evidence ahead of a clear (steps 1 and 5); ahead of a clear that search covers, for the claims of other executions of this runbook, every `version` of the zone, as step 1 of RB-zone-hold states, and the hold stays set where it cannot be completed, and also while one of those executions, whichever kind of hold its claim was recorded under, has recorded neither completion nor rollback, nor its abandonment; where the operator file does not state the properties that step 1 of RB-zone-hold asks of that store and of its search, the search cannot be completed and the pass leaves the flag as read; `{evidence_store_wait}` for the sum of the operations that each of those two steps makes in that store under the lock; `{report_viewer}`; `{store_read_role}` (steps 2 and 4); `{ec2_read_role}` (steps 2 and 4); for the count that step 5 tells beside a named row, `{config}` and root on `{reconciler_host}`, as [RB-zone-hold](RB-zone-hold.md) states; the reader of the origin's request rate `{origin_rate_source}` (the baseline of step 3 and the rate of step 4); the zone's instance control `{instance_control}`. The read of the account's Health events for the owner's instance of each record of `Instance` reach (step 2): `TBD - BLOCKS EXECUTION`. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` and `{approver}` |
| Highest effect and overlays | REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED |
| Execution ownership | `{oncall}` executes; `{approver}` observes. |
| Verification | By the branch taken. A return stopped at step 1 by its execution's name or the search by name before writing a claim on that pass, other than past `{evidence_store_wait}`: it wrote neither claim nor flag, left the hold as read and released the lock. Its order of starts shows no start while stopped. On `false` the pass provided no operator hold; verify the record of the two persons' telling to `{escalation_owner}` after release as step 1 of RB-zone-hold states. A return stopped at step 1 on a failed read-back of its claim under an inherited hold: the hold read true under the lock and the run wrote no flag at that read; its order of host starts shows no start after that stop; a host started before that stop counts as verified only where step 4 had verified it by that stop. A return stopped at step 1 on a failed read-back of the claim that it records under its own hold: that pass read the hold under the lock as this run's own, or read `zone_hold` `false`, and the run wrote no flag at that read; its order of host starts shows no start after that stop, and none at all where no pass ahead of that stop read back a claim or a record of going on of this run; where that pass read `zone_hold` `false`, the record names the telling to `{escalation_owner}`, this branch verifies no hold, and an absent record is no passed verification. A return stopped at step 1 ahead of a set, or at step 5 on a flag already clear, where its operations in `{evidence_store}` under the lock took in sum longer than the time that the operator file gives for them: that pass read `zone_hold` `false` under the lock and the run wrote no flag at that read; its order of host starts shows none after that stop; only the hosts that step 4 had verified by that stop count as verified; the record names the telling to `{escalation_owner}`; whatever `holds.operator` reads in a later document, this branch verifies no hold; and an absent record is no passed verification. A completed return: each owner entry passes the serving check of step 4 (`entries.serving` `serving`, `entries.phase` neither `held` nor `parked`, `entries.withheld` false and `entries.refusal` null), the shard records and the receipts show no new generation (step 4's reads), and each shard row of the zone reads one of the eight states step 2 passes, judged by its state. `Protected`, or `Enrolling` with another blocker than `StandbySilent`, completes the verification for its shard with nothing open. `NoCandidate` or `Closed` beside an owner entry that passes that check completes it with one item open: the shard serves, and the plan cannot enroll a host for its need; read the need by the row's blocker in the standby-capacity guide ([RB-route-standby-capacity](RB-route-standby-capacity.md)) and record it as open. `StandbySilent` or `StandbyUnhealthy`, or `Enrolling` with the blocker `StandbySilent`, beside an owner entry that passes that check completes it with one item open as well: the shard serves, the host of its named standby has sealed no wait entry for it inside the loop's bound or has read `health` `unhealthy` on its last three accepted reports, and the loop gives the role to another host; read the row `standby-silent` of that guide and record it as open. `StandbyUnknown` or `OwnerUnknown` does not complete it: the row shows a host the loop reads unknown or in conflict; read later ticks until the row reads one of the six states above, and escalate a row that stays so to `{escalation_owner}` with `verdicts` and `complete`. A row in any other state, or one whose `blocker` reads `RestartHeld`, is step 2's deviation, and a row whose `blocker` reads `QuorumUnreachable`, `SelfSuspect`, `RecordedHolderHold` or `DeviceFailureHold` holds step 5's precondition open, and so does a row whose `blocker` reads `StandbySilent` beside a device-failure hold on the shard's active volume that the precondition reads in the last report of the named standby, of the row's `host` or, where the row prints none, of a host step 2's Action reads for it, and so does an owner entry that step 5's precondition reads short of the serving check at the record's tenure, whatever its row reads, and a named standby whose host part that precondition reads with `detector.self_suspect_us` above 0, whatever its shard's row reads. The active volume of a record of `Shared` or `Attached` reach, or the listed device of a record of `Instance` reach, that step 2's joined listing does not read available, which is state `in-use` or `available` with a status check of `ok`, is step 2's deviation, whatever its shard's row reads, and so is a record of `Instance` reach whose owner's instance was stopped, started again or replaced since the read of `{zone_baseline}`. So is one whose owner's instance the provider recovered automatically since that read, by an event of the Health Dashboard, or whose events cannot be read. A named row of step 2 completes the verification for its shard with one item open, and nothing else of this Verification is asked of that shard: the record holds the row, its receipt and the count told ahead of the clear, and `holds.operator` reads false with the replacement under the watch of [RB-correlated-hold](RB-correlated-hold.md), or the escalation of step 5's Deviation is acknowledged. A return stopped before a batch, before the hold clears or at an unverified batch (a deviation of step 2, step 3 or step 4): `holds.operator` reads true, and the record also names the value that the run last read, with its document's `directory_version`, each batch before the stop reads as step 4 verified it, `{instance_control}` lists the hosts not yet started stopped, the receipts show no new generation unless a receipt stopped the return, and the record names the batches started and what stopped the return: the shard row, the count, the record or the receipt, with the runbook step 2's Deviation opens for it or its escalation; the shard that held or parked, with its blocker and the [RB-blocker](RB-blocker.md) step or the escalation it stands at; the owner entry that serves with a withhold or a refusal label, with `entries.withheld` and `entries.refusal` as each report read them; the owner entry that serves without a warm load, with its escalation; the host that does not run or report, with its escalation; or the origin rate read against `{origin_load_budget}`, with its escalation; or the rates as saved that left the batch decision "not established", with their escalation. |
| Escalation | `{escalation_owner}`; `{escalation_provider}` for the zone. |
| Entry points | A planned action after a zone outage; game day `GD-5`. |
| Evidence | The documents, the order of host starts, the origin baseline with the facts that the Entry conditions ask of it and the origin rate of each batch as step 4 saves it, step 3's hold samples and changed-owner reads, and what steps 1 and 5 record of the hold, in `{evidence_store}`. Among them stand the claim that every return records at step 1, under its own hold as under an inherited one, its read-back, and this run's end; step 1 of RB-zone-hold gives every return the execution's name that the claim carries and the search by that name ahead of each first claim, has the claim, under either kind of hold, keep the hold set at another run's clear until this run's completion, its rollback or its abandonment is recorded, and keeps its exception for a run that wrote no claim on any pass, for a return, only while no pass of it has written a claim. |

## What the code does

Host loss keeps the volume: a stopped zone leaves its volumes retained and its shard records naming their owners
(HOST-LOSS-KEEPS-VOLUME). That holds for a volume the provider keeps apart from the instance. The instance
storage of a record of `Instance` reach is lost when its owner's instance stops, hibernates or terminates, by
the provider's documented behavior, and step 2 stops the return for such a shard ahead of its batch. A returning host's next incarnation reads its role from the records and runs the same-host
restart on the volume the record names, bumping `E`, fencing every coverage page before its tenure serves and
loading warm from the record's checkpoint (`failover/restart.rs`, steps 6 to 9). A record that names another host
owner sends it to its standby wait when the record names it standby, and leaves it unnamed otherwise
(`Role::Unnamed` in `host/recover.rs`). The loop's zone host hold withholds new attaches while more hosts read lost or
unknown than the largest partition holds and more than `host_hold` (one quarter by default) of active hosts.

The planner gives a shard one of sixteen states, and eight of them can stand beside a shard record that reads as it
did before the outage (`assess`, `plan` and `survey` in `failover/zone_loop/plan.rs`). `assess` returns these, in
this order and each before any other state: `RetirementRequested` for an owner entry that requests a flip;
`ReplacementHeld` or `Replacing` for a receipt of a later generation than the record, but for an unheld one of a
shard of shared reach over an active volume that reads available with no named spare of the receipt, whose shard reads the state its own records
give it (`resumes`, same file); `LossUnconfirmed` for an
active volume that reads lost while the loss is unconfirmed; `Replacing`, `ReplacementHeld` or
`ReplacementExhausted` for a confirmed loss or for the evidence that a single-reach tenure is lost; `VolumeImpaired`;
`LossUnconfirmed` again, outside the loop's warm-up, for a record of `Instance` or `Attached` reach whose owner's host
does not answer; and `Initial` for a record at `E = 0`. The replacement state of a single-reach shard stands ahead of all
of these. `plan` returns
`Initial` for a shard with no record and no census slot, and `Unobserved` for a shard whose records, or the zone's
census, the tick did not read; `survey` returns `Unobserved` for every shard of the directory it last admitted on a
tick that read no directory. The planner reads each of the eight from the receipt, the volume's health, the owner's
entry, the record's attempt counter, the evidence of a single-reach owner's host or a failed read, and none needs the
record's owner, active volume or generation
to have changed. A lost or impaired active volume is one a shard record names, so it stays out of `unnamed_volumes`
(`Lookup::named` in `failover/zone_loop/observe.rs`). `ShardState::class` in `failover/zone_loop/status.rs` fixes a
serving class for exactly these eight states, whatever the owner's entry reads: silent for `Unobserved`, fresh for
`Initial`, cold for `Replacing`, `ReplacementHeld` and `ReplacementExhausted`, and blocked for
`RetirementRequested`, `VolumeImpaired` and `LossUnconfirmed`. It fixes none for the other eight: `Protected`,
`Enrolling`, `NoCandidate`, `Closed`, `StandbyUnknown`, `StandbySilent`, `StandbyUnhealthy` and `OwnerUnknown`. So the shard row is the
one read of step 2 that shows the eight: the record comparison and the count can pass beside each of them.

`StandbySilent` is the row of a shard that serves while the host of its named standby, which the loop reads live,
has sealed no wait entry for the shard inside the loop's bound (SILENT-STANDBY in `failover/zone_loop/plan.rs`).
The loop gives the role to another host. The row carries the blocker `StandbySilent` on each tick that reads the
standby silent, in place of the enrollment's blocker and of the owner's hold (`ShardPlan::name_silent` in
`failover/zone_loop/plan.rs`). The reading is each tick's own: the blocker leaves on the tick that accepts a report
with the wait entry, on a tick that cannot judge the owner's or the standby's host, and once the record names
another standby. For a standby with no wait entry the loop counts no silence while the owner's last report reads
`health` `unhealthy` and holds no entry of the shard on the active volume at the record's tenure in phase `serving`
with a Report at most 60 s old (`ZoneLoop::silent` in `failover/zone_loop/silent.rs`), and the host of a held owner seals that
reading while its synced record names the standby (HOST-HEALTH in `host/agent.rs`), so a held owner's row reads as
it does beside a waiting standby: with `RestartHeld` where the row carries no blocker of its own, and with the enrollment's
blocker ahead of it where a successor is enrolled, as the wait rule's `NoEligibleHost`. For a standby whose host reads
`health` `unhealthy` on its last three accepted reports, or whose last report states a refused check of its
host-local record for the shard, the loop makes the reading whatever the owner's report reads, so the row of a held
owner then carries `StandbySilent` in place of `RestartHeld` for as long as that ground stands. The count of
unhealthy reports waits while that standby's own takeover is due or running: the owner's attach of the active volume
has ended, or the last report of the standby's host holds its nomination of the record's tenure (`takes_over` in
`failover/zone_loop/plan.rs`). The wait lasts the fence's bound and one silent window at most, and the row of the held
owner reads without this blocker through it. The blocker of the
successor's enrollment stays behind `StandbySilent`, as the `DeviceFailureHold` of the row's `host` does; the hold the device guard reads stands ahead of it, on a row that reads `NoCandidate`. That
host holds the shard's census slot from phase `Reserved` on, and in phase `Unreserved` it is the plan's candidate
for the slot. The row reads `Enrolling` where the plan names a host for the
shard's census slot and `StandbySilent` where it names none. `StandbyUnhealthy` is that last row for the loop's
second reason: the host of the named standby has read `health` `unhealthy` on its last three accepted reports, and
no takeover of that standby is due or running inside its wait. The row carries the same blocker, and steps 2 and 5 read it as they read a row in state
`StandbySilent`. The owner entry that keeps that host unhealthy is read by step 4's serving check. The operator hold withholds the reservation of a host
that needs a new attach, and that host's attach record and request (HOLDS in `failover/zone_loop/plan.rs`): the row
then reads `Enrolling` in phase `Unreserved`, and the standby stays named with its census entry. So under the hold
of step 1 such a row stands until step 5 clears the hold: it stops no batch, and the hold clears beside it.
A `Replacing` row of a volume that was lost under the hold stands as long, since the hold withholds its replacement.
[RB-zone-hold](RB-zone-hold.md#a-replacing-row-that-waits-for-the-hold-alone) tells the row that waits for the hold
alone, and steps 2 to 5 pass that one.

The report tells a warm load from a cold start by the retention account, not by the load time
(`failover/report/contract.json`). `entries.times.loaded_us` is the time the attach left `detached` and `loading`,
whether its load completed, withheld or closed, so a cold start and a load that refused carry it. A tenure whose
record names no checkpoint runs no warm load and starts cold (`bring_up` in `host/serve.rs`), and its
`entries.retention` stays null. A warm load refused with a cause the cold fallback covers can be followed by a cold bootstrap ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)): where the refusing tenure's clear of the named checkpoint commits, a bootstrap that an incarnation reaches over the cleared record is cold. A warm load writes the account when it commits, also when it installs no entry:
`entries.retention.installed` then reads 0, and `entries.times.retained_us`, the time the attach reached `live`
over restored bindings, reads null. A warm load that refuses withholds the volume's readiness, and the bring-up
ends the tenure short of `live`, so its entry never reads `serving`.

### Step 1: Hold the zone

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** the entry conditions.
  On a repeat that this step's Action or step 2's Deviation names, the return is in progress, and `holds.operator`
  reads false, or it reads true and the Action orders the read under the lock again, as behind this run's own write
  of the flag or at a way back, or the pass before ended ahead of its read of the hold, at a stop that orders the
  repeat: the batches verified so far keep running, the flag is set again only where the hold reads false under the
  lock, and no further batch starts until the hold reads true in a fresh admitted sample at the `version` that this
  run recorded there, without
  calling for another read under the lock.
- **Target proof:** `{zone_name}`.
- **Action:** set the operator hold with [RB-zone-hold](RB-zone-hold.md), so no fresh host attaches to a shard
  whose owner is about to return. Under the directory lock of that runbook's edit and ahead of the write, on
  every pass through this step, whatever ordered it and also where it writes no flag, first take the first reply
  and the pass's document as the check in step 2 of RB-zone-hold places and judges them, and where a stop of
  that check ends the pass, read no hold and record no claim on that pass, and repeat this step as that stop
  orders; otherwise record the three things that runbook's step 1 asks: the hold's value as read, the reason
  recorded for it, and whether this run changes it.
  Where an end of this run is in doubt, as step 5 states, make step 5's search for that end directly behind the read
  of the hold and ahead of all that follows here; where the search returns the end or is not completed, this pass
  ends as step 5 states.
  At each read under the lock that finds the hold true, this run writes no flag: the hold is its own if step 1
  of RB-zone-hold names this run as setter; otherwise record it as inherited with its reason and go on under it.
  On the first or any
  repeated read under the directory lock, if this run goes on under an inherited hold, record the claim and
  read it back through the search as step 1 of RB-zone-hold states, before releasing the lock (ahead of each
  claim of this run until one claim of it counts as read back as that step counts it, and at no claim behind
  that one, first make that step's search by this execution's name, in the same holding of the lock; for that
  search and for a failed read-back, and where this step's operations in `{evidence_store}` under the lock take
  in sum longer than `{evidence_store_wait}` as that step counts them, follow the stops in that step): beside
  the three things in this step's Evidence, name this execution and record the `zone` and `version` just read,
  the time of that read under the lock, and that this run relies on the hold from that read on. Under its own
  hold this run records a claim as well, as step 1 of RB-zone-hold asks of a run of this runbook: on its first
  pass through this step that reaches the read of the hold, and on each further pass until one claim of this run
  counts as read back, where the hold read is this run's own, or the pass reads `false` and sets the hold, the
  run makes that step's search by this execution's name, records the claim in that step's form, with that the
  return's work is outstanding and that the run goes on under its own hold in the place of reliance on the hold,
  and reads it back through the search, all in the holding of the lock that reads the hold and ahead of any
  write of the flag. That claim names no stop and no pause and so is no record of going on, except where the
  pass stands behind a stop or a pause of this run and owes that record, where one record is both as that step
  states; and for that step's search by this execution's name, for the read-back, for the searches and the reads
  of an abandonment and of a clear and for each property that that step asks of the store it counts as a claim
  of this execution. A return whose claim is not read back in that holding, under either kind of hold, starts no
  host: it writes no flag, leaves the hold as read, releases the lock, stops and stays at this step, has not
  gone on and repeats no step 2 toward a start, and while no claim of this run counts as read back its next pass
  makes that step's search by this execution's name ahead of any further claim, as that step has it for a claim
  in doubt, and makes it at no claim behind one that counts as read back. Where that pass read `false`, that
  step's order for a pass that read `false` and wrote no flag holds as it reads, and behind the release the two
  persons of this step tell this runbook's escalation owner as that step states. No host starts in step 3 until
  a pass through this step has read back the claim or the record of going on that it owes for its own read under
  the lock; a claim that a later pass's search by this execution's name counts as read back stands, as that step
  states, in the place of no such read-back. The run that set an inherited hold can clear it only if the read of
  other runs' Evidence under the lock in step 1 of RB-zone-hold shows none of their claims still stands. That
  step reads a hold that another run changed since as an inherited one, whatever this run recorded. Every way
  back into a stopped or paused return is one pass through this step, and the rule stands here alone: each way
  back of this runbook points to it. A way back is the first act of this run behind a stop or a pause that this
  runbook orders or that this run recorded, the pauses and the directory refusal route of this Action among
  them; what the stop or the pause itself orders outside this step and behind which the return stays stopped or
  paused, a read, a repeat of step 2 or the work of a runbook that it opens, is no way back and takes no pass,
  and a repeat of step 2 in a return that has neither stopped nor paused is no way back and takes no pass; a
  repeat of step 2 that a stop itself orders of the stopped return to learn whether the stop still holds is a
  read of the stopped return and no way back, whatever it returns: it takes no pass and ends no stop, and the
  return goes on behind it only by the repeat of step 2 in full that this runbook orders once the stop ends,
  ahead of which the pass stands. Ahead of that first act, and so ahead of any start of a host, any clear, any
  record of completion and any reliance on a hold sample behind the stop or the pause, the run takes this step
  once, in one holding of the directory lock and behind the check and the read of the hold as this Action orders
  them on every pass. On that pass a run that wrote a claim on any pass, a claim in doubt among them, or that
  goes on under an inherited hold makes the read for an abandonment that step 1 of RB-zone-hold asks before a
  stopped run goes on, through that step's search and, where its first claim is a claim in doubt, behind that
  step's search by this execution's name, and writes no claim ahead of either. Where an abandonment of this
  execution is recorded, the run writes no claim, releases the lock and goes no further. Where that read cannot
  be made, the run writes no claim, releases the lock and stays stopped. Where that pass read `false`, behind
  the release follow that step's order to tell this runbook's escalation owner. Where none is recorded, the run
  records before it releases the lock that it goes on, by the record of going on that step 1 of RB-zone-hold
  requires for this read, combined with the first claim where that step requires both, and reads it back through
  the search; without that read-back the run stops as that step states and has
  not gone on. A run that wrote no claim on any pass and whose reads rule out reliance on an inherited hold
  takes the pass with neither that read nor that record. Among returns such a run can be only one of which no
  pass has yet written a claim, since step 1 of RB-zone-hold asks a claim of a return under its own hold as
  well; once a pass of it has written a claim, also a claim in doubt, a return is no such run, under its own
  hold as under an inherited one, and at a way back takes the pass as this Action orders it of a run that wrote
  a claim on any pass. Where this runbook already sends a way back through this step under the lock, that pass
  is the one pass and the way back takes no second one; where this runbook sends the run first to the pause or
  the directory refusal route of this Action and then to this step, the one pass is this step behind the route,
  and the route so followed opens no pass of its own ahead of it; each pass through this step that a stopped or
  paused run takes is a pass of this rule, also where the stop or the pause itself orders it and the return
  stays stopped or paused behind it: the read for an abandonment that it owes stands ahead of any write of the
  flag, and by the record of going on that it owes the run records that it acts behind its stop or its pause;
  and where the return stays stopped or paused behind a pass, the next act by which it goes on is a way back
  again and takes the pass again. Where the return pauses or stops behind a pass's read under the lock and ahead
  of the sample that ends that pass, as it does on a fresh document that cannot be read, on a
  `directory_version` that reads null and on the directory refusal route of this Action, that is a pause or a
  stop of its own: the next act by which the return goes on behind it is a way back again and takes the pass
  again, with the read for an abandonment that the pass owes. A pass that no such pause or stop interrupts ends
  with the fresh admitted sample that reads true without calling for another read under the lock: that sample
  and the repeat of step 2 behind it open no further pass, and a sample that sends the run back to this step's
  read under the lock is answered by that read, the same way back's pass taken again. Behind the pass the run
  takes what its way back orders, with each repeat, read and verification that the field of that way back asks.
  Of the ways back of step 5's Action, those that order this step again take this pass, and this rule adds none
  to that Action and withholds no pass from the way back behind a stop of step 5's precondition, the stops taken
  in a repeat of that precondition that that Action orders among them. The pass restarts no running
  `{restart_wait}` deadline.
  So read `holds.operator` wherever the return relies on the hold,
  whoever set it: in the document of each repetition of step 2, right before each start of step 3, with each
  report read in the preconditions of steps 3 and 5 (pending entries and further reads for no advance included),
  with each read of step 4, and at each review of a stopped return. Record each sample with the read it goes
  with and with its document's `directory_version` as read, null or not.
  At every hold sample, including the reads after a directory repair and after a repeat of this step here or
  in step 5's Action, compare the status document's `directory_version`, if not null, with the `version` this
  run read with the hold under the directory lock on its latest pass through step 1, before any write on that
  pass.
  Use for this compare only a `directory_version` read digit for digit as the document holds it and a `version`
  so recorded from the file on that locked pass; where either was not so read, count it as not read, record that
  and stay paused on a fresh admitted true sample, which counts as a fresh document that cannot be read.
  If the locked digits are missing on such a sample, repeat this step when they can be read under the lock.
  Equal versions stand for the hold read on that latest pass only where both readings of the check in step 2 of
  RB-zone-hold hold, under the limits stated there: the first reply and the pass's document are taken on this
  step's pass, and the sample's document stands for the review's. Where that check says of the sample's document
  that it decides nothing, the sample is no sample that reads true: follow that check for what the run then
  does. If the sample cannot be read fresh or reads `directory_version` null, follow the pause or the directory
  refusal route below. Otherwise, where the versions differ, or equal versions lack either reading, go back to
  this step under the lock to read the hold and look for its setter again, whatever `holds.operator` reads. On
  every pass through this step that reaches the read of the hold, whatever ordered it and also where it writes
  no flag, record with the `version` read with the hold under the directory lock, before any write on that pass,
  the reconciler unit's `InvocationID` as the target proof's readings of step 1 of RB-zone-hold print it beside
  that `version`. A pass that a stop ended ahead of that read leaves its record too: that it took no `version` under
  the lock and so no pair, why, and the unit's `InvocationID` where a reply of that pass gave one. The pair is then
  taken at the next read under the lock, and no start, no clear and no completion rests on a pass without one.
  After this run sets the hold, expect one repeat at the raised version; if the hold still reads true, that pass
  writes no flag.
  If a fresh document cannot be read, record that and stay paused. If `directory_version` is null, record the
  displayed hold but do not use it to start a host or edit the hold.
  Take step 2's directory refusal route even with no shard rows; after repair read a fresh admitted tick.
  Repeat step 2 once the hold reads true on a sample that does not send the run back to this step's read under
  the lock.
  While the return relies on the hold, whoever set it, each read of `holds.operator` in a status document is a
  sample: it shows the hold as that document read it and does not keep it set. A read made only to confirm this
  run's own clear in step 5 or at this step's rollback, to confirm a rollback or restore after which the run
  goes no further, or to check what step 5 recorded at completion, whatever that document shows, is no sample
  and orders no repeat of this step and no set: judge the confirming read by the Expected invariant, Timeout and
  Deviation of step 1 of RB-zone-hold. Where an
  admitted sample reads false, start no host and run this step again: where its read under the lock still shows
  false, it sets the hold as this run's own; where it reads true, it writes no flag, and the hold is inherited
  unless this run is still the run that set it.
  Once a fresh admitted sample reads `holds.operator` true without calling for another read under the lock,
  repeat step 2 before the next start or clearing. Do not count any other sample as passing. At any hold sample,
  if a fresh admitted document passes the other checks but `holds.operator` is missing or not Boolean, treat it
  as a fresh document that cannot be read. Record the field as found, or that it is missing, with that
  document's `directory_version`; start no host, clear nothing and take the pause for that read, not the branch
  for `false`.
  Before the next start, whichever repeat of this step, directory repair or pause that sample followed, take
  behind that sample the report reads of step 3's precondition for each changed owner, also where its takeover
  was accepted and recorded before that repeat, repair or pause, and judge those reads, including the account
  read repeated here for a recorded takeover, by whichever outcome that precondition states, without counting an
  entry as still pending across its acceptance; start nothing until those reads pass.
  Before step 5 clears the hold or records completion, repeat that step's full precondition behind that sample,
  also where it had already passed.
  For each deciding report that step 3's changed-owner reads, step 4 (also where step 3 orders it for hosts
  already started) or step 5 takes behind that sample, whichever repeat of this step here or in step 5's Action,
  directory repair or pause the sample followed, establish, by the evidence that step 5's precondition records
  for a seal and with that step's stop at the blocked read, that its seal followed the read of that sample as
  well as any start or verification that its step asks it to follow.
- **Expected invariant:** a fresh admitted sample reads `holds.operator` true without calling for another read
  under the lock.
  After this run sets the hold, expect one repeat of this step on the first sample at the raised version, and
  count this step's Timeout for the document behind each pass's read of the hold, except where a time holds in
  that Timeout's place.
- **Timeout:** one tick.
- **Deviation:** as that runbook.
- **Retry or reconcile:** none, but the repeat that the Action states where the hold reads false, the one that it
  orders where the hold reads true and has to be read under the lock again, and the one that a stop ahead of the
  read of the hold orders. The flag is set again only where the hold reads false under the lock.
- **Rollback or roll-forward:** once this run has started a host in step 3, this step's rollback does not apply
  before step 5's Action clears the hold or completes the return: wherever the run stops short of that point, on
  a repeat of this step or at any other point, leave the hold set and any claim
  standing; record a stop, not a rollback.
  Of the stops that step 1 of RB-zone-hold orders at its search by this execution's name, at a failed read-back
  and past `{evidence_store_wait}`, the first falls on no pass of a run that has started a host in step 3, that
  search being owed at no claim behind the first that counts as read back; at the two others the stopped pass
  owes no further record in `{evidence_store}` before it releases the lock, no further host starts, the return
  does not stop the hosts already started and counts none of them verified that step 4 has not verified, and a
  claim of this run that counts as read back stands, giving no leave to go on and standing in the place of no
  read-back that a pass owes for its own read. Where a run that has started a host in step 3, or a run of which
  a claim counts as read back and no host is yet started, stops on a failed read-back of its claim or of its
  record of going on, the stop by itself keeps no other run from clearing the hold, and the claim or the record
  that the stopped pass wrote keeps another run from clearing the hold only where the store kept that claim or
  record, which that stop does not show; whether the store kept it or not, what keeps every other run from
  clearing the hold, whichever run set the hold then read and at whichever `version`, is the claim of this run
  that counts as read back, which the read that step 1 of RB-zone-hold asks ahead of any clear finds over every
  `version` of the zone while this execution has recorded neither its completion nor its rollback, nor its
  abandonment.
  Escalate that stop to `{escalation_owner}`, and at each review of the return stopped so take the Action's
  repeat under the lock on a fresh admitted sample, even where the versions match, until a pass, which writes no
  claim ahead of the search by this execution's name where the Action orders that search, reads this run's claim
  back or finds the hold its own and reads back the record of going on that the Action asks of that pass; the
  retry by itself starts no host.
  At rollback, clear the hold where this run is the run that set it, as step 1 of RB-zone-hold
  finds that run under the lock. An inherited hold stays set at this rollback,
  unless its original reason is accounted for and the two persons of this step agree to clear it, as step 1 of
  RB-zone-hold states.
  Either clear takes the look that step 1 of RB-zone-hold orders behind an edit that writes `false`, in the same
  holding of the lock. Where the look fails, the two persons try the set as that step orders it, and with the next
  write that the store takes they record what failed the look, as the set's reason where it was installed, and apart
  from that whether it was admitted; until that record stands, no evidence names the reason and the hold stays set.
  Ahead of either clear, and under that lock, the two persons of this step read the Evidence of every other run
  that recorded this hold as relied on, as step 1 of RB-zone-hold states, using the search in
  `{evidence_store}` and the starting `version` it names. The hold stays set at this
  rollback while one of those runs has recorded neither completion nor rollback, nor its abandonment. The hold
  also stays set if the read fails or cannot rule out such a run. That read takes in the read that step 1 of
  RB-zone-hold asks ahead of any clear for the claims of other executions of this runbook, by that step's search
  over every `version` of the zone and whichever run set the hold: while it finds one that has recorded neither
  completion nor rollback, nor its abandonment, or cannot be completed, the hold stays set at this rollback.
  Where step 1 of RB-zone-hold sends the question to that runbook's escalation owner, send it as that step
  states. Where this run wrote a claim, under its own hold or under an inherited one and also where that claim
  is in doubt, record this rollback as this run's end, as step 1 of RB-zone-hold records it, with the `version` of
  the hold read under the lock. Where this rollback clears the hold, that record is made and read back in the same
  holding of the lock, behind the reads above and ahead of the write of `false`; it is no proof that the clear held.
  Where its write or its read-back fails, the end is in doubt: write no `false`, leave the hold set, release the
  lock and stop. The search that step 5 states for an end in doubt then comes first at the next pass, for this
  rollback in the place of a completion. The operator file must state by name for a rollback the two properties that
  step 5 states for a completion; where it does not, or the search is not completed, the end stays in doubt: leave
  the hold set and write no `false`. Where the look behind the clear fails, this rollback's record does not serve
  the hold set again, as step 1 of RB-zone-hold states.
  A restore of a refused edit after which the run goes on is not the run's end and ends no claim; record that
  run's end only where the execution goes no further.
- **Evidence:** the version, and the three things the Action records; where this run goes on under an inherited
  hold, also its execution, the `zone` and `version` read, the time of that read under the lock, and that it
  relies on the hold from that read on, recorded before this run releases the directory lock, and, at this
  step's rollback (not a restore of a refused edit after which the run goes on), this run's end; where this run
  set the hold, also its own reason for the hold, as step 1 of RB-zone-hold records it. Where the hold read is
  this run's own, or the pass reads `false`, whether it goes on to set the hold or stops ahead of the set, and
  no claim of this run yet counts as read back, also the claim that the Action has this run record on that pass:
  its execution, the `zone` and `version` read, the time of that read under the lock, and that the return's work
  is outstanding and that the run goes on under its own hold, read back before this run releases the directory
  lock; where that claim is not read back, record with the next write `{evidence_store}` takes from this run
  that its read-back failed, as step 1's Evidence of RB-zone-hold asks it. At this step's rollback this run,
  where it wrote a claim under its own hold, also one that counts as read back or is in doubt, records its end
  as for a claim under an inherited hold. Until this run's completion, its rollback or its abandonment is
  recorded, the claim, where the store kept it, stands here, under either kind of hold, as the record by which
  another run's read ahead of a clear, where that read finds it, leaves the hold set, as step 1 of RB-zone-hold
  states; that step gives the execution's name that the claim carries and the search by that name ahead of each
  first claim; and its exception for a run that wrote no claim on any pass, by which a pass owes neither the
  read for an abandonment nor the record of going on, reaches a return only while no pass of it has written a
  claim. For a pass through this step that a stop of the check in step 2 of RB-zone-hold ended, keep what step
  1's Evidence of that runbook asks of such a pass, and where it ended ahead of the read of the hold, that it took
  no `version` under the lock and so no pair, why, and the unit's `InvocationID` where a reply of that pass gave
  one. On every pass through this step that reaches the read of the
  hold, keep beside the `version` the reconciler unit's `InvocationID` that the Action records with it from the
  target proof's readings. For each hold sample's check, keep the sample's document (`directory_version`, `tick`
  and `run.invocation`), the reconciler unit's state and `InvocationID` from the second reply behind the
  sample's document, and whether both readings held together.
  Where this run records a stop as this step's Rollback orders, record here what stopped it, with the step and
  any read it stopped at; on a repeat of this step, the step or the review that ordered it and whether that pass
  reached its read under the lock; each host started in step 3 that still awaits step 4's verification and each
  step's read or write that is still open; any running `{restart_wait}` deadline; and the point of resumption,
  or that the stop names none. Where this run wrote a claim or a record of going on ahead of a stop or a pause
  that it records, its staying stopped or paused behind a pass among them, the record of that stop or pause
  names the
  last claim or record of going on that this run recorded ahead of it, as step 1's Evidence of RB-zone-hold
  states.
  If this run recorded a claim, under its own hold or under an inherited one, record any abandonment here as
  step 1 of RB-zone-hold states; name the later record or reading showing that no host started in step 3 still
  awaits step 4's verification and no step's read or write is open. On each pass at a way back, record here with
  that pass's other records the stop or the pause behind which the run takes it; on a pass that reaches the read
  for an abandonment, also what that read returned or that it could not be made; and on a pass that writes a
  record of going on, also that record as step 1 of RB-zone-hold states it, read back before this run releases
  the directory lock, or, with the next write `{evidence_store}` takes from this run, that its read-back failed
  and that the run has not gone on. A pass that owes neither that read nor that record records neither.

### Step 2: Confirm nothing was replaced

- **Effect:** READ-ONLY
- **Precondition:** step 1.
- **Target proof:** the zone's shard rows and shard records, against a baseline of the zone's shard records read
  before the outage (`{zone_baseline}`), and the volume records of the records' active volumes. For a record of
  `Instance` reach, also the instance id and the launch time of its owner's host as `{zone_baseline}` holds
  them (Entry conditions; the producer of that part reads `TBD - BLOCKS EXECUTION`). With them, the time
  `{zone_baseline}` states for the provider listing that gave them.
- **Action:** read the rows ([reading the reconciler status](README.md#reading-the-reconciler-status)): every
  shard row of the zone reads `Protected`, `Enrolling`, `NoCandidate`, `Closed`, `StandbyUnknown`, `StandbySilent`,
  `StandbyUnhealthy` or `OwnerUnknown`, the eight states that fix no serving class, no row's `blocker` reads `RestartHeld`, and
  `unnamed_volumes` reads 0. Read also `holds.operator` in that document, in every repetition and whoever set
  the hold (step 1), ahead of the reads below. If `directory_version` is null, take this step's directory
  refusal route first, with either displayed value. On a fresh admitted tick apply any stop the reads already
  show. Where the hold then reads false, end this pass and run step 1 again. One row more
  passes than the eight states give: `LossUnconfirmed` beside a record of `Instance` or `Attached` reach whose
  owner's host no batch has started yet, since that host does not answer until its batch starts it. This step still
  judges that shard by its record, its volume and its owner's instance. A `Replacing` row passes as well where it
  waits for the operator hold alone, by the test of
  [RB-zone-hold](RB-zone-hold.md#a-replacing-row-that-waits-for-the-hold-alone), and it is a named row of this return
  for as long as it passes: make the test again in each repetition. Until the last batch is verified two readings
  leave it a named row all the same, since the zone's hosts are down: `holds.zone_host` true, and on single reach the
  blocker `NoEligibleHost`. Step 5 reads both again. Record the row with its shard, its `phase` and both records. Hold
  its shard's record to the baseline's volume and generation alone: a standby that returned first can have taken the
  shard over, and neither owner serves from a lost volume, so step 3's check of a changed owner is not asked for it.
  Its volume in state `error` stops nothing, and neither does its owner's instance, whatever the read of it shows. A
  host whose instance reads `terminated` or has left the listing belongs to no batch. Every other `Replacing` row
  stops the return. Read each shard record
  of the zone strongly consistent ([reading a store record](README.md#reading-a-store-record)), decode it with
  `kestrike-record 'shard#<shard>'` and compare its `owner:`, `active:` and `generation:` lines with the baseline. For
  each row of the eight states whose `blocker` reads another value than `RestartHeld`, read also the owner's
  report ([reading a host report](README.md#reading-a-host-report)): the row prints one blocker, and the
  enrollment's own, as `NoEligibleHost`, `Placement` or `CensusFull`, the loss evidence's `LossUnconfirmed` or
  `OwnerNotReady`, and `StandbySilent` each stand ahead of the owner's hold. In the last report of the host that
  record names owner, read the entry of the shard and its active volume: a held restart shows there as `entries.phase` held and `entries.ended`
  `held` with `entries.recovery.store` `unknown`, check `bump` and next `hold`, and, in a repetition before a
  later batch, a device-failure hold shows as [RB-hold-device](RB-hold-device.md#step-d1-read-the-hold) reads
  it. For a standby with no wait entry the loop counts no silence while the owner's report reads `health`
  `unhealthy`, which a held owner's host seals, so beside a `StandbySilent` row this read finds a hold only in a report whose health reading
  has yet to
  follow its entry. For a standby whose host stands at three unhealthy reports, or whose report states
  a refused check of its host-local record, the loop makes the reading beside an unhealthy owner as well, for the
  unhealthy reports once that standby's own takeover is past its wait, so this read finds each hold of the row's owner. For a row whose `blocker` reads `StandbySilent`, read in each repetition as well the last
  report of the named standby and, where the row prints a `host`, of that host, for a device-failure hold on the shard's active volume:
  the blocker stands in place of the named standby's hold as of the hold of the row's `host` (`ShardPlan::name_silent`), a standby that holds seals no wait entry, and
  from phase `Reserved` on the row's `host` holds the census slot of the standby's successor, and in phase `Unreserved`
  it is the plan's candidate for it. Where such a row prints no `host`, a hold of another host beside a serving owner stands behind the blocker, and no row shows
  it: read as well the entry of the shard and its active volume in the last report of every other host the directory lists, a host with
  no live attach of the active volume among them, since a candidate that holds leaves the row with no host, and the last report of a deposed host whose mark the volume record keeps, and stop on a device-failure hold on
  that volume in any of them. For the
  checkpoint, read that the record names one: a serving owner publishes a new checkpoint with each capture, so a
  checkpoint later than the baseline's is the expected reading and no difference. Record it, from the `checkpoint:`
  line, as the checkpoint named at this read and not as the source of a later load: the record can name another by the
  time that a restart builds its load. Then read the volume record of
  each record's active volume (`volume#<volume id>`, strongly consistent, decoded by
  `kestrike-record 'volume#<volume id>'`, which prints one `event:` line for each attachment event with its kind
  and host) and list its live attach entries by host: a host's attach is live where that host's latest
  `event:` line reads the kind `attach`, and a host whose latest `event:` line reads `detach`, `force`,
  `ended` or `gone` has none. Step 3 orders each batch by them. Then list the zone's volumes with their state, and their
  status checks:
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}`
  and
  `aws ec2 describe-volume-status --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}`,
  join them by volume id with the form of
  [joining the zone's two volume listings](README.md#joining-the-zones-two-volume-listings), and find in the joined listing the active volume of each record of
  `Shared` or `Attached` reach, the volume the record names now, and the device of a record of `Instance` reach
  where the listing holds a row for it. Read each as the loop does (`volume_health` in
  `failover/zone_loop/evidence.rs`): state `in-use` or `available` with a status check of `ok` reads available,
  and no other reading does. A record of `Instance` reach holds its data on its owner's instance storage, which
  the provider documents as lost when the instance stops, hibernates or terminates. So for each such record,
  ahead of its shard's batch, read the owner's instance, whose id the directory holds for the owner's host:
  `aws ec2 describe-instances --profile {ec2_read_profile} --region {region} --instance-ids <instance id> --query 'Reservations[].Instances[].{id:InstanceId,state:State.Name,launch:LaunchTime}'`,
  and compare its id and its launch time with the ones `{zone_baseline}` holds for that host: an instance the
  provider started again since that read shows a later launch time. The provider's automatic recovery keeps the
  instance id and appears to the instance as an unplanned reboot, and its CloudWatch action based form loses the
  data on instance store volumes; nothing the provider documents says that a recovery moves the launch time, so
  these three fields do not show one. Read also the account's Health Dashboard for an automatic recovery event
  that names the instance since the read of `{zone_baseline}` (`AWS_EC2_INSTANCE_AUTO_RECOVERY_SUCCESS`,
  `AWS_EC2_INSTANCE_AUTO_RECOVERY_FAILURE`, `AWS_EC2_SIMPLIFIED_AUTO_RECOVERY_SUCCESS` or
  `AWS_EC2_SIMPLIFIED_AUTO_RECOVERY_FAILURE`); the command that reads those events reads
  `TBD - BLOCKS EXECUTION`. The provider documents that its Health API answers an account enrolled in a Business
  Support+, Enterprise Support or Unified Operations plan, or, in a Region that offers none of those plans or for
  an account that has not moved to them, a Business, Enterprise On-Ramp or Enterprise Support plan, and that a
  call from any other account returns `SubscriptionRequiredException`; the provider keeps each event readable for
  up to 90 days, in the console and in the API. A `SubscriptionRequiredException` reply, and a read of `{zone_baseline}`
  more than 90 days back, are each an event history that cannot be read. The time of the read of `{zone_baseline}`
  is the time it states for the provider listing that gave the owner's instance id and launch time; a
  `{zone_baseline}` that states no such time is an event history that cannot be read too. So is a read of the
  events that does not cover the owner's instance over the whole interval from that time to this step, as a view
  of recent events alone or a listing whose pages stop short. Where `{zone_baseline}` holds the shard
  records alone, with no instance id and launch time for the owner's host, the comparison cannot be made, which
  counts as a failed read. Where an entry of the shard's owner stands at the record's
  tenure in a fresh report, read it as step 4 does. Where the listing holds no row for the device of such a
  record, this step reads no state of the device itself ahead of the batch; the owner's entry shows it only
  behind the batch (step 4), and step 5's precondition reads it again. In a repetition before a later batch, read also the
  rows' blocker `DeviceFailureHold` ([RB-hold-device](RB-hold-device.md#step-d1-read-the-hold)) and, for each
  shard of `Instance` reach that an earlier batch started, its owner's entry
  ([reading a host report](README.md#reading-a-host-report)). The rows do not give a volume's read for a record
  of `Instance` or `Attached` reach, which the survey reads protected in every state of the volume alone
  (`Zone::protected` in `failover/zone_loop/plan.rs`): past `E = 0`, while its owner's host answers, its row reads
  `Protected` behind a confirmed loss of its active volume, with a blocker only where the owner's side gives one, until
  the evidence of a lost tenure stands ([RB-retirement](RB-retirement.md#a-single-reach-shard)), and then a replacement
  state.
- **Expected invariant:** every shard record still names the owner, the volume and the generation it named before
  the outage, and a checkpoint, the one named at this read. So each restart of a record of `Shared` or `Attached` reach
  can load warm where its own read still names one, and step 4 reads whether it did. The
  joined listing reads the active volume of each such record available, as it reads the device of a record of
  `Instance` reach that it shows. For a record of `Instance` reach the owner's instance reads `running` or
  `pending` under the id the directory held at the read of `{zone_baseline}`, with a launch time no later than
  that read. The Health Dashboard holds no automatic recovery event for that instance since that read. The step holds
  no reading of the device of such a record that the listing does not show, so it promises no warm load for it ahead
  of its batch. Of the shard of a named row the invariant asks the volume and the generation alone.
- **Timeout:** none.
- **Deviation:** Before the first batch, each of these stops the return before step 3, and each has its own way
  on. Each way on from a stop of this Deviation, before the first batch or in a later repetition, is a way back
  as step 1's Action names it, and the one pass that that Action asks at every way back is taken behind what
  that way on orders of the runbook that it opens and ahead of the repeat of this step with which that way on
  ends, and so ahead of any start, and at no earlier place; a repetition of this step in a return that has
  neither stopped nor paused takes none.
  A record whose read fails or whose bytes do not decode goes to the store guide
  ([RB-route-store](RB-route-store.md)): a store that fails or times out requests is an outage
  ([RB-store-degraded](RB-store-degraded.md)), and one shard whose records do not decode is the guide's entry for
  `store-unread`. `unnamed_volumes` above 0 opens [RB-volume-unnamed](RB-volume-unnamed.md). `unnamed_volumes` null
  is a tick whose count is incomplete: read a later tick before step 3; where it stays null, `complete` names the
  source, `volumes` false the volume listing ([RB-control-plane](RB-control-plane.md)) and `store` false a store
  read (the store guide). Where a record's owner, active volume or generation differs from the baseline, a record
  reads `E = 0`, or the baseline is missing, no runbook of this directory takes the case: escalate to
  `{escalation_owner}` with the record and the baseline. A replacement that started shows in the shard's row, which
  the list below routes. In the repetition before a later batch, an owner that changed at the same volume and
  generation and a higher attempt counter is judged by step 3's precondition, by whichever outcome it states:
  it accepts and records a takeover only with the write and earlier return established, keeps one
  pending, or stops the return;
  every other difference stops the return as before the first batch. The repetition before step 5 clears the
  hold judges a changed owner the same way, and an owner step 3 recorded as a takeover passes every later
  repetition. A record names no checkpoint: its restart
  is cold; escalate to `{escalation_owner}` before its batch starts. The stop test is rows 5 to 8 and 11 of the table in
  [step G1 of the device guide](RB-route-device.md#step-g1-read-the-alarms-series), read over the active volume
  of each record of `Shared` or `Attached` reach and over the device of a record of `Instance` reach that the
  listing shows. Such a volume stops the return before step 3, before the first batch and in each repetition,
  whatever its shard's row reads, where the joined listing shows it in state `error` with a status value (row
  5), with a status check that is missing or reads `insufficient-data` (row 6), in another state than `in-use`
  and `available` or with a status check that reads `impaired` or `warning` (row 7), or not at all (row 8). The
  return stops at the first such listing and starts no batch over it. The volume of a named row is outside this test.
  For a status check that is missing or
  reads `insufficient-data` (row 6), list again before any route, as that row does: after `loss_ticks` (2)
  further reads that still show it, take the routes below, and a read that shows a value goes on by that value.
  Every other reading takes the routes below at once. The
  loop gives a volume of row 6 in another state than `error`, and a volume of row 8, no health value (`volume_health`), so the shard's row reads no loss state
  and no `VolumeImpaired`: for a start or a step in flight over the volume the plan makes the work idle, keeps
  the enrollment's state and supplies `ControlPlaneUnavailable` where the enrollment gave no blocker, and work
  that is already idle gets no such mark (`assess` in `failover/zone_loop/plan.rs`). The lost count leaves the
  volume out and `zones.volumes.unknown` alone counts it, which `status.json` prints as `part.volumes.unknown`,
  with one exception: a volume whose last judgement read lost stays in the lost count through a failed volume
  listing, and counts as lost on each whole listing that shows the volume in state `error` while its health
  reads impaired or unjudged
  (LOST-CARRIED in `failover/report/status/build.rs`). The row gives the way on: a row in another state than the eight by the list
  below, as `VolumeImpaired` to [an impaired volume](RB-hold-device.md#an-impaired-volume) and
  `RetirementRequested` to [RB-retirement](RB-retirement.md); every other row, as `Protected`, `Initial`,
  `Enrolling`, `NoCandidate`, `Closed`, `StandbyUnknown`, `StandbySilent`, `StandbyUnhealthy` or `OwnerUnknown`, to
  [a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone) with the row and the volume, whose escalation
  applies to a record of `Instance` or `Attached` reach. For a record of `Shared` reach behind such a row, which
  that section's step A1 does not admit and its escalation does not cover, escalate to `{escalation_owner}` with
  the row, the record and the listing. A record that names a completed replacement is read by
  the replacement it names (row 11), so the volume it named before stops nothing, deleted or in state `error`.
  A record of `Instance` reach whose owner's instance reads `stopping`, `stopped`, `shutting-down` or
  `terminated`, shows a launch time later than the read of `{zone_baseline}` or another id than the directory
  held at that read, or whose instance read fails, stops the return for that shard ahead of its batch; a reply
  that leaves the instance out, or one of the three fields, and a baseline with no instance reading for the
  owner's host each count as a failed read. An automatic recovery event of the provider that names the instance
  since that read stops the return for that shard too, and so does an event history that cannot be read. Its
  instance storage does not hold the record's data any longer, or the read does not show that it does. Start no
  batch that holds that owner, and take the shard with the row and the record to
  [step I1 of RB-blocker](RB-blocker.md#step-i1-read-the-owners-instance), whose table goes by the state of the instance; for an instance that reads `running` or `pending` there, or whose read
  failed, escalate to `{escalation_owner}`. A named row's shard is not taken there, since its receipt holds the mark.
  In a
  repetition before a later batch, a row whose `blocker` reads `DeviceFailureHold` stops the return
  ([RB-hold-device](RB-hold-device.md#step-d1-read-the-hold)), and so does a shard of `Instance` reach that an
  earlier batch started whose owner's report holds no entry for it: read a later report, and open
  [RB-blocker](RB-blocker.md) for the shard where the entry stays missing. So does a row whose `blocker` reads
  `StandbySilent` where the owner's entry, the last report of the named standby, of the row's `host` or, for a row that prints no
  host, one of the other reports the Action reads for it shows a device-failure hold on the shard's active volume. Hand
  [RB-hold-device](RB-hold-device.md#step-d1-read-the-hold) the host whose report shows the hold, the shard and
  the volume. A report of those that cannot be read shows no hold and rules none out: read it again before
  step 3 or, in the repetition of step 5's precondition, before the clearing, and stop the return for that
  shard while the read keeps failing. A listing that fails or is cut short
  shows no volume's state: read it again before step 3 or, in the repetition of step 5's precondition, before
  the clearing, and open [RB-control-plane](RB-control-plane.md) where it keeps failing. A shard row in another
  state than the eight, but for the `LossUnconfirmed` and `Replacing` rows that the Action passes, stops
  the return before step 3, before the first batch and in each repetition, whatever the records and the count read.
  Open the runbook of the row's state:
  - `ReplacementHeld`: [RB-correlated-hold](RB-correlated-hold.md), from its step 1. Behind its release the row reads
    `Replacing`: repeat step 2.
  - `Replacing` that does not wait for the hold alone, or `LossUnconfirmed` beside a record of `Shared` reach:
    [a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone).
  - `LossUnconfirmed` beside a record of `Instance` or `Attached` reach whose owner's host a batch started:
    [a single-reach shard whose host does not answer](RB-blocker.md#a-single-reach-shard-whose-host-does-not-answer).
  - `ReplacementExhausted`: [an exhausted generation](RB-correlated-hold.md#an-exhausted-generation).
  - `VolumeImpaired`: [an impaired volume](RB-hold-device.md#an-impaired-volume).
  - `RetirementRequested`: [RB-retirement](RB-retirement.md).
  - `Unobserved`: the tick did not read the shard's records, so the row shows neither a loss nor a receipt of
    the shard, and step 2 has not passed for it. With `source` `Store`, open the store guide at its row
    `store-unread` ([RB-route-store](RB-route-store.md)).
    With `source` `Directory` or `Succession`, the loop admitted no directory file: open
    [RB-control-plane](RB-control-plane.md), whose step 1 reads the refusal; take no repair of the directory
    file from that runbook where the file that the loop refused is this run's own edit of the hold through step
    1 of RB-zone-hold or is itself a restore of that edit that the Rollback of step 1 of RB-zone-hold orders:
    follow that step's Deviation and Rollback for the file, the Rollback's stop among them. Where such a restore is
    itself refused, this return stops there as well: that rollback stays open until it is closed on the word of
    `{escalation_owner}`, as that Rollback states, and nothing more of this route applies until that step's Evidence
    records the rollback as closed, on whose word, and the `version` that the loop admitted for the close.
    Behind that record, or where a document showed the restore admitted,
    the return goes on only behind a
    fresh admitted tick that a later read shows, with step 2 run whole. Where the refused file is step 1's own edit,
    [RB-zone-hold](RB-zone-hold.md#step-1-set-or-clear-the-flag) restores the content from before that edit whole,
    in which `zone_hold` reads as it did before step 1 set it. Where the read that its Rollback asks ahead of a
    restore that writes `false` keeps the hold set, every other line of that content goes back at once and that one
    value is owed: this run stays open, with its holder and the time of its next read named, until that read permits
    the write of `false`. So a repaired file can leave the hold
    cleared, and while a file is refused the document reports the hold of the directory the loop last admitted
    (`survey` in `failover/zone_loop/plan.rs`).
    After the repair, read `holds.operator` on a fresh admitted tick and follow step 1 on that sample. Once an
    admitted sample reads true without calling for another read under the lock, run step 2 again on a tick that read
    every shard that `{zone_baseline}` names, the shard of each row that read `Unobserved` among them. Where no row
    ever stood, since the loop had admitted no directory, that baseline names the shards.
  - `Initial`: the record reads `E = 0`, or the store holds no record of the shard and the census no slot for
    it; escalate to `{escalation_owner}` with the row.
  - One of the eight states with the blocker `RestartHeld`, or a row of the eight states with another blocker
    whose owner's report holds the held restart's entry the Action reads: a restart of the shard holds on an
    ownership write of unknown outcome, which may still commit. The planner shows the held restart as the
    blocker `RestartHeld` on a `Protected` row, and on a row of the enrolling states that carries no blocker of
    its own (`assess` in `failover/zone_loop/plan.rs`), so the state alone does not show it. Open
    [RB-unknown-write](RB-unknown-write.md), and run step 2 again when it ends.
- **Retry or reconcile:** none, but each repetition that a step of this runbook orders.
- **Rollback or roll-forward:** none.
- **Evidence:** the document, the shard records, each active volume's live attach entries, each host report
  read for a row whose `blocker` reads `StandbySilent`, with a read of one that failed, and the listing of
  the zone's volumes joined with its status checks.

### Step 3: Start the hosts in order

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step 2, repeated right before each batch. The operator hold stops a fresh host's attach; it does
  not stop the loop from designating a returned host that already holds a live attach of a shard, and that host can
  then take over a shard whose owner a later batch starts. A record whose active volume or generation differs from
  the baseline stops the return there (step 2's deviation). A record that names another owner than the baseline, at
  the same volume and generation and a higher attempt counter, is judged here as a possible takeover: the record does not show
  which write changed the owner or when the host returned. With each report read for this check, including
  later reads of a pending entry and the further read for no advance, sample and record the hold by step 1.
  On a false sample pause for step 1 and a fresh step 2.
  Pause the same way on any other admitted sample that sends the run back to step 1; on a document with
  `directory_version` null take step 2's directory refusal route first, with either displayed value; where a
  fresh document cannot be read, stay paused as step 1 states.
  After any of these interruptions, once a fresh admitted sample reads true without calling for another read
  under the lock, repeat step 2 and this check's report reads before accepting or recording a takeover. Each of
  these interruptions is a pause, and the way back from it is the one pass that step 1's Action asks at every
  way back, taken ahead of that repeat of step 2; the sample that ends that pass is that sample.
  To accept and record a takeover, require the starts
  and ownership reads to place the new host's return and the change before the former owner's return. Identify
  the write by `takeover` in `entries.recovery.kind` on the completed matching entry, or by separate evidence
  of this change by that host's takeover. A `restart` or `lineage` kind does not identify the write.
  If the entry passes the checks below but either requirement fails, record the new owner, tenure and kind and
  take step 2's changed-owner stop as before the first batch. A standby's takeover keeps the volume and the
  generation and can load warm under the operator hold. It
  is accepted once the newly named owner's entry for the shard stands at the record's tenure, `entries.tenure.g` the
  record's generation and `entries.tenure.a` twice its attempt counter, reads `entries.recovery.outcome`
  `completed`, passes the serving check as step 4's Expected invariant words it (`entries.serving` `serving`,
  `entries.phase` neither `held` nor `parked`, `entries.withheld` false and `entries.refusal` null), and shows the warm
  load as that invariant reads it:
  `entries.readiness` `live`, `entries.metadata` `open`, `entries.load_refusal` null, and a retention account
  `entries.retention` whose `installed` is above 0 and whose `first_damage` reads null. The takeover writes the
  ownership change before it starts the device, fences coverage and loads; the host builds the takeover's tenure
  as it builds a restart's and brings it up by the same load (`recover` for the restart and `stand_by` for the
  takeover in `host/recover.rs`, `bring_up` in `host/serve.rs`), so its account can read 0 installed entries or a
  damage as a restart's can. For a host of an earlier batch this is the one read of that account: step 4 read
  the host's entries before it took the shard over. Its `entries.recovery.kind` reads `takeover` where the
  takeover ran to its end. It
  reads `restart`, or `lineage` when that restart finds another host's recorded pair still holding the reservation,
  where the takeover's write committed and the sequence then refused or lost the write's reply: the host ends that
  incarnation (`Takeover::next` in `failover/takeover.rs`), its next one reads the record that names it owner and
  runs the same-host restart (`Role::Restart` in `host/recover.rs`), which bumps `E` once more, and the kind names
  the sequence the last attempt ran. Record the takeover then, and read that shard's owner from the record from then
  on; its former owner returns as a standby or unnamed. A changed owner whose entry has not reached `completed` and
  `serving` at the record's tenure, because it parks or fails in its recovery, or whose entry reads `entries.phase`
  `held` or `parked`, is no accepted takeover: start no
  further batch and open [RB-blocker](RB-blocker.md) for the shard. A changed owner whose entry reads
  `completed` and `serving` at the record's tenure with `entries.withheld` true, or with a label in
  `entries.refusal`, is not accepted yet: the takeover stays pending until a later report reads
  `entries.withheld` false and `entries.refusal` null, as step 4's Deviation keeps a batch pending on such an
  entry and ends the wait only on a later entry that passes the whole serving check; start no further batch
  meanwhile. A takeover still pending when `{restart_wait}` has passed since its entry was first read leaves the
  return stopped there: read `holds.operator` in the current document then, and the record names it as read,
  with the entry and the two fields as each report read them.
  A changed owner whose report does not advance, as step 4's Expected invariant reads a report, has not passed
  the serving check either, whatever its entry reads: the takeover is not accepted, and no further batch
  starts. Apply any immediate stop here first. Where the one further read that invariant asks still shows no advance,
  take the escalation that step 4's Deviation names for a host that does not report, whichever batch started
  the changed owner's host, with no wait for `{restart_wait}`. Read `holds.operator` in the current document
  then, and record it as read, with each readable report's `writer.boot` and `sequence`; note any failed read.
  The wait applies only where the withhold or the label is all that the entry lacks: a
  changed owner whose entry serves at the record's tenure but does not show the warm load takes the escalation below at once, with no wait
  for the two fields.
  A changed owner whose entry serves at the
  record's tenure and does not show the warm load is no accepted takeover either: start no further batch, keep the
  hold and escalate to `{escalation_owner}` with the entry, as step 4's Deviation reads an owner entry that
  serves without the warm load.
- **Target proof:** each batch's hosts in the directory, by partition; and `{origin_baseline}`, the zone's origin
  request rate read from `{origin_rate_source}` over a window that ended before the outage began, recorded with
  that window and the further facts that the Entry conditions ask of it before the first batch starts.
- **Action:** start the zone's hosts `{return_batch}` at a time, one partition before the next:
  `TBD - BLOCKS EXECUTION` (the instance start is outside this repository, the supervisor this repository
  holds, the owner binary's word `supervise` under the unit `kestrike-owner@.service`, runs a lab build alone, and the owner
  has not set the batch size). Wait for step 4 on each batch before the next. Right before each start, of a
  batch, of a host within a batch or of the hosts of a cycle, read `holds.operator` in the current document
  and record it as read. Require an admitted tick as in step 2; on directory refusal start nothing and take
  its repair route.
  On an admitted sample that sends the run back to step 1, start nothing and follow that step. Where a fresh
  document cannot be read, start nothing and stay paused as step 1 states. After any of these three
  interruptions, repeat step 2 once a fresh admitted sample reads true without calling for another read under
  the lock, and behind that sample, before the next start, take the Precondition's report reads for each changed
  owner, also where its takeover was accepted and recorded before the interruption, and judge those reads,
  including the account read repeated here for a recorded takeover, by whichever outcome the Precondition
  states, without counting an entry as still pending across its acceptance; start nothing until those reads
  pass. The way back from each of these three interruptions is the one pass that step 1's Action asks at every
  way back, taken ahead of that repeat of step 2, and the sample that ends that pass is that sample; the repeat
  of step 2 right before a start in a return that has neither stopped nor paused takes no pass.
  Keep already started hosts running. If any of this batch started,
  verify those hosts by step 4 and repeat step 2 again right before the next start. Order the remaining starts
  from that fresh pass, subject to the global aborts; do not start a host twice. Within a batch,
  start a shard's
  owner first and verify it by step 4 before any other host of the batch that holds a live attach of that shard's
  volume (the volume records of step 2 list the attaches): the loop can designate such a host through its attach
  while the owner is still down, and it can then take the shard over. Hosts whose attaches form a cycle have no such
  order: two hosts that each own a shard whose volume the other holds a live attach of, or a longer ring in which
  each host owns a shard whose volume the next host holds a live attach of. For each cycle, start them together
  in one act, so that each runs its own restart before another's silence can count against it, and read in step
  4 which host each record names.
- **Expected invariant:** each returning owner reaches its tenure only by its own acknowledged bump, and a host
  that takes a shard over does so by the takeover's own bump: one owner for each attempt.
- **Timeout:** `{restart_wait}` per batch.
- **Deviation:** no rate from before the outage can be read, one lacks a fact that the Entry conditions ask of
  it, its coverage leaves out a part of its window, or its selector leaves out a host of the zone: the budget cannot be judged; start no batch and
  escalate to `{escalation_owner}`. An owner's restart holds or parks on another shard than a named row's: the batch
  is not verified (step 4); start
  no further batch, keep the operator hold, and open [RB-blocker](RB-blocker.md) for the shard. A restart of an
  owner ahead of the bind of its volume refuses `driver` and holds until the bind, which the unit of
  [the bind at boot](RB-bind-volume.md#the-bind-at-boot) makes for the one state directory that it serves, where
  its run exits 0, and a person as that section states in every other case: that hold is no fault of the device.
  The start itself
  can bring that park to a shard of shared reach whose owner's instance had stopped, where the stop or the start
  ended the holder's registration: on the kernel's driver a stopped holder's registration was gone at that host's
  next start; on the cache's own driver, the one an owner's restart admits (`Driver::KernelBinding` in
  `failover/restart.rs`), it stood and held behind four stops and starts of the instance on one volume, and the
  owner's start behind each opened warm
  ([the row REGISTRATION-END](../../storage-assumptions.md#the-assumptions)). An owner's restart that reads
  nobody holding refuses `unheld` and parks (`admit` in `failover/restart.rs`, `restart_exit` in
  `host/recover.rs`); a report of the host that carries the shard's entry then reads
  `entries.recovery.outcome` `refused` and `entries.recovery.check` `unheld`, and the way on is
  [RB-blocker's section on that restart](RB-blocker.md#a-restart-that-finds-nobody-holding), which ends at the
  escalation of its step U2. The return is then
  stopped: the verified batches keep running, the later hosts stay down, and the record names the shard, its
  blocker and the batches started. While the return is stopped, read `holds.operator` at each review of it, as
  step 2 of RB-zone-hold reviews a hold, and record it as read; where it reads false, step 1's Action applies.
  A stopped return goes on only by the one pass that step 1's Action asks at every way back, which it takes once
  the shard's owner entry reads `entries.recovery.outcome` `completed` and `entries.serving` `serving`, or once
  RB-blocker ends with the shard served by the host its record names. Then repeat step 2, and verify by step 4
  the hosts of the stopped batch that were started, every owner entry of theirs included: those two fields are
  short of step 4's reads, and step 4's Deviation applies, so an entry that serves with a withhold or a refusal
  label, an entry that serves without the warm load, a host that does not run or report, an origin rate past
  `{origin_load_budget}` above `{origin_baseline}`, or a rate that leaves the batch decision "not established" keeps the
  return stopped. Then repeat step 2 once more, right
  before the start, as the Precondition asks before each batch:
  that step 4 pass takes time and reads the shards of the started hosts alone, and a write that a stopped host
  left in flight can commit in the meantime (this step's Rollback row). Then start the hosts of the stopped
  batch that were not yet started, in the Action's order within a batch: each shard's owner first, verified by
  step 4 before any other host of the batch that holds a live attach of that shard's volume, and the hosts of a
  cycle together in one act. The operator hold does not stand in for that order: it withholds a new attach and
  not the designation of a host that holds a live attach (HOLDS in `failover/zone_loop/plan.rs`). Verify the
  whole batch by step 4, and only then start the next batch. A stop that RB-blocker ends at an escalation stays
  stopped until `{escalation_owner}` decides.
- **Retry or reconcile:** the supervisor reruns; the operator starts each host once.
- **Rollback or roll-forward:** keep a verified batch running and pause the later starts (step 4's deviation).
  Stopping hosts whose owners serve is no rollback: a live standby of an earlier batch is nominated and takes the
  shard over, and a shard with no standby online stops serving. A batch stopped before any of its owners serves
  does not leave the records as they were: a host that started can commit store writes before it holds a tenure.
  An owner's restart bumps `E` on the shard record (step 6) and fences the coverage pages (step 9) before
  `Restart::run` returns the result the host builds the tenure from (`failover/restart.rs`). A waiting host that
  holds a live attach with no enrolled pair, where the records admit it as a standby, writes its enrollment into
  the volume record (`enroll_standby` in `failover/reconcile.rs`). A returned standby's takeover commits its
  ownership write before its first device command (`Takeover::run` in `failover/takeover.rs`). A write the host
  issued and got no reply to, as one in flight when the host stops, can still commit
  ([RB-unknown-write](RB-unknown-write.md)). After stopping a batch, repeat step 2 before any further act, and
  read and record with it each shard record's attempt counter and the pairs each active volume's record
  enrolls: step 2 compares owner, active volume and generation, so a record whose `E` alone rose passes its
  comparison. That repetition is a snapshot. The store client names no time after which a write of unknown
  outcome can no longer commit (SERIAL-ISSUE in `storage/store/client.rs`), so a write a stopped host left in
  flight can change a record's owner or attempt counter after the read, and no wait ends that window. Act on no
  record read issued before the stop, and start the next batch only on step 2's repetition right before it. The
  snapshot is a read of the stopped return and takes no pass: the way back from a batch so stopped is the one
  pass that step 1's Action asks at every way back, taken behind the snapshot and ahead of step 2's repetition
  right before the next batch. A write that commits after that repetition shows in step 4's read of the batch's
  shard records (its Deviation for a record that names another owner, and for an owner entry below the record's
  attempt counter). A started host that reports such a write itself, by the alarm `unknown-recovery-write` or
  the blocker `RestartHeld` on the shard's row, is [RB-unknown-write](RB-unknown-write.md)'s.
- **Evidence:** the start times. Keep each pre-start hold sample with the hosts started or left stopped; keep
  each hold review and the hold sample with each report read. For each changed owner judged here, including
  on a repetition of step 2, keep the start evidence, the decision and what identified the write, if known.
  Keep the observer's time of both report reads compared for advance and of every further read. For each read
  keep the shard record and `ver` used for the comparison. For each readable report keep its host, `writer.boot`,
  `sequence` and matching entry where present; note any missing entry or failed read.

### Step 4: Verify each restart

- **Effect:** READ-ONLY
- **Precondition:** a batch started.
- **Target proof:** every host of the batch, the batch's owner entries, and the shard record and the receipt
  item of each shard of the batch.
- **Action:** for every host of the batch, one that owns no shard included, require a row showing its instance running in
  `aws ec2 describe-instance-status --profile {ec2_read_profile} --region {region} --instance-ids <instance ids>`
  and a report issued after its start. Read `writer.boot` and `sequence` as the Expected invariant states;
  without the running row or evidence of issue after start, the host is not verified. Then, for each owner entry, read `entries.recovery.kind` (`restart`;
  `lineage` when its restart ran the lineage arm against another host's recorded holder, the pair of a predecessor
  owner, as after a handoff or a takeover that was in flight when the zone stopped; or `takeover` when a host that
  returned earlier took the shard over while its owner was still down, which step 3's comparison then records,
  and that host reads `restart` or `lineage` where its takeover's write committed and its next incarnation
  finished by the restart; `entries.recovery.outcome` says whether the arm completed), its tenure
  `entries.tenure.g` and `entries.tenure.a`, `entries.coverage`, `entries.times.loaded_us`, the four fields of the
  serving check (`entries.serving`, `entries.phase`, `entries.withheld` and `entries.refusal`), and the fields that say
  how
  the volume loaded: `entries.readiness`, `entries.metadata`,
  `entries.load_refusal`, the retention account `entries.retention` with its `installed` and `first_damage`,
  `entries.times.retained_us`, and from two reports of one tenure `entries.read_defects` and `entries.read_errors`
  ([reading a host report](README.md#reading-a-host-report)). Then read each shard record of the batch strongly
  consistent, as step 2 reads it ([reading a store record](README.md#reading-a-store-record); the same decode,
  `kestrike-record 'shard#<shard>'`): its owner, active volume, generation, attempt counter and named checkpoint, in its
  `owner:`, `active:`, `generation:`, `attempts:` and `checkpoint:` lines. For hosts started together
  as a cycle, this read names the owner of each of their shards. It selects the owner, the active volume and the tenure
  that the serving check judges, so the check's two reports are read behind it, also where it names what the entries
  already showed: take that pair and read the record once more, inside
  the same deadline. Read the item `replacement#<shard>` of each
  shard of the batch the same way. No item shows, with no decode, that the shard has no receipt; the generation
  of an item's request is the `generation:` line of `kestrike-record 'replacement#<shard>'`. Read the zone's origin
  request rate `{origin_rate_source}`. Save that rate with the edges of the bucket that it counts, its coverage of that
  bucket, the selector as the source resolved it and its scope; record a service-wide rate as not the zone's. With each
  read of this step, a later read of a pending entry included, read `holds.operator` in the current document
  and record it as read.
- **Expected invariant:** the shard of a named row is asked one thing here and in the Deviation: its record names the
  baseline's volume and generation, and its receipt reads as the last repetition of step 2 recorded it. Its owner
  cannot serve from a lost volume, so no entry of it is asked for. Every host of the batch runs and reports; every
  owner entry of the batch reads
  `entries.recovery.outcome` `completed`, passes the serving check, and shows a warm load, whose source checkpoint no
  field of the report names (`entries.checkpoint` is the one that the shard record names): `entries.readiness` `live`,
  `entries.metadata` `open`,
  `entries.load_refusal` null, and a retention account `entries.retention` whose `installed` is above 0 and
  whose `first_damage` reads null. The account decides the warm load. `entries.times.retained_us` is set beside
  such an account where the entry's times are available, and a null beside it is the Deviation's reading, which
  leaves the batch verified. The entry also carries its load time
  `entries.times.loaded_us`, which shows no warm load: a cold start carries it too. Coverage fenced before the
  first admission. The generation unchanged: each shard record of the batch names the baseline's active volume
  and generation; its owner entry stands at the record's tenure, `entries.tenure.g` that generation and
  `entries.tenure.a` twice the record's attempt counter; and the shard has no receipt, or one whose request's
  generation is not above the record's. The origin rate at most `{origin_load_budget}` above
  `{origin_baseline}`, on a rate that the Deviation does not leave "not established". This is [the serving check](README.md#the-serving-check) of these runbooks, taken for a batch. It reads four
  fields of the owner entry at the record's owner, active volume and tenure: `entries.serving` reads `serving`,
  `entries.phase` reads neither `held` nor `parked`, `entries.withheld` reads false and `entries.refusal` reads null. A
  held or parked entry keeps the serving state of the tenure that ended, so its phase is read ahead of that state
  (`entry_class` in `failover/report/status/build.rs`). The four fields are a sample taken when the entry was built, and
  each of them can change inside
  one tenure. So take the entry from a report that advances when the step decides: read the host's report
  twice then, as far apart as step 2 of that check asks, each read
  behind the host's start, and take the entry from the later read where it shows the same `writer.boot` as
  the earlier one at a `sequence` above that read's by as many seals as that step asks, and above any already read for that host and boot in this run.
  The earlier read's entry passes the four fields at the same tenure as well, since one fresh report can carry the
  last status of a tenure that ended.
  Include reports without a matching entry, through retries and step 5.
  Use the top-level `report_period_us` from an authorized reading of the reconciler configuration in effect
  for this deployment. If the evidence does not establish that value as the host writer's sealing period,
  stop.
  Before starting a batch, allow within `{restart_wait}` for startup, read time and twice the time between the two reads of a pair
  per group that must be verified in turn. If that schedule cannot fit, do not start. Count elapsed time
  from the first start in the batch. Allow for the same reads at takeover and before clearing, including
  the named standbys. Keep any earlier batch deadline while that batch is being verified. For an owner entry
  pending on a withhold or refusal in step 3 or 5, count `{restart_wait}` from the first read of that entry,
  without restarting it.
  This is not a timer for the whole clearing precondition or one started by a failed report read.
  Take the later reads the step asks for within the applicable bound. If another retry would need a wait
  the step does not bound, or time runs out before the evidence is in hand, stop unverified, not on a
  finding of silence. Start no further batch
  and do not clear the hold. A read that shows another `writer.boot` is no advance by itself: a
  boot is a nonce with no order, and `sequence` starts again with each boot. A different boot, even on the
  further read, breaks the comparison; it neither shows silence nor bars either boot from a later pair.
  Use a pair only if the report source establishes that its boot is the host's current writer at the decision.
  Acceptance, arrival order and seal time do not establish that. If the changed read is from that writer,
  start a new comparison from it within the same deadline; otherwise stay pending for a pair from the current writer.
  After a nonadvancing pair from the current writer, read again two sealing periods later; if that writer's
  post-event report still shows no advance, follow the applicable Deviation without inferring that reporting stopped.
  This step looks for an advance after the host's start, and step 5 after the last batch is verified, by reads
  each made behind that event; neither the advance nor the stated time establishes issue after the event:
  that time is the later of the writer's best-effort wall-clock reading and its previous stamp in this boot. An advancing pair shows a higher sequence from the same writer at the later read, not when the report arrived
  or when the host sealed it.
  `entries.withheld` reads true while the owner's serving gate answers each GET that reaches it as a miss, a
  GET parked behind a fill at its wake included; a device read already admitted runs on, and the flag
  promises nothing of how it ends. The gate withholds an otherwise admissible GET when the tenure's recorded refresh is over 5 s old and
  its recorded zone-peer time is over 1 s past its current failure mark and no more than 10 s old
  ([RB-store-degraded](RB-store-degraded.md#what-the-code-does-during-an-outage)). `entries.refusal` reads
  null if the owner's read gate would admit a read when the entry was built; a label there on a serving entry
  names the last recorded cause, or reads `admission` where none is recorded, and shows that the owner's read
  gate would refuse a read when the entry was built. The check's four fields are four of the readings that the rollout gate's grade
  asks of a serving host. The check does not ask the entry's served count `entries.served`, which that grade
  asks above 0: the count is of the tenure's completed reads, so no traffic since the tenure began is no failed
  probe. A hit that an operator observed is no reading of the entry: record it apart from the check, which it
  neither passes nor fails. Three further statements stand apart from the check and from each other, each recorded on
  its own ground alone: no slot damage detected, on a null `first_damage` in this load's account; no new counted read
  failure, on `entries.read_defects` and `entries.read_errors` that both state a count and stand still across two
  reports of one tenure, the second of them below 254, where it stops counting; and payloads verified for named keys, on
  a complete read of each named key whose bytes equal those known for it.
- **Timeout:** `{restart_wait}`.
- **Deviation:** the origin rate passes `{origin_load_budget}` above `{origin_baseline}`: pause the starts and
  escalate. A rate saved with no interval or no coverage, one saved with no selector or no scope, one whose resolved
  selector leaves out a host of the zone, one of an earlier batch among them, one whose bucket does not open behind the last start of the
  batch, one whose coverage leaves out a part of its bucket, and a service-wide rate each leave the batch decision "not
  established": start no further batch from it. A baseline that lacks one of the facts that the Entry conditions ask of
  it, whose coverage leaves out a part of its window or whose selector leaves out a host of the zone, leaves every batch so, and nobody supplies the fact behind the outage. The decision waits for a rate of the zone
  that has none of these faults, up to this step's Timeout. Behind it the batch is unverified as one that is still
  pending: escalate to `{escalation_owner}` with the rates as saved. A host of the batch does not run or report: the
  batch is not verified; start no further batch and escalate to `{escalation_owner}`. An owner entry short of a
  completed recovery and `serving`, held, parked or failed after
  its fence: the batch is not verified either; start no further batch, keep the hold and open
  [RB-blocker](RB-blocker.md) for that shard. A warm load that refused is such an entry: it never reads `serving`.
  An owner entry that reads `serving` with `entries.withheld` true, or with a label in `entries.refusal`, keeps
  the batch pending until a later report reads `entries.withheld` false and `entries.refusal` null: the batch is
  not verified, so start no further batch and keep the hold. With each later report, read the shard record
  again, strongly consistent, and look for the entry at the owner, active volume and tenure that it names
  then: without a usable record and matching entry the batch is not verified; the entry ends the wait only
  where it passes the whole serving check, `entries.serving` `serving` included.
  In step 2's later repetitions and on this step's record reads, keep the outage baseline for the active
  volume and generation, but compare the owner and attempt with the last accepted record for the shard,
  starting with its first passing preflight. A different owner at a higher attempt on that volume and generation,
  outside hosts started together as a cycle, goes by this step's deviation for a changed owner, even on a move
  back to the baseline owner. Apply step 3's checks to the new owner's entry on that volume at the new tenure
  before accepting the change; an entry that then reads another state, or
  that does not stand at the tenure the record names then, goes by the deviation of this step that it meets. The other deviations of this step apply to
  a pending entry at once, with no wait for the two fields, as for an entry that does not show the warm load.
  A batch still pending when the Timeout ends is a
  return stopped at an unverified batch: read `holds.operator` in the current document then, and the record
  names it as read, with the entry and the two fields as each report read them. A return stopped so resumes as step 3's Deviation states: repeat step 2 and verify by this step the hosts
  of the batch already started, with the whole serving check of a later entry. Repeat step 2 once more right
  before starting the remaining hosts in step 3's order, and verify the whole batch by this step.
  On an admitted sample that sends the run back to step 1, start no further batch and follow that step.
  On a document with `directory_version` null, take step 2's directory refusal route; where a fresh document
  cannot be read, start no further batch and stay paused as step 1 states. After any of these three
  interruptions, once a fresh admitted sample reads true without calling for another read under the lock, repeat
  step 2 and this step's reads, taking each deciding report with evidence that it was issued after the read of
  that sample as well as after the host's start; if the viewer lacks a way to establish that order, take step
  5's stop at the blocked read. Each way back of this Deviation, from a return stopped at an unverified batch,
  from a pause of the starts and from each of these three interruptions, is the one pass that step 1's Action
  asks at every way back, taken ahead of the repeat of step 2, and the sample that ends that pass is that
  sample.
  Keep any running `{restart_wait}` deadline.
  An owner entry that serves and does not show the warm load: the batch is not verified; start no further batch,
  keep the hold and escalate to `{escalation_owner}` with the entry. `entries.retention` reads null: the tenure ran
  no warm load and started cold, the global abort. The account reads `installed` 0: the load committed and restored
  no entry, so the shard serves from an empty index as after a cold start. The account reads a `first_damage`: the
  checkpoint slot held damaged units, and the load kept only the entries of its intact units. An entry whose account
  reads `installed` above 0 and no damage while `entries.times.retained_us` reads null shows the warm load by its
  account: its times are unavailable or out of order; record both, and that reading alone leaves the batch verified.
  A shard record whose active volume or generation differs from the baseline, an owner entry whose
  `entries.tenure.g` is not that generation, or a receipt whose request's generation is above its record's, but for
  the receipt of a named row as the last repetition of step 2 recorded it: the
  batch is not verified; start no further batch, keep the hold, and go on as step 2's Deviation does for that record
  or for the shard's row. A shard record that names another owner than step 2's last repetition read, outside
  hosts started together as a cycle: the batch is not verified; start no further batch, keep the hold and judge
  the changed owner by step 3's precondition, which accepts a takeover, keeps one pending where only a withhold or
  refusal label prevents acceptance, escalates one whose entry reads `entries.serving` `serving` at the record's
  tenure but does not show the warm load, takes the nonreporting escalation for a host that does not report or whose
  further read shows the same `writer.boot` and still no advance, or opens
  [RB-blocker](RB-blocker.md) for
  the shard. A receipt or a shard record of the batch that cannot be read or decoded is not judged: stop there
  and escalate to `{escalation_owner}` with the lines its read printed. An owner entry whose `entries.tenure.a` is below twice the record's
  attempt counter at the same generation: read a later report and, with it, the shard record again, strongly
  consistent. Without a usable record and entry the batch is not verified. Follow any preceding deviation
  the new reads meet; where this comparison still applies, judge the later entry against the owner, active volume,
  generation and attempt counter just read. If any of those changed, a below-tenure entry starts a new
  comparison within the same Timeout; record the batch as unverified if still undecided at the Timeout.
  Open [RB-blocker](RB-blocker.md) for the shard on repeated lag if both reads name the same owner, active
  volume, generation and attempt counter and the entry for that shard and volume in the later advancing
  report stays below twice that counter. For one above it, read the record again.
- **Retry or reconcile:** none, but the repeat of this step's reads that a step of this runbook orders.
- **Rollback or roll-forward:** none.
- **Evidence:** the entries and each host report's `writer.boot` and `sequence` at each of the reads that the
  advance is judged by, including reports with no entries; the shard records, the receipt items and the rate as the
  Action saves it; the checkpoint that each read of a shard record names, as the one named at that read, and the source
  checkpoint of the load as not shown by the report;
  `holds.operator` as each read of this step read it; and, apart from the serving
  check, each hit an operator observed, with its key and its time. Beside them, one comparability record of the baseline
  and the batch:
  - Routing definition in force at the baseline, with its members.
  - Routing definition in force at the batch, with its members.
  - Same population: `yes`, `no` or `unknown`; `unknown` where a definition or its members were not read. No step of
    this runbook reads a routing definition: name the source where another record gave one. This record decides no
    batch.
  - Evidence: what shows each definition and its members at its time.
  - Each rate or share cited beside the routing definition: its source, the rule that counted its numerator at the
    baseline and at the batch, the raw outcome counts and the denominator; `unknown` where a stratum of the stored
    outcomes would have to be split. For the zone's origin request rate, the fields that the Action saves with it. A hit
    share from a client's or a dashboard's feed is such a share and no reading of this runbook's own.

### Step 5: Clear the hold

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** every batch verified, and one repetition of step 2, issued after the last batch is verified,
  over every shard of the zone (its rows, the count, its records and the listing of the zone's volumes joined
  with its status checks), in which every shard row reads
  `Protected`, `Enrolling`, `NoCandidate`, `Closed`, `StandbySilent` or `StandbyUnhealthy` and no row's `blocker` shows the shard's owner or its
  standby held, where a named row stands for one of them if this repetition passes it again with no `blocker` and, in
  a build whose gate is open or cannot be read, with `holds.zone_host` and `holds.warm_up` false; the shard of a named
  row is asked for no owner entry and for no host part; and the owner entry of every shard of the zone, in a report
  issued after the last batch is
  verified, stands at the record's tenure (`entries.tenure.g` the record's generation and `entries.tenure.a`
  twice its attempt counter), reads `entries.recovery.outcome` `completed` and passes the serving check
  (`entries.serving` `serving`, `entries.phase` neither `held` nor `parked`, `entries.withheld` false and
  `entries.refusal` null), as
  step 4 reads it; and the host part of every host that a shard record of this repetition names standby, in a
  report issued after the last batch is verified, reads `detector.self_suspect_us` 0
  ([reading a host report](README.md#reading-a-host-report)). The rows do not give that read. A `NoCandidate` or
  `Closed` row carries the enrollment's own blocker, and so does an `Enrolling` row whose enrollment set one:
  the plan adds the owner's hold only to a row with no blocker of its own (`assess` in
  `failover/zone_loop/plan.rs`), so such a row does not show an owner that came to hold since its batch was
  verified. A row whose named standby the loop reads silent carries `StandbySilent` in place of each of them
  (`ShardPlan::name_silent`), in state `StandbySilent`, `StandbyUnhealthy` or `Enrolling`: that blocker shows neither host held, and
  the clearing is what lets the loop reserve and attach the standby's successor. For such a row this repetition
  reads the last report of the named standby and of the row's `host`, where the row prints one, and for a row that prints none the
  other reports step 2's Action reads for it as well: each other listed host's, with or without a live attach of the active volume, and a marked deposed
  host's. A device-failure hold on the shard's active volume in any of them holds the precondition open, as the
  blocker `DeviceFailureHold` does. Nor do the rows give the standby's read. The named standby's `SelfSuspect` is the last part of the
  same host-side blocker: the plan sets it where the shard holds no held restart and its owner entry no hold,
  and it reaches the row behind the enrollment's own blocker as the owner's hold does (`Zone::host_side` and
  `assess`), so a row with a blocker of its own does not show a named standby that suspects itself. A row with
  none shows it only while the loop reads the owner other than live or the owner's host part reads `health`
  `unhealthy` (`Zone::standby_side`); the host part's read takes the standby's dwell itself, whatever the owner
  reads. For an owner's entry and for a named standby's host part alike, make step 4's reads after the last batch
  is verified and require the report to advance; neither that advance nor its stated time establishes issue
  after verification, and until that is established the precondition stays open. The same holds for each
  report this repetition reads for a row whose `blocker` reads `StandbySilent`: a report sealed ahead of its
  host's restart shows no device-failure hold that the host has raised since.
  Record the evidence that the seal, not its delivery, followed verification, with the verification and the
  report's writer, boot and sequence. If the viewer lacks a way to establish that order for the report used,
  stop at the blocked read and take the runbook's escalation with each readable header, any read that returned
  no report, any failed read and the hold as last read. After each deciding report read, including a first
  passing comparison or the further poll, reread the shard record strongly consistent. These are separate snapshots.
  Judge the entry for the shard, owner, active volume and tenure now read and the host part of the standby now named.
  Apply step 2's stops; compare with the last accepted record for a changed owner as in step 4, including a move
  back to the baseline owner. A new tenure needs its own matching entry and a newly named host needs its own report
  comparison. Apply immediate deviations first. Attribute non-advance and its escalation to the host read,
  even if it is no longer owner. For a named standby still without an advance on the same boot at the
  further read, take the owner's non-advance escalation with the same evidence. If the deciding reads leave
  the required entry or evidence of issue missing and the deviations below give no other route, stop
  unverified then and take the runbook's escalation with each readable header, any read that returned no report,
  any failed read and the hold as last read. If a changed selection remains unchecked when the applicable
  comparison ends, end this pass unverified. Do not extend the wait or clear on superseded reads. Repeat the
  full precondition after a stop before clearing.
  Step 4 reads the records and the receipt items of its own batch alone, so include the earlier batches'
  shards in this repetition between the last batch and the
  clearing. The hold clears, where the Action clears it, on the repetition that meets this precondition in every row, every owner entry and
  every named standby's host part, not on an earlier read of the other shards. With each report read here,
  including later reads of a pending entry and the further read for no advance, sample and record the hold by
  step 1.
  On an admitted sample that sends the run back to step 1, clear nothing and follow that step.
  On a document with `directory_version` null, take step 2's directory refusal route; where a fresh document
  cannot be read, clear nothing and stay paused as step 1 states. After any of these three interruptions,
  whether it came with a report read here or behind the repetition that met this precondition and ahead of the
  Action's read under the lock, once a fresh admitted sample reads true without calling for another read under
  the lock, repeat step 2 and the rest of this precondition, and establish by the same evidence, with the same
  stop, that the seal of each deciding report followed the read of that sample as well as verification. The way
  back from each of these three interruptions, and from each stop of this precondition that clears nothing, is
  the one pass that step 1's Action asks at every way back, taken ahead of that repeat of step 2, and the sample
  that ends that pass is that sample.
  Keep any running `{restart_wait}` deadline.
  Each of these clears nothing, and step 2 is repeated in full once it ends:
  - A row in another state than the eight, as a replacement state for a volume that reads lost since its shard's
    batch was verified, unless it passes as a named row above: step 2's Deviation.
  - `holds.zone_host` or `holds.warm_up` true beside a named row, in a build whose gate is open or cannot be read:
    that hold withholds the replacement as well. Read later documents, and past `{restart_wait}` escalate the hold to
    `{escalation_owner}` with `verdicts` and `complete`.
  - A volume that step 2's stop test stops on, whatever its shard's row reads: step 2's Deviation. Past `E = 0`,
    while its owner's host answers, the row of a record of `Instance` or `Attached` reach reads `Protected` behind a
    loss of that volume while no evidence of a lost tenure stands beside it. A record of `Instance` reach whose device
    the listing does not show is read by its owner entry and the blocker
    `DeviceFailureHold`, by the bullets below.
  - A record of `Instance` reach whose owner's instance step 2's read shows stopped, started again or replaced
    since the read of `{zone_baseline}`, or whose instance read fails: step 2's Deviation.
  - A record of `Instance` reach for whose owner's instance step 2 reads an automatic recovery event of the
    provider since the read of `{zone_baseline}`, or whose event history cannot be read: step 2's Deviation. Neither
    this bullet nor the one above is for the owner of a named row.
  - A listing that fails or is cut short in this repetition: it shows no volume's state, so the precondition is
    not met. List again, and open [RB-control-plane](RB-control-plane.md) where it keeps failing.
  - A row that reads `StandbyUnknown` or `OwnerUnknown`, though step 2 passes it before a batch: the Verification
    row does not complete the return on it. Repeat step 2 on a later tick, and escalate a row that stays so to
    `{escalation_owner}` with `verdicts` and `complete`.
  - A row whose `blocker` reads `QuorumUnreachable`, `SelfSuspect`, `RecordedHolderHold` or `DeviceFailureHold`.
    The planner puts these on a row for an owner it reads lost with a standby short of a quorum, a standby that
    suspects itself, and an owner entry that holds on a recorded holder or on its device (`assess` in
    `failover/zone_loop/plan.rs`). Every host of the zone has started, so on a row that carries no blocker of its
    own the blocker shows a shard that came to hold since its batch was verified. Open
    [a lost owner whose standby cannot gather a quorum](RB-blocker.md#a-lost-owner-whose-standby-cannot-gather-a-quorum)
    for `QuorumUnreachable`, [a host that suspects itself](RB-blocker.md#a-host-that-suspects-itself) for
    `SelfSuspect`, [a recorded-holder hold](RB-blocker.md#a-recorded-holder-hold) for `RecordedHolderHold` and
    [RB-hold-device](RB-hold-device.md) for `DeviceFailureHold`. Before a batch step 2 does not stop on the
    first three: the loop can read lost an owner that a later batch starts, with its returned standby short of a
    quorum, and step 4 reads the entries of the hosts a batch starts. `DeviceFailureHold` stops a repetition
    before a later batch, and `RestartHeld` every repetition, by step 2's Deviation.
  - A row whose `blocker` reads `StandbySilent` beside a last report that shows a device-failure hold on the
    shard's active volume, of the named standby, of the row's `host` or, for a row that prints no host, of one of the other hosts step 2's
    Action reads for it: the hold stands behind the blocker, beside a serving owner, and no row
    shows it. Open [RB-hold-device](RB-hold-device.md).
  - An owner entry that does not stand at the record's tenure, or that falls short of a completed recovery and
    `serving`, held, parked or failed: the precondition is not met, whatever its row reads.
    Judge the entry as step 4's Deviation does.
  - An owner entry that reads `serving` at the record's tenure with `entries.withheld` true, or with a label in
    `entries.refusal`, whatever its row reads: the entry has not passed the serving check, and the clearing
    stays pending until a later report reads `entries.withheld` false and `entries.refusal` null, as step 4's
    Deviation keeps a batch pending on such an entry and ends the wait only on a later entry that passes the
    whole serving check. A clearing still pending when `{restart_wait}` has passed since the entry was first
    read leaves the return stopped there: read `holds.operator` in the current document then, and the record
    names it as read, with the entry and the two fields as each report read them.
  - An owner entry whose report does not advance, as step 4's Expected invariant reads a report: the entry has
    not passed the serving check, whatever it reads, and the hold does not clear on it. Apply any immediate deviation of this repetition first. Where the one further read that invariant asks
    still shows no advance, take the escalation that step 4's Deviation names for a host that does not report,
    whichever batch started it, with no wait for `{restart_wait}`. Read `holds.operator` in the current document
    then, and record it as read, with each readable report's `writer.boot` and `sequence`; note any failed read.
  - A named standby whose host part reads `detector.self_suspect_us` above 0: the standby suspects itself,
    whatever its shard's row reads. Open [a host that suspects itself](RB-blocker.md#a-host-that-suspects-itself)
    for that host. A named standby whose host part reads the field null, or that has no report issued after the
    last batch is verified, leaves the read open: read a later report, and escalate a host that stays so to
    `{escalation_owner}` with its last report. A named standby whose instance has ended gives no such report again,
    no batch brings it back, and under the hold the loop names no other standby in its place, since a new standby
    takes a new attach (HOLDS in `failover/zone_loop/plan.rs`): waiting ends nothing. Read the instance as step 2
    reads an owner's, by the id that the directory row of the host names. Where it reads `terminated`, record the
    host, that read, the rows of the shards whose record names it and its last report, and escalate to
    `{escalation_owner}`. Both persons of this step clear the hold with that host part unread only on the decision of
    `{escalation_owner}`, on record, with every other part of the precondition met on the same repetition: the
    clearing is what lets the loop reserve and attach the standby's successor. An instance that reads `stopped` or
    `stopping` can start again and is no such host, and a read that fails or leaves the instance out shows no end.
- **Target proof:** as [RB-zone-hold](RB-zone-hold.md). Beside named rows, `{oncall}` tells `{approver}` ahead of the
  clear how many replacements it sets free at once, by the count of
  [RB-zone-hold](RB-zone-hold.md#a-replacing-row-that-waits-for-the-hold-alone), and both record it with the rows.
  Beside named rows the clears go one zone at a time, as step 1 of that runbook asks.
- **Action:** clear the operator hold with [RB-zone-hold](RB-zone-hold.md), where the hold that this step
  reads under the directory lock is this run's own: this run is the run that set it, as step 1 of RB-zone-hold
  finds that run. Under the directory lock of that runbook's edit and ahead of the write, record again the hold's
  value as read, the reason recorded for it, and whether this run changes it. Where a stop of the check in step
  2 of RB-zone-hold ends this step's pass under the lock before the hold is read, write nothing, record no
  completion, release the lock, run step 1 again as that stop orders and then repeat this step's full
  precondition once a fresh admitted sample reads true without calling for another read under the lock.
  Where an end of this run is in doubt, the search for it that stands below comes directly behind this read of the
  hold and ahead of either branch. If the hold reads false under the lock, take the false branch below.
  If it reads true, before clearing the hold or recording completion, the two persons compare the `version`
  now read under the
  lock with the `version` this run read with the hold under the lock before any write on its latest pass through
  step 1, each together with the reconciler unit's `InvocationID` that the target proof's readings print beside
  it, which this run records with the `version` on every pass that reaches the read of the hold; an
  `InvocationID` that was not read or not recorded counts as one that differs, and so does a latest pass whose
  record says that it took no pair; where they differ, or where they
  are equal and the check in step 2 of RB-zone-hold lacks either reading (under the limits stated there; the
  first reply and the pass's document are those of that pass, and a fresh admitted sample at that `version`
  reading `holds.operator` true in the place of the review's and then the second reply are read under this lock,
  behind the last reading of this step's target proof and behind this step's read of the hold; a sample under
  this lock that reads `directory_version` null or not equal to that `version` digit for digit does not stand in
  the place of the review's, and the check then lacks the reading of the documents), write nothing, record no
  completion, release the lock and, where the sample under this lock cannot be read fresh or reads
  `directory_version` null, follow first the pause or the directory refusal route of step 1's Action; then run
  step 1 again, then repeat this step's full precondition once a fresh admitted sample reads true without
  calling for another read under the lock.
  An inherited hold stays set at
  the return's completion, whether step 1 recorded it as set before this run or another run set it since: this
  step clears it only where its
  original reason is accounted for, as step 1 of RB-zone-hold states, and the two persons of this step agree
  to clear it; a hold whose setting run cannot be found has no reason accounted for.
  Ahead of any clear, of this run's own hold or of an inherited one, and under that lock, the two persons of
  this step read the Evidence of every other run that recorded this hold as relied on, as step 1 of RB-zone-hold
  states, using the search in `{evidence_store}` and the starting `version` it names: this step leaves the hold
  set while one of those runs has recorded neither completion nor rollback,
  nor its abandonment. The hold also stays set if the read fails or cannot rule out such a run. That read takes
  in the read that step 1 of RB-zone-hold asks ahead of any clear for the claims of other executions of this
  runbook, by that step's search over every `version` of the zone and whichever run set the hold: while it finds
  one that has recorded neither completion nor rollback, nor its abandonment, or cannot be completed, this step
  leaves the hold set and writes no flag, and a read that finds none decides neither that this step clears the
  hold nor that the return is complete. Where this step clears the hold, it records the return's completion ahead of
  the write of `false`, as stated below. Behind that clear the two persons make the look that step 1 of RB-zone-hold
  orders behind an edit that writes `false`, and the clear stands only where that look is passed. Where it fails,
  they set the hold again as that step orders, release the lock and stop. That set is no hold left set: behind the
  clear the loop may have run with no hold. The completion stays on record and does not serve the hold so set, as
  that step states. The return goes on only by the way back through step 1, whose pass names this completion in the
  record of going on that step 1 of RB-zone-hold asks of it, and then, on a fresh admitted sample that reads the
  hold true and calls for no further read under the lock, by step 2 and this step's full precondition, which judge
  the rows, the records and the live attach entries anew; ahead of its next clear it records a later completion.
  At completion, under this run's own hold as under an inherited one,
  record the return's completion as this run's end, as step 1 of RB-zone-hold records it, with this execution's
  name, the `zone` and the `version` of the hold read under the lock, and read it back, both ahead of the release of
  this holding of the lock. Where this step clears the hold, that record is made and read back behind the compare,
  the check and the reads of the other runs' Evidence above, and ahead of the write of `false`. It ends this run's
  claim and is no proof that the clear held. What shows the clear is a document that counts and reads `admitted`,
  the clear's `directory_version` and `holds.operator` false; that document is no sample of this step, so it sends
  the run back to no step. Where the edit ends otherwise, refused, unread or at its deadline, or the unit does not
  run, follow the Deviation of step 1 of RB-zone-hold, tell `{escalation_owner}` that the return's end is on record
  and its clear is not shown, and count the hold as set until a document that counts reads it false. Where the two
  persons stop behind the read-back and ahead of the write of `false`, the return has ended and the hold stands:
  release the lock and tell `{escalation_owner}` so. A run of RB-zone-hold then clears that hold by that runbook's
  Action, and names this completion where the return is the hold's reason. Where `{evidence_store}` answers that
  write with an error or not at all within `{evidence_store_wait}`, or the read-back fails, the end is in doubt: it
  counts neither as recorded nor as absent, and this run writes no `false` and no second completion, leaves the flag
  as read, releases the lock and stops. While an end of this run is in doubt, each later pass of it, at step 1 or at
  this step, makes one search directly behind its read of the hold under the lock, ahead of either branch on the
  hold's value and ahead of any claim, any record of going on, any write of the flag and any completion: by this
  execution's name and the `zone`, at any `version`, for the completion that it submitted. The search counts as
  completed only where it ran to its end and the two properties below are given and stated, also where it returned a
  match on its way. Where a completed search returns it, the return has ended: leave the flag as read, write none of
  these, release the lock, and record the completion found and the time of the search; where that hold is still this
  run's own, tell `{escalation_owner}` as for a stop ahead of the write of `false`; work taken up again is a new
  run. Where a completed search returns none, the doubt has ended and the stop has not: a pass at step 1 goes on
  there as a stopped run does, with the read for an abandonment that it owes, and a pass at this step releases the
  lock, takes the way back through step 1 and then repeats step 2 and this step's full precondition. For this search
  the store must give, and the operator file must state by name for a completion, the two properties that step 1 of
  RB-zone-hold asks for a claim: each completion recorded under the lock is returned to every later holder of the
  lock, and one whose outcome is not known at the release either is returned by every later search or never commits.
  Where the file does not state them or the search is not completed, the end stays in doubt: leave the flag as read,
  release the lock, stay stopped, and take that step's stop and question for a search that cannot be completed.
  Where this step does not clear the hold, it writes no flag. It records a completion then in one case alone: it
  read the hold true under the lock, the compare and the check above passed, and it leaves the hold set as an
  inherited hold. Where it leaves this run's own hold set so, it records no completion and the return as open, as
  stated below. A stop ahead of that record and a flag that reads false record none either, and behind a failed look
  no second one is recorded in that holding.
  Where this step's operations in `{evidence_store}` under the lock take in
  sum longer than `{evidence_store_wait}` as step 1 of RB-zone-hold counts them, follow the stop in that step:
  leave the hold unchanged, release the lock and stop. For the read that the Rollback of step 1 of RB-zone-hold
  asks ahead of a restore that writes `false`, where this step's Rollback brings that read about, the order of
  the Rollback that asks it holds in the place of this stop, and for that read alone: this stop stands as it
  reads for every other operation of this step but the look behind a clear, which has a time of its own: where that
  ends with the look open, the look has failed, and the order of step 1 of RB-zone-hold for a failed look holds. A
  completion whose write or read-back is open at this stop is an end in doubt.
  Where the hold reads true under the lock and this step leaves it set as an inherited hold, the return is complete
  with the hold recorded as inherited, once its completion is recorded and read back. A hold that a failed look set
  again is not one left set, and the return is then not complete.
  Where this step leaves this run's own hold set, since another run's claim on
  it stands or the read of those claims failed or ruled none out, two ends are told apart: the hosts are returned,
  and the hold is not released. Record the first as reached and the return as open, name who holds it and the time
  of the next read of those claims, and take this step again at that read. The return is complete only when its
  completion was read back before this step's guarded clear was written, the look behind that write passed, and a
  later admitted document reads the clear's `directory_version` and `holds.operator` false. Nobody takes the
  completion alone for the clear, and nobody clears past a claim.
  Where it reads false, record that the
  flag was already clear and that this step made no change. Stop here; the record claims no
  hold over the reads made before the lock. Release the lock and run step 1 again.
  Once the admitted document reads `holds.operator` true and that sample does not send the run back to step 1
  under the lock, repeat this step's full precondition.
  Judge any changed rows, records and live
  attach entries on the new reads: setting the hold does not cancel work admitted in the gap. Where that work
  leaves the preflight unresolved, stay stopped. Return to this Action on a fresh preflight that passes.
- **Expected invariant:** the loop resumes enrollment for shards that lost a standby, and for shards whose row
  carries the blocker `StandbySilent`. Behind a clear, in a build whose gate is open, each named row's replacement
  goes on, the count told at once and the others as units come free: watch each by [RB-correlated-hold step
  A1](RB-correlated-hold.md#step-a1-watch-the-replacement), or on single reach by its [step
  L1](RB-correlated-hold.md#step-l1-watch-the-replacement-on-a-listed-disk). The return is complete without them.
  Behind a failed look the loop can have started enrollments and replacements between the clear and the set: judge
  them by the new reads of the way back, and read the hold as set again only once a document shows that set
  admitted.
  Under an inherited hold left set, or under this run's own hold left set, beside which the return stays open,
  `holds.operator` keeps reading true
  and the loop goes on withholding what that hold withholds
  ([RB-zone-hold](RB-zone-hold.md#step-2-watch-what-waits)).
- **Timeout:** one tick.
- **Deviation:** as that runbook. Where the hold stays set, by an inherited hold or another run's claim, each named
  row keeps waiting: escalate to `{escalation_owner}` with the rows, their receipts and the reason of the hold. In a
  build whose gate is closed the count is 0 and the rows stand behind the clear: escalate them the same way.
- **Retry or reconcile:** no retry of the write; behind the pass that step 1's Action asks at every way back,
  repeat this step's full precondition and return to its Action where this step states it.
- **Rollback or roll-forward:** set the hold again, where this step cleared it and the flag read under the
  lock is still that clear, as the Rollback of step 1 of RB-zone-hold reads a run's own change. A false value
  alone does not establish that it is still this step's clear. Where this step
  wrote nothing, or another run changed the flag since, there is nothing to return: make no edit of the
  directory file.
- **Evidence:** the version read under the lock and, for each edit that this step made or tried, its version, the
  time of its rename or that its `check` failed and nothing was installed, and, for an edit that was renamed,
  whether the loop admitted it, refused it, could not read it or left its admission unknown,
  and the rows, the count,
  the records, the listing of volumes joined with its status checks, the owner entries the precondition read,
  the host part of each named standby and, for each row whose `blocker` reads `StandbySilent`, the last report of
  the named standby and of the host that row prints, or of each host the precondition read for a row that prints none, with `writer.boot`
  and `sequence` from every such report read,
  including an owner's report missing its entry; and the three things the Action records. Where this step clears
  an inherited hold, also what showed that its reason's event had ended, as step 1 of RB-zone-hold records it.
  For the Action's compare, keep beside each `version` compared the reconciler unit's `InvocationID` that the
  target proof's readings print beside it: the one recorded with the `version` on this run's latest pass through
  step 1, and the one read with the `version` under this step's lock. Where that compare goes on to the check,
  keep the sample's document read under this step's lock (`directory_version`, `tick` and `run.invocation`), the
  reconciler unit's state and `InvocationID` from the second reply behind that sample, and whether both readings
  held together.
  For each named row, keep the row, its shard record and its receipt as last read ahead of the clear, the count told
  with the bound and the units it was taken from, and the row of the first document behind the clear.
  Under this run's own hold as under an inherited one, at completion record the return's completion as this
  run's end in its step 1 Evidence, as step 1 of RB-zone-hold records it.
