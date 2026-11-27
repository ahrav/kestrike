# RB-blocker: a shard whose recovery is blocked

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 1 |
| Status | DRAFT |
| Outcome | The operator knows which check holds the shard, the hold ends by the event the code names for it, or the procedure ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, with the volume retained. |
| Applies to / excludes | A restart or takeover that refused and holds or parks, a shard the reconciler reads blocked, a stopped takeover, a held owner on a live host and an owner that stalls while its health bit reads true. Excludes a device hold or an impaired volume ([RB-hold-device](RB-hold-device.md)), a retirement request ([RB-retirement](RB-retirement.md)) and a write of unknown outcome ([RB-unknown-write](RB-unknown-write.md)). |
| Entry conditions | One of the entry points below. |
| Global abort | A step would release a hold, retire a volume or create one: those are steps of [RB-correlated-hold](RB-correlated-hold.md) and [RB-retirement](RB-retirement.md), under their approvals. |
| Required access | `{report_viewer}`; read access to `{state_dir}` on `{reconciler_host}`; `{store_read_role}` for the records of `{store_table}`; `{ec2_read_role}` for the volume reads of step 1's deviation. |
| Decision authority | `{oncall}` for the read-only steps; `{oncall}` and `{approver}` for the stop of an owner process. |
| Highest effect and overlays | IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED among the classified steps (the stop of a stalled owner, step T2, moves every shard its host owns that names a standby on another host, and no step returns a committed takeover); the effects of steps U2 and X2 read `TBD - BLOCKS EXECUTION` |
| Execution ownership | `{oncall}` executes; `{approver}` observes the stop step. |
| Verification | Read on the owner entry of step 2, since a parked owner's shard row can read `Protected` with no blocker. A path that recovers: the entry no longer reads the refusal or withdrawal step 2 read, and the entry of the owner the shard record names reads `serving` on a later host report; for a stall, `entries.served` also rises over `{stall_window}`. A path that ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, in a step or in a section's text: the entry still reads the check or withdrawal step 2 read, or the stalled counters of step T1, the shard record and the volume record read as before, and the escalation is acknowledged. |
| Escalation | `{escalation_owner}` |
| Entry points | `shard-blocked` and `recovery-stuck` (ticket, this slug); `hold-no-holder` (page, `RB-hold-no-holder`); `hold-store` (page, `RB-hold-store`); `suffix-only` (page, `RB-suffix-only`); the blocker `RecordedHolderHold` in `status.json`. No alarm row opens the stall section (steps T1 and T2): a flat `entries.served` on fresh reports shows it, and an alarm row or a monitor for it, with its window, is a condition of activation ([RB-activation step 5](RB-activation.md#step-5-operator-commands-exist-for-the-gated-steps)). |
| Evidence | The host report entries, the `status.json` rows and the shard record read, in `{evidence_store}`. |

The recorded-holder exits below rest on the restart's lineage arm (`failover/restart.rs`, `Check::Lineage`). The
index entries of this file anchor `pub enum Lineage`: `check` refuses the index when the symbol is renamed or
removed, and once a rehearsal records the action digests, a change of `failover/restart.rs` reads them STALE.

An alarm confers no authority: a page here licenses no takeover, no replacement and no hold release.

## What the code does

A restart refusal requests a retirement, holds, or does neither (`fn disposition` in `failover/restart.rs`):

- A **hold** (`next = hold`) retains the volume and issues no record write after it; the host ends the process
  `Exit::Held`, except for `Unheld` and some coverage refusals, which park (`host/recover.rs`). It ends by a rerun
  after the fault cleared, by the named standby's takeover, by the fresh-host attach to the retained volume, or by
  a replacement on control-plane evidence of actual volume loss (DEVICE-FAILURE-HOLD). While a restart holds and
  the shard record names a standby on another host, the host's health bit reads false, so the standby's detector
  reads a declared failure and can take the shard over once (HOST-HEALTH in `host/agent.rs`).
- A **park** (`Exit::Retire`, `Exit::Refused`, `Exit::Retired`) keeps the process running with no device,
  rereading its role; it leaves when its role changes, when a role read fails on a withdrawn store client
  (`Rerun::Records`) or on a stop request (`host/exit.rs`). A parked process does not set the health bit false.
- A **stop** (`next = stop`) carries no recovery hint: `Records`, `Deposed`, `Fresh`, `SuffixOnly` and the
  host-local refusals but `Retained`.

A takeover refusal never reads `next = hold`: after its compare-and-swap it reruns as a restart
(`next = restart`), and before it (`takeover::Next::Stop`) it records no recovery status.

### Step 1: Find the blocked shard

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the shard number from the alarm's series, or the `status.json` row.
- **Action:** read the shard's row in `status.json` ([reading the reconciler status](README.md#reading-the-reconciler-status)):
  `state`, `blocker`, `target`. The class `blocked` that `shard-blocked` counts holds the states
  `RetirementRequested`, `VolumeImpaired` and `LossUnconfirmed`, and, at `E > 0` while the owner's report is fresh,
  an owner entry that reads held, parked, hold `held` or metadata unloadable (`ShardState::class` in
  `zone_loop/status.rs`, `entry_class` in `report/status/build.rs`). A record at `E = 0` reads class `fresh`, so a
  fresh acquisition that parked is shown by its report entry alone.
- **Expected invariant:** one state and at most one blocker per shard (ONE-STATE).
- **Timeout:** none.
- **Deviation:** state `RetirementRequested`: open [RB-retirement](RB-retirement.md). State `VolumeImpaired`:
  open [RB-hold-device](RB-hold-device.md#an-impaired-volume). State `ReplacementHeld`: open
  [RB-correlated-hold](RB-correlated-hold.md). State `LossUnconfirmed`: a host or volume the need depends on reads
  unknown, in conflict or lost with its loss unconfirmed; read the volume's state and status as
  [RB-correlated-hold](RB-correlated-hold.md) step 1 does, read-only, and do not assume the loss will be confirmed.
  The next document still reads `LossUnconfirmed` after those reads: no step of this procedure confirms or
  refutes a loss; escalate to `{escalation_owner}` with the row and the volume's state and status, and stop.
- **Retry or reconcile:** read again on the next tick; states are recomputed every tick.
- **Rollback or roll-forward:** none.
- **Evidence:** the row and the document's `tick` and `observed_at_us`.

### Step 2: Read the owner's recovery fields

- **Effect:** READ-ONLY
- **Precondition:** step 1 named the shard.
- **Target proof:** the owner host and active volume the shard record names
  ([reading a store record](README.md#reading-a-store-record)); `target` in `status.json` is the census slot's,
  `null` without a slot.
- **Action:** read that host's entry for the shard: `entries.recovery.kind`, `.outcome`, `.check`, `.store`,
  `.next`, `.attempts`, `.age_us`, and `entries.phase`, `entries.ended`, `entries.hold`
  ([reading a host report](README.md#reading-a-host-report)).
- **Expected invariant:** `entries.recovery.check` names one check of `restart::Check`, `takeover::Check` or
  `fresh::Check`, or is absent in two cases. While `entries.recovery.outcome` reads `running`: a check describes
  a refused attempt, and the entry `recovery-stuck` fires on is still running; step 3's last row routes it by its
  outcome. For an entry that reads blocked with no recovery attempt (`entry_class` in
  `report/status/build.rs`): a tenure that withdrew while serving and holds, with `entries.hold` `held`,
  `entries.flip` false and `entries.withdrawal` `unheld`, `recorded-holder` or `unverified`, or a warm load that
  ended `entries.metadata` `unloadable`; step 3's first rows route these by that label.
- **Timeout:** none.
- **Deviation:** no report entry exists for the owner: the host is silent. Read the telemetry route's rows
  (`shard-silent`, `host-silent`) and its guide `RB-route-telemetry`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the entry's fields and sequence.

### Step 3: Open the section of the check

- **Effect:** READ-ONLY
- **Precondition:** step 2's fields.
- **Target proof:** the check label.
- **Action:** go to the section the check names. Read the rows in order and take the first that matches:

  | `entries.recovery.check` | `next` | Section |
  | --- | --- | --- |
  | none, with `entries.withdrawal` `unheld` and `entries.flip` false | | [Nobody holds](#a-restart-that-finds-nobody-holding) |
  | none, with `entries.withdrawal` `recorded-holder` | | [Recorded holder](#a-recorded-holder-hold) |
  | none, with `entries.withdrawal` `unverified` | | The ownership guide `RB-route-ownership`, row `withdrawn-unverified`: a lapsed registrant deferral withdrew the tenure with no flip request. |
  | none, with `entries.metadata` `unloadable` | | The recovery guide `RB-route-recovery`, row `load-refused`: escalate to `{escalation_owner}` with `entries.load_refusal`. |
  | `unheld` | `hold` | [Nobody holds](#a-restart-that-finds-nobody-holding) |
  | any, with `entries.recovery.store` set and not `unknown` | `hold` | [Store error](#a-restart-held-on-a-store-error) |
  | any, with `entries.recovery.store` `unknown` | any | [RB-unknown-write](RB-unknown-write.md) |
  | `suffix-only` | `stop` | [Suffix-only record](#a-suffix-only-record) |
  | `recorded-holder`, kind `restart` | `hold` | [Recorded holder](#a-recorded-holder-hold) |
  | `recorded-holder`, kind `lineage` | `hold` | [RB-hold-device](RB-hold-device.md#the-lineage-arm-refused) |
  | `driver`, `ready`, `host-id`, `first-report`, `not-holding`, `preempt`, `second-report`, `not-sole`, `unobserved` | `hold` | [RB-hold-device](RB-hold-device.md#a-device-hold) |
  | any | `flip` | [RB-retirement](RB-retirement.md) |
  | any, with kind `takeover` | `restart` | A takeover that leaves this host only the same-host restart; the next incarnation reads its role from the record. Return to step 2 on the next report. |
  | any, with kind `fresh` | `stop` or `restart` | [Fresh acquisition](#a-fresh-acquisition-that-refused-with-no-retirement-request) |
  | `records`, `fresh`, `local` | `stop` | [Record read failed](#a-record-read-failed-or-a-host-local-refusal) |
  | `deposed` | `stop` | Nothing to do: a later tenure exists. |
  | `coverage` | `hold` | [Coverage fencing](#a-coverage-fencing-refusal) |
  | outcome `running` with `recovery-stuck` | | [Stuck attempt](#a-recovery-attempt-that-runs-too-long) |

- **Expected invariant:** the table names one section.
- **Timeout:** none.
- **Deviation:** a check not in the table: escalate to `{escalation_owner}` with the report entry.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the section chosen.

## A restart that finds nobody holding

Alarm `hold-no-holder` (slug `RB-hold-no-holder`). NO-HOLDER-HOLD: Report #1 showed nobody holding the
reservation beside recorded registrants. The restart issues no Register or Acquire, so every rerun refuses again,
and a designated host's takeover refuses `Holder(Unresolved)`. The host exit parks the process
(`Exit::Refused`, `host/recover.rs`), so the health bit stays true and no standby takes the shard over on host
probes. The volume stays active and retained, and the shard stays unavailable until an operator acts or the
volume is lost (`failover/restart.rs`, `Check::Unheld`).

### Step U1: Confirm the reservation state

- **Effect:** READ-ONLY
- **Precondition:** `entries.recovery.check` reads `unheld` (a parked restart), or the owner entry reads
  `entries.withdrawal` `unheld` with `entries.flip` false (a tenure that withdrew while serving: it stays withdrawn
  and polling with no exit, so no recovery check is set and `hold-no-holder` does not fire).
- **Target proof:** the volume of the alarm's series is the shard record's active volume (step 2 of
  [RB-unknown-write](RB-unknown-write.md#step-2-read-the-shard-record) shows how to read the record).
- **Action:** read `entries.registrants` and `entries.own_records` of the entry; read the reservation's
  registrants on the device: `TBD - BLOCKS EXECUTION` (no production command reads a device's reservation).
- **Expected invariant:** no holder, every registrant a recorded pair of the volume record.
- **Timeout:** none.
- **Deviation:** a holder appears on a later report: the next rerun judges it again; return to step 2. For the
  withdrawn tenure: `entries.flip` turns true or `retirement-requested` pages: open [RB-retirement](RB-retirement.md);
  a later tenure appears in the shard record: record it and stop.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the report fields.

### Step U2: Operator exit of an unheld reservation

- **Effect:** `TBD - BLOCKS EXECUTION`
- **Precondition:** step U1 holds on two reports in a row.
- **Target proof:** the shard record names this host owner of this active volume.
- **Action:** `TBD - BLOCKS EXECUTION`. No code ends this hold and no owner ruling names the operator's exit
  (O-13 of #255). A replacement needs control-plane evidence of volume loss and runs only under
  [RB-correlated-hold](RB-correlated-hold.md) rules.
- **Expected invariant:** the volume stays retained.
- **Timeout:** none.
- **Deviation:** stop; escalate to `{escalation_owner}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the escalation record.

## A restart held on a store error

Alarm `hold-store` (slug `RB-hold-store`): the restart refused at a check that carries a store error other than
`unknown` and holds (`Check::Bump`, the lineage arm's `Reread` or `Confirm` of a failed read, or a coverage fence
that failed on a store error). The hold retains the volume. It ends at the rerun after the store answers again;
the rerun bumps from the same `E` when the refusal came before the bump, and from the next `E` after an
acknowledged bump (NoEpochReuse).

### Step S1: Check the store

- **Effect:** READ-ONLY
- **Precondition:** `entries.recovery.store` names a class other than `unknown`.
- **Target proof:** the class and the shard.
- **Action:** read the class (`StoreError` in `storage/store/client.rs`):
  - `unavailable` (a read returned no value): follow [RB-store-degraded](RB-store-degraded.md) from its step 1.
  - `refused` (a write did not commit): the label covers a condition that did not hold, a rejected request and a
    denied principal (`Refusal` in `storage/store/contract.rs`), and the report does not say which. A lost
    exact-version race needs no outage: the next rerun reads the record again, and its bump settles it. A hold
    that recurs with `refused` on the rerun, while the shard record's `ver` stands still between two reads
    ([reading a store record](README.md#reading-a-store-record)), is a rejected or denied write: check the table
    as [RB-store-degraded](RB-store-degraded.md) step 1 does, and the writer principal's permission; the read of
    that principal's denied calls is `TBD - BLOCKS EXECUTION`. Escalate to `{escalation_store}` with the record
    and the class.
  - `regression`, `namespace`, `log` and `withdrawn`: the host's store client withdrew; read the host's
    `entries.watermark` and the store route's rows (`store-regression`, `store-instance-change`).
  - `absent` (no record under the key), `codec` (the bytes do not decode), `stale` (the record moved off the
    read), `successor` (the value to write breaks a record rule; no request was made), `flip` (the read value admits
    no flip; no request was made) and `attempts-exhausted` (`E` at `ATTEMPTS_MAX`, or a planned transfer at
    `ATTEMPTS_MAX - 1`): read the shard record
    ([reading a store record](README.md#reading-a-store-record)) and escalate to `{escalation_store}` with it.
- **Expected invariant:** no write by the operator.
- **Timeout:** `{store_wait}`.
- **Deviation:** the store answers and the hold recurs on every rerun: escalate to `{escalation_store}`.
- **Retry or reconcile:** the supervisor reruns the process; nothing for the operator.
- **Rollback or roll-forward:** none.
- **Evidence:** the store class, the store route's rows.

## A suffix-only record

Alarm `suffix-only` (slug `RB-suffix-only`). The shard record names suffixes and no checkpoint. The restart
refuses before any write with no flip and no recovery hint; every restart and takeover of the record refuses the
same way, and the shard stays unavailable until an operator rewrites the record or its volume is replaced
(`Check::SuffixOnly`, `failover/restart.rs`).

### Step X1: Confirm the record

- **Effect:** READ-ONLY
- **Precondition:** `entries.recovery.check` reads `suffix-only`.
- **Target proof:** the shard record of the alarm's shard.
- **Action:** read the shard record ([reading a store record](README.md#reading-a-store-record)) and confirm it
  names suffixes and no checkpoint.
- **Expected invariant:** the volume stays active and retained.
- **Timeout:** none.
- **Deviation:** the record names a checkpoint: the refusal came from an earlier read; return to step 2.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the decoded record.

### Step X2: Exit of a suffix-only record

- **Effect:** `TBD - BLOCKS EXECUTION`
- **Precondition:** step X1.
- **Target proof:** step X1's record version.
- **Action:** `TBD - BLOCKS EXECUTION`. The exit follows the suffix-damage decision (E-4 of #255); no command
  rewrites a shard record.
- **Expected invariant:** no rewrite of the record and no replacement without that decision.
- **Timeout:** none.
- **Deviation:** stop; escalate to `{escalation_owner}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the escalation record.

## A recorded-holder hold

A plain restart refused on a recorded holder reads kind `restart`, check `recorded-holder`, next `hold` and fires
no row; the reconciler shows it as the blocker `RecordedHolderHold` on the shard's row (`zone_loop/plan.rs`). The
row that tickets a shard that stays blocked this way is `shard-blocked`.

The code ends it this way (RECORDED-HOLDER-HOLD in `failover/restart.rs`):

- A restart whose shard record names this host owner and whose Report #1 shows another host's recorded pair
  holding takes the lineage arm with no operator step: it bumps `E`, registers its own pair when Report #1 listed
  none, rereads the record, preempts the holder's key and confirms with Report #2. A handoff target, a successor
  whose takeover committed with an unknown reply, and a tenure that withdrew under another host's recorded holder
  take this arm. A Report #1 that lists no record of the own pair and counts `owner.registrant_max` registrants
  refuses the arm before its bump (`Lineage::Full`, REGISTER-ROOM), consumes no `E` and pages
  `hold-recorded-holder` ([RB-hold-device](RB-hold-device.md#a-full-registrant-table)). The hold remains only when a
  step of the arm fails; that pages `hold-recorded-holder` when the
  Register, the preempt or Report #2 failed ([RB-hold-device](RB-hold-device.md#the-lineage-arm-refused)), and
  shows as this blocker when the arm was superseded or an observed Report #2 refused; a failed reread of the
  arm pages `hold-store`. Each refusal of the arm consumed
  one `E`, and the rerun takes the arm again at the next `E`.
- A recorded holder of this host's own earlier attach seen at Report #1 does not take the arm. The hold recurs
  while that holder holds, and ends by the fresh-host attach or by a designated standby's takeover, whose Report
  #1 admits the holder under SUPERSEDED-TENURE-PREEMPT (`failover/takeover.rs`).
- A holder seen at Report #2 of the self preempt ends at the rerun, whose Report #1 takes the lineage arm while the
  record names this host owner.

### Step R1: Observe the hold's recovery

- **Effect:** READ-ONLY
- **Precondition:** blocker `RecordedHolderHold`, or `entries.recovery.check` `recorded-holder` with kind
  `restart`.
- **Target proof:** the shard row and the owner entry.
- **Action:** watch the owner entry's `entries.recovery.attempts` and `entries.recovery.kind` across reports, and
  the shard record's `(g, owner, E)` across reads.
- **Expected invariant:** either `E` rises with each rerun of the lineage arm, or the shard record moves to its
  standby (a takeover) or to a fresh host.
- **Timeout:** `{recovery_wait}`; `shard-blocked` tickets after three reports of class `blocked`.
- **Deviation:** no takeover and no fresh attach follows while the hold recurs: the fresh-host attach is a
  reconciler step behind `StandbyGate` (`TBD - BLOCKS EXECUTION` on this tree; see [RB-activation](RB-activation.md)).
  Escalate to `{escalation_owner}`.
- **Retry or reconcile:** none for the operator.
- **Rollback or roll-forward:** none.
- **Evidence:** the report sequence and the record reads.

## A held owner on a live host

While a restart holds (`Exit::Held`), the host agent's health bit reads false for every shard whose record names
this host owner and a standby on another host (HOST-HEALTH in `host/agent.rs`). The standby's detector reads the
declared failure and its arbiter nominates on the ordinary quorum while its counted votes read silent or declared
and fewer than `self_suspect` declarations stand (DECLARED-BRAKE in `failover/detect/host.rs`). The takeover's
compare-and-swap clears the standby's name, so one nomination yields at most one takeover (NAMED-STANDBY in
`failover/takeover.rs`).

### Step H1: Read the hold's cause and the standby's readiness

- **Effect:** READ-ONLY
- **Precondition:** the owner entry reads `entries.phase` held or `entries.ended` `held`.
- **Target proof:** the shard record names a standby on another host, and the host part's `health` reads
  `unhealthy`. With no standby named the bit stays `healthy` and no takeover ends the hold; it ends at a rerun, the
  fresh-host attach or a replacement on control-plane evidence of volume loss.
- **Action:** read the hold's cause in the owner's report (`entries.recovery.check`, `.store`); read the standby
  host's report entry for the shard (its role and phase) and the shard's row in `status.json` (`state`,
  `blocker`, `target`).
- **Expected invariant:** the standby takes the shard over once: the record then names the standby owner at
  `E + 1` with no standby.
- **Timeout:** `{takeover_wait}`.
- **Deviation:** the standby suspects itself (`self-suspect-host`) or at least `self_suspect` peers declare at
  once: the brake holds, and a correlated declaration nominates only with a second observer class; the only
  production observer class is the host agents' (`PROBER_CLASS`, `host/agent.rs`). Escalate to
  `{escalation_owner}`. The record names no standby: the shard waits for a fresh host
  (`need-fresh`, the standby-capacity route).
- **Retry or reconcile:** none for the operator.
- **Rollback or roll-forward:** none.
- **Evidence:** the health bit, the record before and after.

## An owner that stalls while its health bit reads true

A host whose owner keeps publishing fresh statuses while its counters stay flat with work outstanding keeps its
health bit true. Its peers read the stall as a gray failure, which the arbiter nominates only on votes of two
observer classes; host probes are one class, so the detector does not take such an owner over
(`host/agent.rs`, HOST-HEALTH; `failover/arbiter.rs`, `Decline::GrayNeedsSecondClass`).

### Step T1: Confirm the stall

- **Effect:** READ-ONLY
- **Precondition:** the owner's reports stay fresh, `health` reads `healthy`, and its reads do not progress.
- **Target proof:** the owner entry of the shard and its host.
- **Action:** compare `entries.served` across consecutive reports of one boot, and read `entries.phase`
  (`serving`). The heartbeat counters `io`, `completions` and `pending` (`detect::beat::Header`) are not in the
  host report; the tool that shows them: `TBD - BLOCKS EXECUTION`.
- **Expected invariant:** `entries.served` does not rise over `{stall_window}` while clients send reads.
- **Timeout:** `{stall_window}`: `TBD - BLOCKS EXECUTION` until the owner sets it.
- **Deviation:** the counters rise: no stall; stop.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the report entries over the window.

### Step T2: Stop the stalled owner process

- **Effect:** IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step T1 holds; `{approver}`, not the requester, agrees.
- **Target proof:** a shard-record read and host reports, all issued right before the stop, show the host named
  owner of the shard's active volume, the same incarnation (boot) whose counters step T1 watched still stalled,
  and a standby that the record names on another host and whose own entry reads `entries.phase` `standby` on a
  fresh report. The stop addresses that incarnation only: the host's other owner processes keep running, and a
  shard of theirs whose record names no standby keeps its owner. Abort when the stalled shard's record names no
  standby or its standby is not live: the health bit turns false only for a process whose shard record names a
  standby on another host (`healthy` in `host/agent.rs`), so the stop would end the owner and start no takeover,
  and the shard would wait for a fresh host (`need-fresh`). List the other shards that host owns whose records
  name a standby on another host, since the host-wide health bit moves them too. Abort when that list holds more
  than `{stall_stop_max}` shards or a shard whose standby is not live.
- **Action:** stop the owner process: `TBD - BLOCKS EXECUTION` (no owner process or supervisor ships on this
  tree; see [RB-activation](RB-activation.md)). A stop request ends the serving loop `Exit::Stopped` after the
  turn's last status publication (`serve` in `host/serve.rs`; the publication is `host/duties_status.rs`), and the
  teardown publishes nothing, so the process's last status stays `serving`. Once the process gives no status for
  longer than `RESTART_GRACE_US` (60 s) after that status, the health bit reads false (`healthy` in
  `host/agent.rs`) and the standby takes the shard over as in
  [a held owner on a live host](#a-held-owner-on-a-live-host). That needs the supervisor held for the grace: a
  supervisor that runs the next incarnation sooner ends the silence, the bit stays true, and the new incarnation
  runs the same-host restart. The command names which of the two it does.
- **Expected invariant:** one of two outcomes, and the volume stays: with the supervisor held past the grace, at
  most one takeover per nomination; with a rerun inside the grace, the owner's same-host restart, read on its
  entry (`entries.recovery.outcome` `completed`, then `entries.served` rising).
- **Timeout:** `RESTART_GRACE_US` plus `{takeover_wait}`.
- **Deviation:** no takeover after the grace with the supervisor held: follow step H1's deviation. The rerun
  incarnation stalls again: return to step T1.
- **Retry or reconcile:** do not repeat the stop on another host.
- **Rollback or roll-forward:** none. A committed takeover names the standby owner at `E + 1` with no standby
  (`taken_over` in `failover/flip.rs`), and restarting the stopped process returns none of it. Roll forward: the
  host's next incarnation reads its role from the records; a host the record no longer names owner takes no tenure.
- **Evidence:** the approver, the list of affected shards, the record before and after.

## A record read failed or a host-local refusal

`Check::Records`, `Check::Fresh` and an unreadable host-local record end the process `Rerun::Records`; the other
host-local refusals (`Local::Absent`, `Invalid`, `Binding`, `Unenrolled`, `Altered`, `Ended`) park it. None asks
for a retirement or holds (HOST-LOSS-KEEPS-VOLUME). A store outage is the usual cause of the first group: follow
[RB-store-degraded](RB-store-degraded.md). `Local::Ended` on a planned transfer's target is the transfer to an
ended target: the named owner parks and a third host recovers the shard through a fresh attach (`need-fresh`
and `owner-attach-ended`, read in the recovery and standby-capacity guides). Repairing a host-local record:
`TBD - BLOCKS EXECUTION`; escalate to `{escalation_owner}` with the entry.

## A fresh acquisition that refused with no retirement request

A fresh first acquisition never holds. One that refuses with no flip request ends in one of four ways
(`fresh_exit` in `host/recover.rs`):

- `deposed` and `superseded` end the process `Deposed`: a later tenure exists, and there is nothing to do.
- `records` and `restart` end it `Rerun::Records`. A store outage is the usual cause of `records`: follow
  [RB-store-degraded](RB-store-degraded.md).
- A coverage refusal (`fence`, `fencing`, `unresolved-page`) follows the classes of
  [a coverage fencing refusal](#a-coverage-fencing-refusal): it parks for the classes that section lists, ends
  `Deposed` on a newer fence of an activated session, and ends `Rerun::Unactivated` otherwise.
- Every other check ends the incarnation `Rerun::Unactivated`, and the next incarnation reads its role at the
  record's current `E`. A `retention` refusal takes the exit of the check it wraps.

Return to step 2 on the next report. A refusal that recurs at the same check on every rerun: escalate to
`{escalation_owner}` with the entries.

## A coverage fencing refusal

`Check::Coverage` holds. A malformed page, or a page below the encoded empty page, is shard-record state every
replacement volume reads unchanged; the shard stays unavailable until an operator rewrites the page or the record
(`failover/restart.rs`). The host exit parks a refusal of class `Malformed`, `Store(Codec|Absent)`,
`Fencing(PageCap)` or a newer fence of a session not activated, and ends `Deposed` on a newer fence of an activated
session (`host/recover.rs`). Rewriting a page: `TBD - BLOCKS EXECUTION`; escalate to `{escalation_owner}` with
the entry and the page. A coverage refusal that
carries a store error pages `hold-store`: see [the store hold](#a-restart-held-on-a-store-error).

## A recovery attempt that runs too long

`recovery-stuck` fires when a recovery attempt has run for more than 900 s (an assumed number, ticket severity).
Read `entries.recovery.kind` and `entries.recovery.attempts`. Device steps have deadlines, and a step that ends
without success refuses and holds, whatever deadline ended it; no deadline decides safety ("No timing carries
safety", `failover/restart.rs`). Escalate to `{escalation_owner}` with the entry.

## A stopped takeover

`takeover::Next::Stop` ends an attempt that committed nothing and issued no device command; the host returns to
its standby wait and records no recovery status (`host/recover.rs`). No row fires. The detector nominates the
standby again while the owner stays failed. No decision names an operator exit for a stopped takeover: any
operator step reads `TBD - BLOCKS EXECUTION`; escalate to `{escalation_owner}` when the stops repeat.
