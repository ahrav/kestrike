# RB-emergency-stop: stop a wave now

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 9 |
| Status | DRAFT |
| Outcome | The wave admits nothing once its authorization ends, its unreleased actions are abandoned, the zone's deploy dispatch stays stopped until each abandoned action is accounted for, and the decision on closing the zone and color's writable traffic is recorded; where step 3's recorded decision is to close, that traffic is closed, or the step that would close it stops at `TBD - BLOCKS EXECUTION`. |
| Applies to / excludes | A wave that must stop before its gate halts by itself: a safety alarm during the wave, or a release found faulty. Excludes a halt the gate latched ([RB-wave](RB-wave.md) step 5). |
| Entry conditions | A wave in flight in `{zone_name}` and a color. |
| Global abort | A step would restart hosts cold, create a volume, or roll back without the gate. |
| Required access | As [RB-wave](RB-wave.md); control of the controller `{deploy_controller}`. The control that closes a zone and color to writable traffic, which step 3 needs: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}` alone under EMERGENCY-BYPASS, as defined below; otherwise `{oncall}` and `{approver}`. |
| Highest effect and overlays | IRREVERSIBLE (step 2, the abandons), HIGH-BLAST-RADIUS; steps 1 and 2 EMERGENCY-BYPASS while its gate holds and TWO-PERSON-REQUIRED otherwise; step 3 TWO-PERSON-REQUIRED |
| Execution ownership | `{oncall}` executes; `{approver}` reviews within `{bypass_review_wait}`. |
| Verification | `gate.state` reads `halted`, `held` or `done` with no admission on later ticks while the controller's stop stands, apart from the gate's own retry of a resumed handoff before step 2 abandons it (a wave that finishes during the stop reads `done`, which covers the release's restarts only: an unreleased handoff can still stand, and step 2 abandons it), step 4 holds a proof for each abandoned action before any deploy command is sent in the zone, and the decision on closing writable traffic is recorded, to close or not. |
| Escalation | `{escalation_owner}` |
| Entry points | A page of the ownership, recovery, store or device routes during a wave; an operator's decision. |
| Evidence | The time of each act and the reason, in `{evidence_store}`. |

**EMERGENCY-BYPASS.** One person may run steps 1 and 2 without a second approval when a page of the ownership,
recovery, store or device routes fires in the wave's zone while the wave has an action in flight. The approver
reviews the record afterwards. The bypass covers no step that writes ownership, creates a volume or releases a
hold.

## What the code does

The deploy gate's commands carry no halt: a halt latches only from its inputs, by the deploy gate's design (blotter issue 1852) (`Command` in `failover/rollout/gate.rs`
holds `Start`, `Rollback`, `Handoff`, `Resume` and `Abandon`). A request already in transit stays outside the
phase's reach (`failover/zone_loop/deploy.rs`), and a request delivered for an abandoned action may still reach its
owner. An owner that accepted a request leaves its drain only by a resume in place (on its deadline or a failed
check) or by the withdrawal; no input aborts a running planned exit from outside (`failover/planned/machine.rs`).
Nothing in the code closes one zone and color to writable traffic.

An `Abandon` frees the action's slot and cancels no request. A copy still in transit, one whose delivery timed out
or one the transport accepted and the owner has not yet taken, is accepted whenever it reaches its owner at the
action's tenure: a request's deadline counts from its receipt (`failover/planned/request.rs`). A restart withdraws
while the record names any standby and does not read whether that standby's host is in flight
(`failover/planned/machine.rs`). After the abandon the gate counts the owner in flight again only once its report
shows the exit (`failover/rollout/gate.rs`), so a command admitted before that can put the owner's standby in
flight beside it. The shard record's compare-and-swap still decides ownership; what is at risk is a standby
able to take over while the owner restarts. Step 4 therefore keeps the zone's dispatch stopped until each
abandoned action is accounted for.

### Step 1: Stop the wave's dispatch at the controller

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS; EMERGENCY-BYPASS while its gate holds, otherwise TWO-PERSON-REQUIRED
- **Precondition:** the entry conditions; the qualifying page is recorded with its alarm id, or `{approver}`, not
  the requester, agrees.
- **Target proof:** the controller's dispatch for `{zone_name}`, every color, with the wave in flight and its
  authorization's `until_us`.
- **Action:** stop the zone's deploy dispatch at the deployment controller, every color and not the wave's color
  alone, with `{controller_stop}`, the controller's command the operator file names (the controller is outside
  this repository; O-12 leaves its contract to the owner). Under the O-12 assumption the controller then sends no
  further `Start`, `Rollback`, `Handoff`, `Resume` or `Abandon` of its own for the zone and mints no new
  authorization, until step 4 lets it resume; the abandons of step 2 go out by `{controller_abandon}` alone. An
  abandon frees its action's slot and cancels no request, so one the controller sends by itself adds an action
  step 4 must account for. A stop that leaves one of those commands able to go out is no stop: escalate. Then read
  the controller's action log for every `Abandon` it sent for the zone before the stop that no earlier run of
  step 4 accounted for, under this wave's authorization or an earlier one: each is an abandoned action of step 4,
  since a request sent for an action abandoned in an earlier wave can still reach its owner. That readback is
  `TBD - BLOCKS EXECUTION`, as step 2's target proof states; until it exists the controller's own abandons cannot
  be listed, so step 4 cannot let dispatch resume: keep it stopped and escalate to `{escalation_owner}`.
- **Expected invariant:** the wave's authorization is not renewed, and no deploy command of the zone leaves the
  controller.
- **Timeout:** one tick.
- **Deviation:** the controller keeps dispatching: escalate to `{escalation_owner}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** resume the controller's dispatch only after step 4's accounts for every action
  abandoned in the zone, by step 2 or by the controller itself (this step's read of its action log). While that
  read is `TBD - BLOCKS EXECUTION` the controller's own abandons are unknown: keep the dispatch stopped and
  escalate to `{escalation_owner}`, as the Action states.
- **Evidence:** the time, the authorization's `until_us`, the page's alarm id or the approver, and the action ids
  of the controller's own abandons read from its log.

### Step 2: Let the authorization lapse and abandon the unreleased actions

- **Effect:** IRREVERSIBLE for the abandoned actions, HIGH-BLAST-RADIUS; EMERGENCY-BYPASS while its gate holds,
  otherwise TWO-PERSON-REQUIRED
- **Precondition:** step 1; the qualifying page is recorded with its alarm id, or `{approver}`, not the requester,
  checked the action ids. Every command the controller sent before its stop has its decision read: a command with
  no decision read still waits in the loop's queue (`ZoneLoop::command`), a later tick admits it (a `Handoff`
  needs no authorization), and its action is then no part of the list this step reads.
