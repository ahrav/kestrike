# RB-handoff: planned handoff of one shard and host drain

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 13 |
| Status | DRAFT |
| Outcome | Each shard of the plan moved to its recorded standby on the same volume and serves warm there, or it resumed in place on its owner before the withdrawal, or, after a withdrawal whose transfer write did not move the record, its owner restarted once on its own tenure and serves there; a drained host takes no new role. |
| Applies to / excludes | A planned transfer of one shard to the standby its record names, and a drain of one host (every shard it owns, one handoff at a time). Excludes a deploy wave's handoffs ([RB-wave](RB-wave.md)) and the replacement of a host ([RB-host-replacement](RB-host-replacement.md)). |
| Entry conditions | The shard record names a standby on another host; the standby's pair is enrolled for its live attach of the active volume; no emergency stop of the zone waits at its accounts ([RB-emergency-stop](RB-emergency-stop.md) step 4). |
| Global abort | A step would name a replacement standby, create a volume, or act on an unknown transfer outcome before a record read issued after it. |
| Required access | `{directory_file}` and the zone's directory lock `{directory_lock}` on `{reconciler_host}` (the drain edit of step 5; the lock also through steps 1 and 2); `{state_dir}` (the `status.json` reads of steps 1, 4 and 5); `{report_viewer}`; `{store_read_role}`. The handoff command's access, and the controller's dispatch hold of step 5: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | REVERSIBLE (by a second handoff once enrollment names the former owner standby); the point of no return is the transfer write |
| Execution ownership | `{oncall}` executes. |
| Verification | For a handoff refused at step 2: the decision and its reason are recorded, the shard record still names the owner at step 1's `(g, E)`, and for `receipts` the escalation is acknowledged. For a moved shard: the shard record names the target owner and the target's entry reads `serving` at `E + 2`; the former owner's exit reads `exited`, or its reports stopped and the missing exit is recorded. The gate releases that handoff's action only once a report of the former owner showed the exit `withdrawn`, `waiting` or `exited` and a new standby is enrolled, with the shard row `Protected`; until then the action keeps its slot. For a shard that resumed in place: the shard record still names the original owner at its `(g, E)`, that owner's entry reads `serving`, and the handoff's action is released by an approved `Abandon`; a retry that verifies has moved the shard, and the first branch then applies. For a shard whose owner restarted once on its own tenure, after a refused transfer write or an unknown one that left the record at its tenure (step 3): the shard record names the original owner at its generation and at a higher attempt counter, that owner's entry reads `serving`, and the handoff's action is released by an approved `Abandon`. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned action: a host to drain, a shard to move. The deploy rows `exit-restarting` and `exit-stuck` read this procedure's outcomes; `handoff-due` reads a roll the owner starts itself. |
| Evidence | The records before and after, the exit statuses, in `{evidence_store}`. |

## What the code does

- The request binds one activated tenure `(shard, g, E)` and is sealed under the owner host's request key; a valid
  tag is availability evidence alone, and the shard record's compare-and-swap decides every ownership change
  (AVAILABILITY-ONLY in `failover/planned/request.rs`).
- The owner drains (`received`, `draining`): it stops fills, captures, stops mutations, seals and certifies. From
  the drain it leaves by a resume in place or by the withdrawal (RESUME-BEFORE-WITHDRAWAL in
  `failover/planned/machine.rs`): a passed deadline resumes `deadline`; a record naming another tenure, too little
  attempt room or a failed store request resumes `store`; a record without the required standby resumes
  `standby`; a refused Publish or certify and a failed cut check resume `cut`. A resume consumes no attempt.
- The withdrawal and the transfer write are one turn. The transfer write is an exact-version compare-and-swap that
  names the standby owner at `E + 1`, clears the standby and keeps the generation, the volume and the spare; it
  takes no replacement parameter and records no standby (`flip::transferred`, `Client::transfer`). From
  `withdrawn` the owner leaves only by an exit or one restart (WITHDRAWN-EXITS-ONLY-TO-CLOSED). **The transfer
  write is the point of no return.**
- The target activates only through its own restart's acknowledged bump, at `E + 2`, and serves warm. The
  ordinary enrollment path then designates a new standby for the shard; this procedure has no standby step.
- A shard whose record states single reach (`Reach::Instance` or `Reach::Attached`) names no standby, since its
  record decodes only without one: it is retained by the volume-loss decision, given no standby need by
  `standbys::need` and refused by the flip with `SingleReach`, so it has no handoff target.
