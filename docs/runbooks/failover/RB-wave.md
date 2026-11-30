# RB-wave: deploy wave start, halt, hold and resume

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 9 |
| Status | DRAFT |
| Outcome | The wave restarts its zone and color's hosts that own a shard in place under the deploy gate and reads `Done`, or it stands halted or held with no further admission and every admitted action released only on its evidence. |
| Applies to / excludes | One wave: the shards whose owners are hosts of one zone and one deployment color. Excludes a rollback ([RB-rollback](RB-rollback.md)) and a stop now ([RB-emergency-stop](RB-emergency-stop.md)). |
| Entry conditions | A release with a format set for the target and every reported digest, an authorization from the controller, the zone's deploy phase open, and no emergency stop of the zone waiting at its accounts ([RB-emergency-stop](RB-emergency-stop.md) step 4). |
| Global abort | A safety alarm pages in the zone (a page of the ownership, recovery, store or device routes), or a step would start a second wave in the zone. |
| Required access | `{state_dir}`; `{report_viewer}`; `{ec2_read_role}` and `{store_read_role}` (step 7's proofs). The controller's command path and its authentication, and the read of each command's decision and of the gate's unreleased actions with their targets (the controller's action log), which the lost-reply rule and step 7 need: `TBD - BLOCKS EXECUTION` (O-12). |
| Decision authority | `{oncall}` starts; `{oncall}` requests and `{approver}` approves a resume and an abandon. |
| Highest effect and overlays | IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED (step 7, an abandon); the other mutating steps REVERSIBLE, HIGH-BLAST-RADIUS, and TWO-PERSON-REQUIRED for a resume, alone (step 6) or in a batch of step 2 |
| Execution ownership | `{oncall}` executes through the controller; `{approver}` observes a resume and an abandon. |
| Verification | `gate.state` reads `done`, and every restarted host reports the target digest and serves. A host of the color that owns no shard is outside the wave: read its digest apart. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned release; `wave-halted` (page) through the deploy guide `RB-route-deploy`. |
| Evidence | The `gate` field of each tick, the commands sent, the authorization, in `{evidence_store}`. |

## What the code does

The deploy gate of each zone's loop admits restarts and handoffs one tick at a time (`failover/rollout/gate.rs`):

- CAPS: admissions keep the hosts in flight and the transfers in flight within the bounds; APART: no admission puts
  a shard's owner and its standby in flight together.
- POSITIVE-RELEASE: an action leaves flight only on its verified evidence or an `Abandon`; elapsed time frees
  nothing. The slot stays held until then.
- Grading (`failover/rollout/grade.rs`): a restart refusal or an unhealthy result halts (`restart-refused`,
  `withdrawal`, `load-damage`, `takeover`); a missing or stale report grades `Inconclusive`, a wait that clears
  when the report arrives; an action unverified past the progress bound halts as `progress-unverified`.
- The gate watches each unreleased action, and each restart of the installed release from its basic evidence to
  its full evidence while the shard's record names its host owner at the restart's generation (`Gate::watched`).
  A fault of a watched action halts the gate: an unhealthy grade, or a retirement request, a recorded-holder hold
  or a device-failure hold on its shard (`restart-refused`). Basic evidence frees the restart's slot; the halt
  rule, the canary and the color still wait for its full evidence.
- Basic evidence counts while the shard's record reads the restart's generation; full evidence counts at every
  generation (`Gate::verified`). When the shard flips to a new generation on the same host, the wave proposes it
  again at its new tenure; the flip alone charges the host no slot. A color reads done when every host of the
  color holds full evidence for each shard it owns (`Gate::color_done`). A host of the color that owns no shard
  takes no action and reads done at once, so `done` says nothing of its build: its move to the target digest is
  the controller's own act outside the gate (`TBD - BLOCKS EXECUTION`: O-12 leaves the controller's contract to
  the owner).
- `Held` rechecks its input each tick and clears by itself once the input clears (warm-up `rebuilding`, `store`,
  `control-plane`, `hosts`, `enrolling`). An expired authorization (`authorization`) clears only when the
  controller supplies a current one. `moved` holds while the canary's shard record names another owner or
  another generation than the canary's before its full evidence, until a `Start` of another release id replaces
  the canary's release; and, for a resumed action whose record moved, until an `Abandon` of that action. `Halted`
  latches until `Resume` or a `Rollback` the gate installs (`Gate::start`; a repeat of the installed release under
  its authorization, and a rollback of an earlier color of it, read `Accepted` and keep the halt), and the tick
  latches it again when its cause still stands after the `Resume`. An `Abandon` releases an unreleased action only: it does not end the halt of a restart that
  already read basic evidence, which ends by a `Resume` once the fault has cleared or the restart reads full
  evidence, or once another release id is installed. An action whose owner resumes in place again on its one
  retry halts `resumed-twice`.
- A `Start` or `Rollback` with no format set or an incompatible one is refused before any restart. The refusal is
  the command's own decision (`Decision::Refused(Reason::Digest | Reason::Incompatible)`); it does not appear in
  the published `gate` (`TBD - BLOCKS EXECUTION`: no production surface prints a command's decision).
- A command whose reply is lost: `status.json` shows only `gate.state` and `gate.reason`; the readback of the gate's
  unreleased action ids and of each command's decision is `TBD - BLOCKS EXECUTION` (`Gate::unreleased`, the
  controller's action log). `Abandon` is idempotent by action id and may be sent again. `Resume` carries no identity
  and clears whatever halt is latched when it runs, so it is never resent from `gate.state` and `gate.reason`:
  reconcile the original command with the controller, and if its outcome cannot be established, stop and escalate.
  Send a `Start` or `Rollback` again only once the readback shows it neither applied nor remains queued.

The controller (O-12, assumed): serial per zone, pins the color map, and honors held and halted states. This
runbook relies on each of those; if the controller issues in parallel within a zone, stop the wave rehearsal and
return to the owner.

Wave values (O-3) are named parameters with no number here: `{wave_hosts}` and `{wave_handoffs}` (the caps),
`{wave_window_us}` (the observation window), `{wave_progress_us}` (the progress bound), `{wave_hold_alarm_us}`,
`{wave_retry_us}` and `{wave_spacing_us}` (`rollout::Bounds::new`). Report freshness is the loop's
`fresh_periods` times `report_period_us`. A rehearsal that needs an unset value reads `TBD - BLOCKS EXECUTION`.

### Step 1: Check the zone before the wave

- **Effect:** READ-ONLY
- **Precondition:** a release to deploy.
- **Target proof:** the zone `{zone_name}` and the color.
- **Action:** read `status.json` ([reading the reconciler status](README.md#reading-the-reconciler-status)):
  `holds`, `complete`, `client`, `gate`, and the shard rows; read the release's format set.
- **Expected invariant:** no hold, every source complete, `client` `Admitted`, no shard `ReplacementHeld`,
  `RetirementRequested` or blocked on a host hold, `gate` `idle` or `done`.
- **Timeout:** none.
- **Deviation:** any of these fails: do not start; the gate would hold or halt on it.
- **Retry or reconcile:** read again later.
- **Rollback or roll-forward:** none.
- **Evidence:** the document.

### Step 2: Start the wave

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS; TWO-PERSON-REQUIRED when the batch carries a `Resume`
- **Precondition:** step 1; an authorization the controller minted for this release, zone and color.
- **Target proof:** the release digest and the authorization name the same zone and color.
- **Action:** `TBD - BLOCKS EXECUTION`. The start is `Command::Start { release, authorization }` through
  `ZoneLoop::command`; the reconciler service never opens the deploy phase (`ZoneLoop::open_deploy` needs
  `StandbyGate`).
- **Expected invariant:** `gate.state` moves to `admitting`, then `verifying`; the first admission is the canary.
- **Timeout:** two ticks.
- **Deviation:** the command's decision reads `Refused` with `digest` or `incompatible`: the release is refused
  before any restart; stop. `Refused` with `busy`: an unreleased action is not a restart of this release. It is a
  restart of another release or a handoff, which belongs to no release (`Action::release` in
  `failover/rollout/gate.rs`); release it on its evidence or by step 7, then send again. `halted`: a `Start` is
  refused while a halt is latched; clear it by step 6, or send the `Start` of another release id in the same batch
  of commands as the `Resume`, the `Resume` first and the `Start` after it, and read both decisions: the gate
  takes a batch in order (`Gate::tick`), a `Start` ahead of the `Resume` is refused `halted`, and a `Resume`
  alone latches again in its own tick while the installed release's fault stands. That batch is a resume: it
  clears the latched halt whether its `Start` is accepted or refused, so it is sent only under step 6's
  precondition, target proof and approval (TWO-PERSON-REQUIRED), where a fault of the installed release counts as
  repaired by the `Start`'s other release and every other cause is repaired first. `authorization` (the release's
  color order lacks the wave's color or repeats one, or the release id is bound to another target or descriptor,
  as well as an expired authorization), `rebuilding`, `store` or `order`: correct the named input and send again.
  The state does not move: read the command's decision before a resend.
- **Retry or reconcile:** as the lost-reply rule above; one wave per zone.
- **Rollback or roll-forward:** a rollback wave ([RB-rollback](RB-rollback.md)).
- **Evidence:** the command and the next documents.

### Step 3: Watch the wave

- **Effect:** READ-ONLY
- **Precondition:** step 2.
- **Target proof:** the zone's `gate`.
- **Action:** read `gate` in `status.json` (variant names, such as `Halted` and `ProgressUnverified`) or
  `zones.gate.state` and `zones.gate.reason` in the sealed status (the labels this runbook uses) each tick, and each admitted host's report: `entries.exit.status`,
  `entries.recovery`, the digest it reports.
- **Expected invariant:** each admitted restart is a same-host restart that loads warm; an owner and its standby
  are never in flight together.
- **Timeout:** `{wave_progress_us}` per action.
- **Deviation:** `held`: [step 4](#step-4-a-held-wave). `halted`: [step 5](#step-5-a-halted-wave).
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the documents.

### Step 4: A held wave

- **Effect:** READ-ONLY
- **Precondition:** `gate.state` `held`.
- **Target proof:** `gate.reason`.
- **Action:** read the reason. The zone inputs `store`, `control-plane`, `hosts` (the zone host hold or a
  self-suspecting host) and `enrolling`, `rebuilding` from warm-up or a host with no report, `resumed` (an action
  resumed in place waits `{wave_retry_us}` for its one retry), `standby-in-flight` and `owner-in-flight` (the
  candidate's partner host is in flight), and a candidate's refusal (`no-standby`, `stale`, `headroom`,
  `placement`, `owner-not-serving`, `roll`), clear by themselves once their input clears. `rebuilding` from a gate
  that has not yet taken the controller's action log (after `open_deploy` or a refused rebuild) clears only when
  `ZoneLoop::rebuild_deploy` succeeds; refer it to the controller's owner. None of these calls for `Resume`. For
  the rest: fix the input by its own runbook ([RB-store-degraded](RB-store-degraded.md),
  [RB-control-plane](RB-control-plane.md)). `authorization` clears only when the controller sends a `Start` of the
  release with a current authorization. `moved` clears when another release id replaces the canary's release, or,
  for a resumed action whose record moved, by an `Abandon` of that action (step 7).
- **Expected invariant:** the gate rechecks the input each tick and resumes admissions by itself when a zone input
  clears.
- **Timeout:** `{wave_hold_alarm_us}`.
- **Deviation:** the hold outlasts the bound: escalate.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the reason over time.

### Step 5: A halted wave

- **Effect:** READ-ONLY
- **Precondition:** `gate.state` `halted` (`wave-halted` pages).
- **Target proof:** `gate.reason`.
- **Action:** read the reason: `restart-refused` (open [RB-blocker](RB-blocker.md) for the host; it also names a
  retirement request or a hold on the shard of a restart that read basic evidence and not yet full evidence),
  `withdrawal`, `load-damage`, `takeover`, `replacement-held` ([RB-correlated-hold](RB-correlated-hold.md)),
  `store-regression` (the store guide `RB-route-store`), `digest`, `incompatible`, `progress-unverified`,
  `resumed-twice`.
- **Expected invariant:** a halted gate admits nothing; the actions already in flight stay until their evidence or
  an `Abandon`.
- **Timeout:** none.
- **Deviation:** none.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the reason and the host entries.

### Step 6: Resume

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step 5's cause is repaired, so the halt does not latch again in the same tick: an unreleased
  action that halted the gate reads verified or was abandoned; a restart that halted it after its basic evidence
  shows its fault cleared or reads full evidence (an `Abandon` does not release it); `{approver}` agrees.
- **Target proof:** `gate.state` `halted` with the reason step 5 diagnosed, read now.
- **Action:** `TBD - BLOCKS EXECUTION`. The resume is `Command::Resume` through `ZoneLoop::command`.
- **Expected invariant:** the next admission checks every precondition again; clearing only the halt admits the same
  waiting restart.
- **Timeout:** two ticks.
- **Deviation:** the gate reads `halted` again with the same reason: the cause still stands; return to step 5. It
  reads `resumed-twice`: the action's owner resumed in place again on its retry; stop and roll back.
- **Retry or reconcile:** a lost reply: do not resend; a `Resume` clears any halt latched when it runs. If the
  original `Resume` applied and `gate.state` reads `halted` again, even with the same reason, it is a new halt:
  return to step 5 for a new diagnosis and approval.
- **Rollback or roll-forward:** [RB-rollback](RB-rollback.md).
- **Evidence:** the command and the next documents.

### Step 7: Abandon an action that will not produce evidence

- **Effect:** IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** an unreleased action whose host will not report again, or a resumed action that holds the
  gate `held` with `moved`; `{approver}` checked the target proof. A restart that read basic evidence is no
  longer unreleased, and an `Abandon` does nothing for it.
- **Target proof:** the action's id in the gate's action list (its readback: `TBD - BLOCKS EXECUTION`); for an
  action its retry replaced, the `Abandon` releases the retry, so the proof names the retry's operation id. Then
  either the host's instance reading terminated, or stopped with hibernation ruled out, in
  `aws ec2 describe-instance-status --profile {ec2_read_profile} --region {region} --include-all-instances --instance-ids <instance id>`
  (a hibernated instance reads stopped there too and resumes the same process and tenure: rule it out with
  `aws ec2 describe-instances --profile {ec2_read_profile} --region {region} --instance-ids <instance id> --query 'Reservations[].Instances[].HibernationOptions.Configured'`
  reading `false`, and read any other answer as a running host),
  or, for a `moved` hold, a shard-record read issued now that names another owner, generation or attempt counter
  than the action's, or, for a transfer, another standby than its target. A missing record or the `moved` label
  alone is no proof.
- **Action:** `TBD - BLOCKS EXECUTION`. The act is `Command::Abandon { id }` through the controller's command
  path.
- **Expected invariant:** the gate drops the action from flight, and under either proof the action's request can
  no longer withdraw its owner. A terminated instance runs nothing. A stopped instance that starts again runs a new
  process, whose restart bumps `E` before it serves (`failover/restart.rs`), so a copy bound to the earlier
  `(g, E)` reads stale there (`Ledger::admit` in `failover/planned/request.rs`). Under a moved record the resumed
  operation already stands in its owner's ledger, where a late copy of it starts nothing, and no copy withdraws a
  tenure the record has left (`Planned::refusal` in `failover/planned/machine.rs`). Until its record moves to a
  new tenure the abandoned shard holds its host's slot (`Gate::flight`), and an abandoned canary stays its
  release's canary, so the release admits no further action in the zone (`Command::Abandon` in
  `failover/rollout/gate.rs`).
- **Timeout:** two ticks.
- **Deviation:** the canary was abandoned: go forward only by a `Start` or `Rollback` of another release id
  ([RB-rollback](RB-rollback.md)).
- **Retry or reconcile:** a lost reply: read the next document; a repeated `Abandon` of the same id is safe.
- **Rollback or roll-forward:** none; a `Start` or `Rollback` of another release id is the way forward.
- **Evidence:** both persons, the action id, the instance state.

## Rehearsal (game day GD-12)

GD-12 makes one restart of the wave fail, then shows that the latched halt alone holds a waiting restart and that
`Resume` alone admits it. Choose the failure so the drill can reach both:

- **The failure leaves the failed host the recorded owner of its shards**: a refusal that parks, and no hold that
  its standby takes over. A restart grades healthy only while the shard record names the serving host owner
  (`grade` in `failover/rollout/grade.rs`). A hold with a standby named turns the host's health bit false
  (`Agent::healthy` in `host/agent.rs`), the standby can take the shard over, the action then never reads verified,
  and only an `Abandon` ends the halt.
- **The repair runs to full evidence**: the failed restart reads verified with full evidence (a checkpoint of the
  new session). When the failed host is the wave's canary, every other action of the release waits `canary` until
  the canary reads `Verified { full: true }` (the canary check of `Gate::check` in `failover/rollout/gate.rs`).
- **A slot is free for the waiting restart after the repair**: the filled package pins the wave's host cap and
  hosts so that a waiting restart fits under the cap once the failed restart reads verified (`room` in
  `failover/rollout/gate.rs`). The failed action keeps its host's slot until it reads verified or is
  abandoned (POSITIVE-RELEASE), and a host that owns a shard with no verified action of the release stays in flight,
  so under a one-host cap no slot is free before the repair.
- **The latch alone holds it**: after the repair, one tick that takes no command reads `Halted` and admits nothing,
  since `Gate::advance` returns on a latched halt before any candidate (`failover/rollout/gate.rs`). The
  tick that takes only `Resume` clears the halt before its admission step, so that tick admits the waiting restart
  (`Gate::tick` in `failover/rollout/gate.rs`). The gate's status is the evidence of both ticks; the command
  log shows the signed `Resume` and no command before it since the latch.