- **Target proof:** the zone's `gate` and the ids of its unreleased actions. The readback of those ids:
  `TBD - BLOCKS EXECUTION` (`gate` in `status.json` holds only `state` and `reason`; the ids are in the gate's
  memory and the controller's action log). Do not abandon an action whose id and target you cannot verify.
- **Action:** once the gate's clock passes the authorization's `until_us` and step 1 shows no renewal, the gate
  admits no wave action and delivers no restart request of that release (`Authorization` and `fn deliverable` in
  `failover/rollout/gate.rs`). It reads `Held` with reason `Authorization` only when nothing earlier masks it: a
  latched `Halted`, another `Held` reason or `Done` can show instead; do not send `Resume` to reveal the reason. If
  the expiry cannot be proved, keep dispatch stopped and escalate. Then, and not before, send `Abandon { id }` for
  each unreleased action through the controller's command path (`{controller_abandon}`; the path into
  `ZoneLoop::command` has no production caller on this tree: `TBD - BLOCKS EXECUTION`): an abandon under a current
  authorization frees a slot the wave can fill again. A request already sent for an abandoned action may still
  reach its owner and start its exit; [step 4](#step-4-account-for-each-abandoned-action-then-decide-the-way-forward)
  keeps the zone's dispatch stopped until that is ruled out.
- **Expected invariant:** no wave admission after the authorization's end. **Limit:** nothing at the gate stops
  admissions sooner than the authorization's end, so the stop is as fast as the controller is and no faster than
  the authorization's remaining life. A `Handoff` command needs no authorization, and an unreleased transfer keeps
  its deliveries; step 1 keeps the controller from sending new ones, and its abandon here drops it.
- **Timeout:** the authorization's remaining life plus one tick.
- **Deviation:** an admission follows the authorization's end: escalate.
- **Retry or reconcile:** an `Abandon` is idempotent by action identity; repeat it for an action still listed.
  After the abandons, read the list again: an action admitted since the first reading is abandoned like the
  others.
- **Rollback or roll-forward:** none for the abandoned actions. An abandoned canary stays its release's canary, so
  the release admits no further action in the zone; a `Start` or `Rollback` of another release id, with a new
  authorization, goes forward after step 4 ([RB-rollback](RB-rollback.md)).
- **Evidence:** the documents, the abandoned ids, and the page's alarm id or the approver.

### Step 3: Close the zone and color to writable traffic

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step 2, and the decision on closing, which `{oncall}` and `{approver}` record either way. The
  step runs on a decision to close: the stop's cause endangers writes in the zone and color. A decision not to
  close is recorded with its reason and the step is skipped. This step is a branch of its own: step 4 follows
  step 2 and does not wait on this step.
- **Target proof:** `{zone_name}` and the color.
- **Action:** `TBD - BLOCKS EXECUTION`: no code closes a zone and color to writable traffic.
- **Expected invariant:** none until the command exists.
- **Timeout:** none.
- **Deviation:** the close is decided and cannot run: this branch ends here. Escalate to `{escalation_owner}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the decision record, to close or not, with its reason.

### Step 4: Account for each abandoned action, then decide the way forward

- **Effect:** READ-ONLY
- **Precondition:** steps 1 and 2, whether or not step 3 ran; the controller's dispatch is still stopped for the
  whole zone, every color included: it sends no `Start`, `Rollback`, `Handoff`, `Resume` or `Abandon` of its own
  and mints no new authorization, as step 1 requires of the stop.
- **Target proof:** for each action abandoned in the zone, by step 2 or by the controller before step 1's stop (the
  ids step 1 read from the controller's action log), the operation id the `Abandon` released (the retry's id
  where a retry had replaced the action), its owner host, its shard and its `(g, E)`; and the hosts in flight, from
  their `entries.exit.status`.
- **Action:** keep the dispatch stopped and read, for each abandoned action of the target proof, the controller's
  own included, until one of these shows:
  1. its owner's report names that operation id in `entries.exit.operation` with a status `resumed-*`
     ([reading a host report](README.md#reading-a-host-report)): the tenure took the request and ended it in
     place, and a later copy of the operation is a repeat that starts nothing (`Ledger::admit` in
     `failover/planned/request.rs`);
  2. a shard-record read issued now ([reading a store record](README.md#reading-a-store-record)) names another
     generation or attempt counter than the action's, and the host that record names owner reports the shard
     serving at that tenure in a report issued after the read: a restart or transfer the request started has
     finished, or a takeover has committed, and no copy withdraws a tenure the record has left
     (`Planned::refusal` in `failover/planned/machine.rs`);
  3. the owner's instance reads terminated, or stopped with hibernation ruled out, by the instance proof of
     [RB-wave](RB-wave.md) step 7.

  Under any other status (`received`, `draining`, `withdrawn`, `waiting`, `exited`, `restarting-*`) the request
  is running or has moved the record: wait for 1 or 2. Elapsed time is no proof: a request's deadline counts from
  its receipt. Then choose: a new wave of another release id, or a rollback ([RB-rollback](RB-rollback.md)). A
  `Start` of the same release with a new authorization continues the stopped wave only when no action was
  abandoned in the zone, by step 2 or by the controller, its canary included, after a `Resume` if the gate is
  halted ([RB-wave](RB-wave.md) step 6): the wave
  proposes an abandoned shard again only once its record moves to a new tenure.
- **Expected invariant:** every in-flight action ends by its evidence or an `Abandon`, and no deploy command is
  sent in the zone while an abandoned action's request can still withdraw its owner. The gate itself would accept
  a command after the abandons: the controller's stop is the hold.
- **Timeout:** none for the three proofs. The bound on a copy that never arrives: `TBD - BLOCKS EXECUTION` (no
  production request transport exists on this tree; `RequestSink` in `failover/zone_loop/sources.rs`).
  [RB-activation](RB-activation.md#step-7-a-planned-request-in-transit-has-a-bound) keeps the production gate
  closed until one is stated.
- **Deviation:** an abandoned action shows none of the three. A request the gate never sent and a copy its owner
  refused leave no mark on a report, so they read the same as a copy still in transit: keep the dispatch stopped
  and escalate to `{escalation_owner}`.
- **Retry or reconcile:** read again; each proof is a read.
- **Rollback or roll-forward:** as chosen.
- **Evidence:** each abandoned operation id with its proof and the time of its read, the person who holds the
  controller's stop, and the choice.