- After a refused or unknown transfer the owner reads the record from a view issued after the outcome: its own
  tenure restarts once (`restarting-transfer-refused`, `restarting-transfer-unknown`), a later tenure ends it
  `Deposed` (TRANSFER-OFF-POLL in `host/duties_roll.rs`).

### Step 1: Prove the target

- **Effect:** READ-ONLY
- **Precondition:** a shard to move.
- **Target proof:** the shard record ([reading a store record](README.md#reading-a-store-record)) names the
  owner, the standby (the target), `(g, E)` and a checkpoint; the active volume's record enrolls a pair for the
  target's live attach; and the target reads `active` in `{directory_file}`. The gate admits a handoff to any
  host that is not retired, a `draining` one included (`failover/zone_loop/deploy.rs`), so a target under another
  drain is refused here: the handoff would give a drained host a new role.
- **Action:** read both records; read the target's report entry (role standby) and the shard row in
  `status.json` (`state` `Protected`).
- **Expected invariant:** the record leaves room for two attempt bumps: `E + 2` at most `ATTEMPTS_MAX`.
- **Timeout:** none.
- **Deviation:** no standby, or the target's entry reads ended or unenrolled: the owner would resume `standby`;
  wait for enrollment and stop.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the records.

### Step 2: Request the handoff

- **Effect:** REVERSIBLE until the transfer write
- **Precondition:** step 1 on a fresh read. `{directory_lock}` is held from step 1's read of `{directory_file}`
  until this step's decision and its admitted target are recorded, so no drain edit lands between the target's
  proof and its admission.
- **Target proof:** the request names the shard and the `(g, E)` of step 1's read.
- **Action:** `TBD - BLOCKS EXECUTION`. The request is the deploy gate's `Command::Handoff { id, shard, generation,
  attempts }` through `ZoneLoop::command` (`failover/zone_loop/deploy.rs`), delivered as one sealed request to the
  owner; no production command reaches it and its signer is unnamed (GD-1's prerequisite).
- **Expected invariant:** at most `{wave_handoffs}` transfers in flight; an owner and its standby are never in
  flight together (APART in `failover/rollout/gate.rs`).
- **Timeout:** the request's deadline, `{handoff_deadline}`: `TBD - BLOCKS EXECUTION` until the owner sets it.
- **Deviation:** the command's decision reads `Refused` with a reason (the decision, not the published `gate`): read
  it and stop. `Refused` with `receipts`: the gate keeps a row for each handoff it took, as that handoff's receipt,
  for its whole life, and at `MAX_HOSTS` (4096) rows refuses every handoff under a new id (RECEIPTS in
  `failover/rollout/gate.rs`), so a resend refuses the same way. No step of this procedure frees a row: record the
  decision, leave the shard on its owner at step 1's `(g, E)`, escalate to `{escalation_owner}` with the decision
  and the zone, and stop; the handoff stays blocked until the escalation decides. `Refused` with `busy`: an earlier action of the same host is unreleased, as a moved shard's is until
  its new standby is enrolled (step 4); wait for that release and send again. The admitted target reads `draining`
  in `{directory_file}`, read under the same lock: the handoff gives a drained host a new role. Its action stands in
  the gate, and only an approved `Abandon` releases it, whose target proof for a live host reads
  `TBD - BLOCKS EXECUTION` ([RB-wave](RB-wave.md) step 7): escalate to `{escalation_owner}`, and move the shard off
  that host by a later handoff (step 5).
- **Retry or reconcile:** a delivery error leaves the action in the gate, which resends the same operation under a
  new sequence (UNKNOWN-DELIVERY); do not submit a second handoff for the shard.
- **Rollback or roll-forward:** before the withdrawal the owner resumes in place.
- **Evidence:** the request id and time, and the target of the `Admitted` action the decision returns with its
  `state` in `{directory_file}`, read before the lock is released: `active`. The gate
  takes the target from the record's standby at admission, which can differ from step 1's when the loop designated
  another standby at the same `(g, E)`; steps 3 and 4 compare against that target. A handoff that must reach the
  step 1 standby reads `TBD - BLOCKS EXECUTION`, because the command cannot refuse a changed standby.

### Step 3: Watch the exit

- **Effect:** READ-ONLY
- **Precondition:** step 2.
- **Target proof:** the owner's entry for the shard.
- **Action:** read `entries.exit.status` on each report ([reading a host report](README.md#reading-a-host-report)):
  `received`, `draining`, then `withdrawn`, `waiting` and `exited`, or `resumed-<reason>`, or
  `restarting-<reason>`.
- **Expected invariant:** `resumed-*` leaves the owner serving at its tenure. `withdrawn` means the owner's authority
  withdrew while the request was received or draining. Only a withdrawal for the plan (`entries.withdrawal`
  `planned`) submits the transfer write in the same turn: then the point of no return has passed. For any other
  withdrawal cause no transfer was written and the shard record still names the owner: read it and follow that
  cause's runbook.
- **Timeout:** `{handoff_deadline}`; `exit-stuck` tickets after 90 reports of `withdrawn` or `waiting`.
- **Deviation:** `restarting-transfer-unknown`: follow [RB-unknown-write](RB-unknown-write.md) and read the
  shard record before any act; no retry of the transfer write. The old owner proceeds only by its same-host restart
  when a record read issued after the outcome still names its tenure; a record naming the target at `E + 1` ends it
  `Deposed`, and the target's restart takes over.
  `restarting-transfer-refused` or `restarting-planned`: the owner restarts once on its own tenure; the shard
  stays. The gate still holds the handoff's action: an owner that restarted on its own tenure leaves a target that
  never serves at `E + 2`, so the action never reads verified (`grade` in `failover/rollout/grade.rs`). It keeps its
  handoff slot, the gate refuses a `Start` or `Rollback` `busy` while it stands, and once `{wave_progress_us}`
  passes the gate halts `progress-unverified` ([RB-wave](RB-wave.md) step 5). Only an approved `Abandon` releases it
  ([RB-wave](RB-wave.md) step 7); for a live host whose action will not verify, the target proof of that abandon
  reads `TBD - BLOCKS EXECUTION`. The same holds after `restarting-transfer-unknown` when the record still names the
  owner's tenure.
  `resumed-*`: read the reason. The gate keeps the action and admits its one retry by itself, with no further
  command, once `{wave_retry_us}` has passed since it read the resume and while the record still names the owner,
  the tenure and the target (`Gate::retry` in `failover/rollout/gate.rs`); until then it reads `held` with
  `resumed`, or `moved` when the record changed. The retry is sent under another operation id: watch it from this
  step's start. A second resume halts the gate `resumed-twice`. Ending the handoff before its retry needs an
  approved `Abandon` of the action, whose target proof for a live host reads `TBD - BLOCKS EXECUTION`.
- **Retry or reconcile:** none for the operator; the gate retries a resumed handoff once.
- **Rollback or roll-forward:** a resumed owner serves at its tenure; the gate's retry or an `Abandon` settles the
  action.
- **Evidence:** the status sequence.

### Step 4: Verify the target serves

- **Effect:** READ-ONLY
- **Precondition:** the owner's exit reads `exited`; or its reports stopped before one read `exited`, and the shard
  record names the target owner. In the second case the owner stopped after its transfer write: the record shows
  the transfer and this step verifies the target, with the missing exit recorded as missing. The gate's action is
  another matter: unless a report of the former owner showed the exit `withdrawn`, `waiting` or `exited` before it
  stopped, the action never verifies (`Gate::grade_all` in `failover/rollout/gate.rs`). It keeps its handoff slot,
  and only an approved `Abandon` releases it ([RB-wave](RB-wave.md) step 7).
- **Target proof:** the shard record names the target owner.
- **Action:** read the target's entry: `entries.recovery.kind` `lineage` (its restart preempted the former owner's
  recorded holder after its own bump) or `restart` (its own pair already held), `entries.recovery.outcome`
  `completed`, `entries.serving` `serving`, the record at `E + 2`; read the shard row in `status.json` on later
  ticks for a new standby.
- **Expected invariant:** the generation and the active volume are unchanged. The gate releases the handoff's
  action once both hold: a report of the former owner showed the exit `withdrawn`, `waiting` or `exited`, and a
  new standby is enrolled, with the shard row `Protected` (`grade` in `failover/rollout/grade.rs`; the transfer
  write clears the record's standby). Until then the action keeps its slot, the gate refuses a `Start`, a
  `Rollback` and a further `Handoff` of the same host `busy`, and past `{wave_progress_us}` it halts
  `progress-unverified` ([RB-wave](RB-wave.md) step 5). On this tree the enrollment is behind `StandbyGate`.
- **Timeout:** `{handoff_deadline}` for the target; the standby target `standby_target_us` (600 s) for the
  re-enrollment.
- **Deviation:** the target refuses `Local::Ended`: see [a transfer to an ended target](#a-transfer-to-an-ended-target).
  The target serves at `E + 1` without its own bump: the gate grades it `Takeover`; escalate.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** a second handoff once enrollment names the former owner standby.
- **Evidence:** the target's entry and the record.

### Step 5: Drain a host

- **Effect:** REVERSIBLE
- **Precondition:** the host to drain is listed `active` in the directory, and no unreleased handoff of the deploy
  gate targets the host: each handoff admitted toward it has verified, or was abandoned with its accounts
  ([RB-emergency-stop](RB-emergency-stop.md) step 4). The readback of the gate's actions reads
  `TBD - BLOCKS EXECUTION`. From this step's proof on, while the host reads `draining`, the controller sends no
  handoff for a shard whose record names the host standby. The controller's hold that keeps such handoffs unsent for the whole
  draining state, and its readback: `TBD - BLOCKS EXECUTION`; the gate accepts a `draining` target and refuses none,
  so without that hold a command sent after this step's checks makes the drained host an owner. Every handoff
  command the controller sent has its decision read before the edit: a command with no decision read still waits in
  the loop's queue (`ZoneLoop::command`), and a later tick admits it toward the host after the edit. An admitted
  handoff leaves for its owner on a later tick than its admission, and the gate's view keeps a `draining` host as a
  target, so a request still on its way would make the drained host an owner after this step's edit.
- **Target proof:** the host's number and instance in `{directory_file}`, and the proof
  [editing the directory file](README.md#editing-the-directory-file) asks.
- **Action:** set the host's `state` to `draining` as
  [editing the directory file](README.md#editing-the-directory-file) states. Then read the zone's shard records
  again after the edit, and hand off each shard the host owns, one at a time, with steps 1 to 4; wait for the
  moved shard's new standby (its row `Protected`, step 4) before the next handoff from the host, which the gate
  refuses `busy` until then. A transfer that committed between the precondition's read and the edit shows only in
  that second read of the records.
- **Expected invariant:** a draining host keeps the roles it holds and takes no new one. Once the production gate
  opens, the loop ends its live attaches outside the owner and standby roles (`DirectoryState::Draining`,
  `failover/zone_loop/plan.rs`); on this tree that step is behind `StandbyGate`. No step moves an owner off a draining host
  by itself.
- **Timeout:** one tick for the directory; `status.json` `directory_version` shows the new version.
- **Deviation:** the tick reads `Unobserved` with source `Succession` or `Directory`: the file was refused; follow
  the README's rule.
- **Retry or reconcile:** the drain ends when no shard record names the host owner; it does not end the host's
  standby roles. The loop keeps a draining host's standby roles while the host reports and holds its attach (`need`
  in `failover/standbys.rs` asks for a standby only when the named one is lost, and a draining host that reports is
  not). Only its retirement ([RB-host-replacement](RB-host-replacement.md) step 4) lets enrollment replace them; a
  step that sheds a standby role from a draining host does not exist in the code: `TBD - BLOCKS EXECUTION`. So while
  a record names the host owner or standby and the host reads `draining`, the loss of a shard's owner nominates it
  and it takes the shard over, which the controller's hold on handoffs does not prevent: read the zone's shard
  records again on each later pass and hand off every shard the host came to own.
- **Rollback or roll-forward:** set the host `active` again in a later version.
- **Evidence:** the two directory versions.

## A transfer to an ended target

The owner's volume check of the target and the transfer write are two requests, so a transfer can commit naming
a target whose attach of the active volume just ended (ENDED-GRANTS-NOTHING in `host/lane.rs`). The named owner's
restart then refuses `Local::Ended` and parks, and publishes no status (an owner's ruling for this feature; no
production caller of `Status::parked` exists on this tree to show it). The zone counts `need-fresh` and `owner-attach-ended`
fire for the shard: a third host, attached fresh to the retained volume, recovers it by takeover. Its cost is the
whole host's health bit: once the loop names a standby for the shard, the parked owner with no status reads
unreported past `RESTART_GRACE_US`, and the bit turns false for every shard that host owns
whose record names a standby on another host (HOST-HEALTH in `host/agent.rs`). The guides of the recovery and
standby-capacity routes read the two rows.
