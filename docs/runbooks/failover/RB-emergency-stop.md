# RB-emergency-stop: stop a wave now

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 72 |
| Status | DRAFT |
| Outcome | The wave admits nothing once its authorization ends, its unreleased actions are abandoned, or on a gate that entered for the `Abandon` of [RB-wave](RB-wave.md) step 5 alone the restarts which that step names, the zone's deploy dispatch stays stopped until each abandoned action is accounted for, and the decision on closing the zone and color's writable traffic is recorded; where step 3's recorded decision is to close, that traffic is closed, or the step that would close it stops at `TBD - BLOCKS EXECUTION`. |
| Applies to / excludes | A wave that must stop before its gate halts by itself: a safety alarm during the wave, or a release found faulty; and an installed wave that [RB-wave](RB-wave.md) step 2 or [RB-rollback](RB-rollback.md) step 2 stops because a pre-send check of that step fails or cannot be completed, its format comparison record check, its current deployment check or its read of the two history lists and of the shard records with their stops, or because a return to step 1 of RB-rollback meets a family whose comparison fails or cannot be shown, also where it reads `Halted`, `Held` or `Done` and no host is in flight, a stop that needs no alarm and no faulty release; and an installed wave that [RB-wave](RB-wave.md) step 3 or [RB-rollback](RB-rollback.md) step 3 stops ahead of a move of a host outside the gate, because that move's read of the two history lists and of the shard records failed or met a stop, because the hold of step 2's action was shown neither to stand nor to have ended as step 2 states, because a family of its compatibility comparison failed or could not be shown, or because its format comparison record check or its current deployment check failed or could not be completed, an owner the wave restarted that is found on a build other than the release's target and missing evidence that the checked deployment holds until the move has ended among those failures, also where the wave reads `Done` and no host is in flight. And an installed wave that [RB-wave](RB-wave.md) step 4's escalation of a hold `inventory` stops ahead of a directory change that lists an omitted shard again, also where the wave reads `Held` and no host is in flight, a stop that needs no alarm and no faulty release. Excludes a halt the gate latched ([RB-wave](RB-wave.md) step 5), apart from an installed wave that one of those steps stops, whose halt stays latched. A halted wave whose `Resume` is withheld ([RB-wave](RB-wave.md) step 6, [RB-rollback](RB-rollback.md) step 3), because the read of the two history lists and of the shard records failed or met a stop, because the hold of step 2's action was shown neither to stand nor to have ended as step 2 states, or because an abandoned restart of it holds no proof of step 4, is stopped here with its halt left latched. A halted wave whose `Resume` is withheld there at a failed format comparison record check or current deployment check stays halted and is escalated there where none of those causes holds. A halted wave whose cause is repaired, with those two checks passed, both lists and the shard records read clear under a hold shown to stand, or to have ended as step 2 states, and no such restart, is resumed there and not stopped here, and a halt with no wave installed has no release target and takes neither that read nor, for a withheld `Resume`, this stop. A gate that took the controller's log with no record and holds a restored restart unreleased enters here too, where [RB-wave](RB-wave.md) step 5 sends its `Abandon` here or a return to another release waits for it: it holds no wave and no authorization, and step 2 takes its proof from step 4's Timeout. One on which a `Start` or a `Rollback` of the restart's release was decided `Accepted` enters as well where step 5 sends its `Abandon` here, and so does a gate that took the record with that restart: each takes step 2's proof for the wave it holds. |
| Entry conditions | A wave in flight in `{zone_name}` and a color, or an installed wave that step 2 or step 3 of [RB-wave](RB-wave.md) or of [RB-rollback](RB-rollback.md) stops, also where it reads `Halted`, `Held` or `Done` and no host is in flight, or a halted installed wave whose `Resume` RB-wave step 6 or RB-rollback step 3 withholds for a cause the Applies-to row sends here, also where no host is in flight. An installed wave that [RB-wave](RB-wave.md) step 4's escalation of a hold `inventory` stops ahead of a directory change that lists an omitted shard again enters here too, also where it reads `Held` and no host is in flight. A wave that a `Start` or a `Rollback` sent earlier with no decision read can still install, which step 2 of [RB-wave](RB-wave.md) or of [RB-rollback](RB-rollback.md) stops, enters here as an installed wave does, and this runbook's rows and steps name it one. A gate that took the controller's log with no record and holds a restored restart unreleased enters here too, where [RB-wave](RB-wave.md) step 5 sends its `Abandon` here or a return to another release waits for it: it holds no wave and no authorization, and step 2 takes its proof from step 4's Timeout. One on which a `Start` or a `Rollback` of the restart's release was decided `Accepted` enters as well where step 5 sends its `Abandon` here, and so does a gate that took the record with that restart: each takes step 2's proof for the wave it holds. |
| Global abort | A step would restart hosts cold, create a volume, or roll back without the gate. |
| Required access | As [RB-wave](RB-wave.md); control of the controller `{deploy_controller}` and its stop command `{controller_stop}`: `TBD - BLOCKS EXECUTION` (O-12). The control that closes a zone and color to writable traffic, which step 3 needs: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}` alone under EMERGENCY-BYPASS, as defined below; otherwise `{oncall}` and `{approver}`. |
| Highest effect and overlays | IRREVERSIBLE (step 2, the abandons), HIGH-BLAST-RADIUS; steps 1 and 2 EMERGENCY-BYPASS while its gate holds and TWO-PERSON-REQUIRED otherwise; step 3 TWO-PERSON-REQUIRED |
| Execution ownership | `{oncall}` executes; `{approver}` reviews within `{bypass_review_wait}`. |
| Verification | `gate.state` reads `Halted`, `Held` or `Done`, the variant names `status.json` prints (`fn document` in `crates/kestrike-reconciler/src/status.rs`), with no admission on later ticks while the controller's stop stands, apart from the gate's own retry of a resumed handoff before step 2 abandons it, whose ticks can read `Verifying` or `Admitting` (a wave that finishes during the stop reads `Done`, which covers the release's restarts only: an unreleased handoff can still stand, and step 2 abandons it), step 4 holds a proof for each abandoned action before any deploy command is sent in the zone, and the decision on closing writable traffic is recorded, to close or not. |
| Escalation | `{escalation_owner}` |
| Entry points | A page of the ownership, recovery, store or device routes during a wave; an operator's decision. |
| Evidence | The time of each act and the reason, in `{evidence_store}`. |

**EMERGENCY-BYPASS.** One person may run steps 1 and 2 without a second approval when a page of the ownership,
recovery, store or device routes fires in the wave's zone while the wave has an action in flight. The approver
reviews the record afterwards. The bypass covers no step that writes ownership, creates a volume or releases a
hold.

## What the code does

The deploy gate's commands carry no halt: a halt latches only from its inputs, by the deploy gate's design (`Command` in `failover/rollout/gate.rs`
holds `Start`, `Rollback`, `Handoff`, `Resume`, `Abandon`, `HostMove`, `HostMoved` and `Removed`). A request already in transit stays outside the
phase's reach (`failover/zone_loop/deploy.rs`), and a request delivered for an abandoned action may still reach its
owner. An owner that accepted a request leaves its drain only by a resume in place (on its deadline or a failed
check) or by the withdrawal; no input aborts a running planned exit from outside (`failover/planned/machine.rs`).
Nothing in the code closes one zone and color to writable traffic.

An `Abandon` ends the action and cancels no request: the action's host stays in the gate's flight until a tick reads an end of its request, and from the deploy phase that decides the `Abandon` until that reading the loop sends the owner a request that ends it ([RB-wave](RB-wave.md), POSITIVE-RELEASE). Under a `Rollback`'s wave a restart whose owner stays out gives up that place earlier, and nothing else (OUTLIVED there). A copy still in transit, one whose delivery timed
out or one the transport accepted and the owner has not yet taken, can still be accepted when it reaches its
owner at the action's tenure: a request's deadline counts from its receipt, and the owner's ledger answers a
repeat for the latest operation the tenure accepted, consumed for an earlier one, busy while another operation or
a roll runs, and accept where no check refuses (`Ledger::admit` in `failover/planned/request.rs`). An accepted
operation can still resume in place, so neither the copy's arrival nor its admission proves a restart. A tenure
that holds `OPERATIONS_MAX` (64) accepted operations answers `Full` to every new operation that no earlier check
refuses, and nothing inside that tenure clears it: the roll intake keeps one ledger a tenure and acts on `Accept`
alone (`admit_request` in `host/duties_roll.rs`), so no remote caller sees `Full`, or any other refusal, as a typed
answer. Inside one open deploy phase the loop sends an operation again, as the same operation under a new
  sequence, once its resend interval has passed since the last copy, whatever that delivery read, while the record stands at the admitted tenure, no entry of the owner's report for the action's shard at that tenure names the operation and the gate reads the action deliverable (`Deploy::resend` and `Deploy::send` in `failover/zone_loop/deploy.rs`); an owner can refuse a copy that the transport accepted, and such a refusal leaves no entry in its report. A reopened phase holds no record of an earlier phase's
deliveries (`ZoneLoop::open_deploy`), so it can send again an unreleased action that its rebuild restored,
while the action is deliverable, as the same operation under a higher sequence, whatever the earlier phase's
delivery read. Each copy meets the ledger as it then stands: a repeat of the latest accepted operation is answered as that
operation and an earlier one reads consumed; a copy refused busy is dropped with its sequence kept as seen, so
once the other operation or the roll has ended only a later copy under a higher sequence can be accepted; and
`Full` stays for the rest of the tenure. A new tenure starts an empty ledger, but a copy bound to the earlier
tenure reads `Stale` there, ahead of every other answer: a new tenure accepts only a request bound to its own
generation and attempt counter, which is that of an action the gate admits at that tenure, since an action
keeps the tenure of its admission and the loop sends no copy of it once the shard record names another
(`Deploy::resend`). A copy of an
operation the tenure has not accepted that arrives at or below the highest sequence the tenure saw reads
`LowSequence`, ahead of busy and `Full`. A restart
withdraws
while the record names any standby and does not read whether that standby's host is in flight
(`failover/planned/machine.rs`). After the abandon the gate keeps the owner in flight until a tick reads an end of the request
(`failover/rollout/gate.rs`), so it admits no action on the owner, no transfer onto it and no action that puts a standby of the owner's listed shards in
flight beside it (`room`); a gate rebuilt with no record of the abandoned action holds no such slot. The shard record's compare-and-swap still decides ownership; what is at risk is a standby
able to take over while the owner restarts. Step 4 therefore keeps the zone's dispatch stopped until each
abandoned action is accounted for.

### The code at step 2

- **Precondition:** `ZoneLoop::command` refuses a command, in this order, `Closed` while no deploy phase is open, `Ahead` for a `Start`, a `Rollback` or a `Resume` whose order carries a `started_s` above the open phase's, `Full` when `COMMANDS_MAX` (64) commands wait for the next phase, and `Oversized` for a `Start` or a `Rollback` whose release lists more than `MAX_HOSTS` (4,096) colors or more than 4,097 format sets (`failover/zone_loop/deploy.rs`).
  A refused command was never queued and takes no decision; a queued command waits for its decision on a later deploy phase, across ticks that read no zone.
- **Action:** A copy of a command that the gate already decided installs nothing: it reads its first answer, or `overtaken` once the gate decided a later order ([RB-wave](RB-wave.md), ORDERED).
  The loop's clock starts again with each run of the reconciler's process, and `status.json` stays as the last tick that published left it (`fn publish` in `crates/kestrike-reconciler/src/status.rs`), so a document that an earlier run or a stopped loop left can read at or above an `until_us` that the live loop's clock has not reached.
  A document's `gate` is the outcome of the last deploy phase that ran before its tick (`fn status` in `failover/zone_loop/deploy.rs`), and a tick runs a deploy phase only inside a `ZoneLoop::actuate` call the loop accepts: `fn admits` refuses a call a tick period or more behind its survey.
  A tick with a refused call, or with none, leaves the earlier outcome in the documents that follow; a survey that could not read the zone puts `Held` or the latched `Halted` in its place.
  A document at or above `until_us`, the first or a later one, can therefore still show a phase before the end.
  An unreleased handoff that resumed in place masks it too while it waits for its one retry: `Gate::advance` runs `Gate::retry` ahead of its authorization check, and the retry of a handoff, which belongs to no release, reads no authorization (`failover/rollout/gate.rs`).
  The gate then reads `Held` with `Resumed` during the retry's backoff, `Held` with `Moved` or the reason of a refused admission check, `Verifying` under a refusal the gate waits out (`Busy`, `HostCap`, `HandoffCap` or `Spacing`), and `Admitting` on the tick that admits the retry.
  A `Busy` for another unreleased action of the gate on the handoff's host or on its target reads `Held`, not `Verifying` ([RB-wave](RB-wave.md) step 4).
  The retry is an unreleased action under a new id; an `Abandon` of the handoff it replaced abandons the retry.
- **Expected invariant:** An edit of `{directory_file}` that drops `start_decision` stops the admissions, the retries and the sends of a start's wave from the first tick whose deploy phase runs on it ([RB-wave](RB-wave.md#what-the-code-does), DECIDED). It needs no controller, goes by [the edit rules](README.md#editing-the-directory-file) under their approvals, and leaves `rollback_decision` and so the way back. A rollback's wave stops by `rollback_decision` alone. Ahead of an edit that names a decision again, read the gate `Held` with `authorization`, or no wave under way: a version on which no deploy phase ran stopped nothing. The edit is no proof of the authorization's end for this step.
- **Timeout:** `Oversized` answers a `Start` or a `Rollback` alone, where neither `Closed` nor `Full` answers first, until the release is cut to its bounds.
  `Ahead` answers a `Start`, a `Rollback` or a `Resume` alone, where `Closed` does not answer first, until the command carries an order of the open phase's `started_s` ([RB-wave](RB-wave.md), ORDERED).
  The deploy phase of the next tick whose `ZoneLoop::actuate` call the loop accepts and whose survey read the zone takes the whole queue (`ZoneLoop::deploy`), so a queued command has its decision one such tick behind its submission, and a tick with no deploy phase decides none.
- **Deviation:** The owner's entry holds the last exit request and its status until that owner takes another request (`Exit` in `failover/report.rs`), so `resumed-*` reads the same before the retry's admission, behind it while the retry's copy is under way, and behind this step's abandon of the handoff: it cannot tell the retry from a wave admission under a renewed authorization.
  A tick that the gate refused whole at its bound on omitted shards reads `Halted` with the halt's reason under a latched halt, and under none `Held` with `rebuilding` on a gate that has not rebuilt and `Held` with `inventory` on one that has (`Gate::refuse`).
- **Retry or reconcile:** A gate that has not rebuilt answers `Refused` with `rebuilding` to an `Abandon` of an id under which it holds no action (`Gate::command`): the refusal released nothing, and the action can stand in the controller's action log alone until a rebuild restores it.

### The code at step 4

- **Deviation:** The takeover of the shard's standby, or the bump of the process that starts next on the host, moves the record past the action's tenure, and the gate reads that end and frees the slot, behind the host's own bump once a fresh report of the host shows the shard serving at the new tenure.

### Step 1: Stop the wave's dispatch at the controller

Beside this step: [the controller's rules](../../agents/deploy-controller.md#step-1-of-rb-emergency-stop-stop-the-waves-dispatch-at-the-controller).

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS; EMERGENCY-BYPASS while its gate holds, otherwise TWO-PERSON-REQUIRED
- **Precondition:** the entry conditions; the qualifying page is recorded with its alarm id, or `{approver}`, not
  the requester, agrees.
- **Target proof:** the controller's dispatch for `{zone_name}`, every color, with the installed wave, in flight,
  or `Halted`, `Held` or at `Done` where step 2 or step 3 of [RB-wave](RB-wave.md) or of [RB-rollback](RB-rollback.md)
  stops it or step 6 of RB-wave or step 3 of RB-rollback withholds its `Resume` for this stop, and its authorization's `until_us`, or that the gate holds none. An `until_us` that cannot be read delays no stop: record it as unknown, and stop once the controller and the zone are known. Step 2's proof of the end stays the condition of each `Abandon`. `status.json` prints an end as `gate.release.until_us` from format 11 on, under step 2's rule for the document it is taken from ([reading the reconciler status](README.md#reading-the-reconciler-status)).
  An installed wave that reads `Held` with `inventory` and holds no action in flight, which
  [RB-wave](RB-wave.md) step 4's escalation stops ahead of a directory change, is such a wave too, read with
  its authorization's `until_us`. For a wave that a `Start` or a `Rollback` sent earlier with no decision read can still install: that command, and the `until_us` of the authorization it carries.
  For a wave that [RB-wave](RB-wave.md) step 4's escalation stops ahead of a directory change: also the entries
  that step's read found and recorded, each with its host, its `entries.shard`, which the directory's shard list
  lacks, and its `entries.volume_state`.
- **Action:** stop the zone's deploy dispatch at the deployment controller, every color and not the wave's color
  alone, with `{controller_stop}`, the controller's command the operator file names: `TBD - BLOCKS EXECUTION`
  until the owner fixes the controller's contract (O-12). Under the O-12 assumption the controller then sends no further `Start`,
  `Rollback`, `Handoff`, `HostMove`, `Resume` or `Abandon` of its own for the zone and mints no new authorization, until
  step 4 lets it resume; the abandons of step 2 go out by `{controller_abandon}` alone. One other command can
  go out under the stop: a `Removed` that [RB-wave](RB-wave.md) step 8's operator sends where RB-wave step 4's
  order asks for it, under that step's Precondition, proofs and approval and by its own command path, which
  is `TBD - BLOCKS EXECUTION` (O-12). Both steps take that order on a command's decision that reads `Refused`
  with `inventory`, also where a latched halt makes the pair read `Halted`. A `Removed` admits no action; an
  accepted one can bring the gate back
  within its bound on omitted shards, and the next deploy phase can then deliver an unreleased handoff again,
  so the order queues an `Abandon` for every unreleased action ahead of that phase where the queue has a place for each, as that order states. An abandon ends its
  action and cancels no request, so one the controller sends by itself adds an action step 4 must account
  for. A stop that leaves one of those commands able to go out is no stop: escalate. Then read the controller's
  action log for every `Abandon` it sent for the zone before the stop that no earlier run of step 4 accounted for,
  under this wave's authorization or an earlier one: each is an abandoned action of step 4, since a request sent
  for an action abandoned in an earlier wave can still reach its owner. That readback is `TBD - BLOCKS EXECUTION`,
  as step 2's target proof states; until it exists the controller's own abandons cannot be listed, so step 4
  cannot let dispatch resume: keep it stopped and escalate to `{escalation_owner}`. `gate.abandoned` in
  `status.json` lists the abandons that the gate now open holds and whose request can still run, the
  controller's own among them (step 4). A gate that took the record of the gate before it lists that gate's
  abandons too, and an abandon of a gate whose record was not handed on stands in that log alone.
- **Expected invariant:** the controller sends no new renewal of the wave's authorization, and no deploy command
  of the zone leaves the controller. A `Start` or a `Rollback` of the release that the controller sent before
  the stop and whose decision is unread can still install a later authorization (`Gate::start`).
- **Timeout:** one tick.
- **Deviation:** the operator file names no stop command, or the controller keeps dispatching: escalate to
  `{escalation_owner}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** resume the controller's dispatch only after step 4's accounts for every action
  abandoned in the zone, by step 2 or by the controller itself (this step's read of its action log). While that
  read is `TBD - BLOCKS EXECUTION` the controller's own abandons are unknown: keep the dispatch stopped and
  escalate to `{escalation_owner}`, as the Action states.
- **Evidence:** the time, the authorization's `until_us` as read at the stop (step 2 reads the end on the
  authorization the gate holds), the page's alarm id or the approver, and the action ids
  of the controller's own abandons read from its log.

### Step 2: Let the authorization lapse and abandon the unreleased actions

Beside this step: [what the code does](#the-code-at-step-2).

- **Effect:** IRREVERSIBLE for the abandoned actions, HIGH-BLAST-RADIUS; EMERGENCY-BYPASS while its gate holds,
  otherwise TWO-PERSON-REQUIRED
- **Precondition:** step 1; the qualifying page is recorded with its alarm id, or `{approver}`, not the requester,
  checked the action ids. Every command the controller sent before its stop has its decision read: a command with
  no decision read still waits in the loop's queue (`ZoneLoop::command`), a later tick admits it (a `Handoff`
  needs no authorization), and its action is then no part of the list this step reads. A submission that
  `ZoneLoop::command` refused has that refusal, as the controller recorded it for that submission, in a decision's
  place; a submission with neither a recorded refusal nor a decision read is unresolved and counts as queued.
- **Target proof:** the zone's `gate` and the ids of its unreleased actions. The readback of those ids:
  `TBD - BLOCKS EXECUTION` (`gate` in `status.json` counts the unreleased actions as `gate.unreleased`, and the
  transfers among them as `gate.transfers`, and prints the id of none; the ids are in the gate's memory and the
  controller's action log). Do not abandon an action whose id and target you cannot verify.
- **Action:** read the gate's clock as `observed_us` in `status.json`, the tick's start on the loop's clock
  (`fn document` in `crates/kestrike-reconciler/src/status.rs`); the deploy phase of that tick hands the gate a
  reading of the same clock at or above it (`fn admits` in `failover/zone_loop/actuate.rs`). `observed_at_us` is
  the wall clock, in microseconds since the Unix epoch, and no input of the gate: the loop's clock counts from the
  run's start, so against an `until_us` minted on it the wall clock shows a current authorization as ended. Once
  `observed_us` reads at or above the `until_us` of the authorization the gate holds, with the decision of every
  command sent before the stop read (the Precondition), the gate admits no wave action and delivers no restart
  request of that release (`Authorization` and `fn deliverable` in `failover/rollout/gate.rs`). Where a `Start`
  or a `Rollback` of the release sent before the stop installed a later authorization (`Gate::start`), the gate holds that one, and the `until_us` step 1 recorded is not the end. A `Start` or a `Rollback` of the held release for the held color that left before the stop under an order the gate had not yet decided installs under the expiry it carries, one below the held one included (`Gate::start_head`), so the end is the expiry of the present installation, with its renewals. Where the gate holds no wave of any release, as behind a stop for a queued `Start` or `Rollback` that then read `Refused`, there is no `until_us` to wait for: the abandons go out behind the decisions of the Precondition and the readback that the gate holds no wave: from format 11 on, `gate.release` `null` beside `gate.rebuilt` true in a document taken under the rule of this field's next sentences; below format 11, `Idle` with `NoWave` in a document behind the deciding phase, with no action left to abandon, and `TBD - BLOCKS EXECUTION` under any other pair of such a document, which prints `state` and `reason` alone. From format 11 on a document prints, as
  `gate.release.until_us`, the end the gate held at the last deploy phase before the document's tick, so the
  document of the tick whose deploy phase accepts a renewal still prints the earlier end. Take the end from a
  document of the same run whose `tick` is above the tick whose deploy phase decided the last command sent
  before the stop; while that order is not shown, a printed end proves no expiry and the abandons wait. The
  document and the authorization must
  come from one run of the loop. From format 8 on a document names its run as `run.invocation`: it counts only where [RB-control-plane](RB-control-plane.md) step 1 holds it to the
  running unit, by two replies that read `active` under one `InvocationID` equal to that word. In such a document, from format 11 on, `observed_us` at or above `gate.release.until_us` proves the end: the gate holds that end against its own clock alone (`Started::current` in `failover/rollout/gate.rs`), whatever clock the controller minted
  it on. A document whose `run.invocation` reads `null` or another ID proves no expiry, and below format 11 the proof is `TBD - BLOCKS EXECUTION`. Judge the gate past the end only from a document that
  follows a deploy phase proved at or above `until_us`. The proof is the record of an accepted `ZoneLoop::actuate`
  call for a tick whose `observed_us` reads at or above `until_us`, kept by the loop's caller:
  `TBD - BLOCKS EXECUTION` (`ZoneLoop::actuate` has no production caller on this tree). The abandons below wait
  for no such proof: `observed_us` at or above the `until_us` of the authorization the gate holds, in a document
  of that authorization's run of the loop, proves the end. On a gate that took its wave at a rebuild and on which no command has installed an authorization since, the held `until_us` stands on the earlier gate's clock: the wave is lapsed from that rebuild (`Gate::parted`), and the controller's record of the rebuild's success with no install behind it, of any release or color, proves the end. A reopen over a latched halt leaves the wave's lapse as the gate it replaces held it (`Gate::succeeding`): a wave which that gate installed itself stays unlapsed and takes the first proof, and a wave lapsed at an earlier rebuild stays lapsed from that rebuild, which no later rebuild behind a reopen replaces. A new gate that holds no authorization has no end
  to prove: the `Abandon` of an action that a rebuild restored there goes out only on the proof that step 4's
  Timeout states for such a gate, and stays unsent without it. The gate
  reads `Held` with reason `Authorization` only when nothing earlier masks it: a latched `Halted`, another `Held`
  reason or `Done` can show instead; do not send `Resume` to reveal the reason. If neither proof
  shows the end, and no readback shows that the gate holds no wave, keep dispatch stopped and escalate. Then, and not before, send `Abandon { id }` for each
  unreleased action, or, on a gate that entered for the `Abandon` of [RB-wave](RB-wave.md) step 5 and for no other stop, for each restart that step's reads name and for no other, through the controller's command path (`{controller_abandon}`; the path into
  `ZoneLoop::command` has no production caller on this tree: `TBD - BLOCKS EXECUTION`): an abandon under a current
  authorization ends its action, and the wave can fill the action's slot again once a tick reads an end of its request. A request already sent for an abandoned action may still
  reach its owner and start its exit; [step 4](#step-4-account-for-each-abandoned-action-then-decide-the-way-forward)
  keeps the zone's dispatch stopped until that is ruled out.
- **Expected invariant:** no wave admission after the authorization's end. **Limit:** no command of the gate stops
  admissions sooner than the authorization's end, an `Abandon` of the release's canary excepted, behind which the
  release admits no further action in the zone (Rollback or roll-forward), so the stop is as fast as the controller is and no faster than
  the authorization's remaining life. The operator's zone hold stops the gate's admissions and sends from the tick
  that admits it and withholds each new attach of the zone as well; it is set by [RB-zone-hold](RB-zone-hold.md)
  under that runbook's approvals and is no step of this one, but for the clear of a return's hold, which [RB-rollback](RB-rollback.md) step 2 places behind this step's end and its accepted abandons, ahead of step 4. A `Handoff` command needs no authorization, and an unreleased transfer keeps
  its deliveries; step 1 keeps the controller from sending new ones, and its abandon here drops it.
- **Timeout:** the remaining life of the authorization the gate holds plus one tick, for a document whose
  `observed_us` reads at or above that `until_us`; then one tick for the deploy phase that decides the abandons
  (`ZoneLoop::command` queues a command and the next deploy phase takes the queue,
  `failover/zone_loop/deploy.rs`), and one more for each repeat of the list read. On a gate that step 4's
  Timeout proves to hold no authorization, the first of those waits is one tick. An `Abandon` that `ZoneLoop::command` refuses was never queued, and its resend meets the queue as it then stands: `Closed` until a deploy phase opens, and `Full` until the next deploy phase takes the queue.
  A submission that is unresolved is bounded by the first wait of this field. A submission still unresolved when that first wait ends has passed its
  bound and goes to the Deviation. The first wait has a largest value: the remaining life of an authorization is at most `{wave_authorization_us}` ([RB-wave](RB-wave.md), wave values), the longest life in the bounds of the deploy phase that accepted it, since the gate refuses `authorization` an end further above its clock than that (`Gate::start_head` in `failover/rollout/gate.rs`). On a gate that took its wave at a rebuild and on which no command has installed an authorization since, the held authorization is lapsed: its `until_us` stands on the earlier gate's clock and is compared with no `observed_us`, the gate admits and delivers no restart of that wave, and this wait is zero once the decision of every command sent before the stop is read. The controller's record of that rebuild and of each command decided since shows the lapse, the published `gate` does not, and where the record cannot show it, keep dispatch stopped and escalate.
- **Deviation:** an action is admitted after the authorization's end: escalate, whatever the action. One rule
  covers a restart of the release, the transfer of a `Handoff` command and the gate's one retry of a handoff that
  resumed in place. The retry is no failure of the stop: past the end the gate admits a handoff again, never a
  restart, and this step abandons it. But no reading of this step excuses it.
  `{escalation_owner}` closes the escalation where the admitted action is the retry: a transfer with `retry` 1 and
  the host, shard and target of a handoff on this step's list, under a new id (`Gate::retry` in
  `failover/rollout/gate.rs`). An admission shows in two places. `Admitting` shows one only in a document that
  follows a deploy phase proved at or above `until_us`, as the Action proves one. Without the proof it can be the
  outcome of a phase before the end and shows nothing either way: where the proof cannot be had, escalate. A
  `Handoff` command's admission reads no `Admitting` by itself: `Gate::tick` takes the commands ahead of
  `Gate::advance`, whose state the document shows (`failover/rollout/gate.rs`). It shows as an action on the list
  whose `admitted_us` reads at or above `until_us`, and it means that the controller sent a command after its stop
  or that the Precondition left one undecided. For a wave lapsed at a rebuild the end is that rebuild, and
  `admitted_us` is compared with no `until_us`, which stands on the earlier gate's clock: an action that the
  controller's record shows admitted by a deploy phase behind the rebuild is one admitted after the end. Abandon each action admitted after the end with the list's rest
  (Retry or reconcile); the abandon does not replace the escalation.
  A submission the controller sent before its stop is still unresolved when the Timeout's first wait ends, with
  neither a recorded refusal nor a decision read: the Precondition does not hold. Keep the controller's stop and
  send no `Abandon`: a queued `Start` or `Rollback` of the release can still install a later authorization
  (`Gate::start`), under which the wave admits again once a tick reads an end of an abandoned action's request, and a queued `Handoff` can still
  be admitted, with its action no part of the list this step read. Escalate to `{escalation_owner}` with the
  submission, its command and the documents read. The decision of a queued command reaches the controller
  through the loop's caller (`ZoneLoop::deployed`), which has no production caller on this tree:
  `TBD - BLOCKS EXECUTION`. Until that readback exists, a submission for which the controller recorded no
  refusal stays unresolved, and this branch takes it.
  An `Abandon`'s decision reads `Refused` with `inventory`: the tick was refused whole at the gate's bound on
  omitted shards (`Gate::refuse`), and the abandon released nothing. Do not repeat it as it stands: follow
  [RB-wave](RB-wave.md) step 4's order for that cause, which says when the next `Abandon` goes out. That step
  takes the decision as its precondition whatever `gate.state` reads.
- **Retry or reconcile:** an `Abandon` is idempotent by action identity; repeat it for an action still listed.
  After the abandons, read the list again: an action admitted since the first reading is abandoned like the
  others. A restart that the Action leaves to its evidence stays on the list and gets no `Abandon`. An `Abandon` whose decision reads `Refused` with `rebuilding` released nothing: keep dispatch stopped, let the rebuild end under [RB-wave](RB-wave.md) step 3, read the logged action's id against the rebuilt gate (the Target proof), and only then send the `Abandon` again.
- **Rollback or roll-forward:** none for the abandoned actions. An abandoned canary stays its release's canary, so
  the release admits no further action in the zone; a `Start` or `Rollback` of another release id, with a new
  authorization, goes forward after step 4 ([RB-rollback](RB-rollback.md)), sent as step 4's action states.
- **Evidence:** the documents, the decision of each command sent before the stop, the `until_us` of the authorization the gate held, against which `observed_us` was read, the proof that the document read came from that authorization's run of the loop or that none could be had, or for a wave lapsed at a rebuild the controller's record of that rebuild and of the decision of each command sent since, the abandoned ids, and the page's alarm id or the approver.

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

Beside this step: [what the code does](#the-code-at-step-4).

- **Effect:** READ-ONLY
- **Precondition:** steps 1 and 2, whether or not step 3 ran; the controller's dispatch is still stopped for the
  whole zone, every color included: it sends no `Start`, `Rollback`, `Handoff`, `HostMove`, `Resume` or `Abandon` of its own
  and mints no new authorization, as step 1 requires of the stop.
- **Target proof:** for each action abandoned in the zone, by step 2 or by the controller before step 1's stop (the
  ids step 1 read from the controller's action log), the operation id the `Abandon` released (the retry's id
  where a retry had replaced the action), its owner host, its shard and its `(g, E)`; and the hosts in flight, from
  their `entries.exit.status`. `gate.abandoned` in `status.json`, from format 11 on, prints those for each abandon
  that the gate holds and whose request can still run: its `id`, `host`, `shard`, `generation` and `attempts`,
  with `exiting`, whether a fresh report of that host shows the operation's exit in progress
  ([reading the reconciler status](README.md#reading-the-reconciler-status)). The list holds the abandons of
  the gate that published it and of each gate whose record it took, at most 32 with the rest counted in
  `gate.abandoned_omitted`; an abandon of a gate whose record was not handed on reads from the controller's
  action log alone (step 1).
- **Action:** keep the dispatch stopped and read, for each abandoned action of the target proof, the controller's
  own included, until one of these shows. The gate lists an operation in `gate.abandoned` until one of its
  ticks reads an end of the operation's request ([RB-wave](RB-wave.md), POSITIVE-RELEASE), and no later tick
  lists it again: an operation's absence is that tick's reading of an end, a prompt for the reads
  below and no proof by itself, and `exiting` false or `null` shows nothing of a copy still in transit. The
  proofs:
  1. its owner's report names that operation id in `entries.exit.operation` with a status `resumed-*`
     ([reading a host report](README.md#reading-a-host-report)): the tenure took the request and ended it in
     place, and a later copy of the operation is a repeat that starts nothing (`Ledger::admit` in
     `failover/planned/request.rs`);
  2. a shard-record read issued now ([reading a store record](README.md#reading-a-store-record)) names a tenure
     later than the action's, a higher generation or the same generation at a higher attempt counter, and the
     host that record names owner reports the shard serving at the record's tenure in a report issued after the
     read, in its owner entry for the action's shard and the record's active volume, whose `entries.phase` reads
     neither `held` nor `parked` with nothing withheld and no refusal: a restart or transfer the request started has
     finished, or a takeover has committed, and no copy withdraws a tenure the record has left
     (`Planned::refusal` in `failover/planned/machine.rs`);
  3. the owner's instance reads terminated, or stopped with hibernation ruled out, by the instance proof of
     [RB-wave](RB-wave.md) step 7.

  The gate reads an end of each abandoned action's request for itself and keeps the action's host in its flight until then ([RB-wave](RB-wave.md), POSITIVE-RELEASE and OUTLIVED): the `resumed-*` of proof 1, a record past the action's tenure that names another owner, or that names the action's host once a fresh report of that host shows the shard serving at the record's tenure, the directory's retirement of the host, or, where the directory omits the action's shard, the host's terminated instance in the tick's instance listing once the loop reads the host lost. Each tick's outcome lists the abandoned actions whose end it has not read, each with its host and its id (`TickOutcome::abandoned`, read through `ZoneLoop::deployed`): that readback is `TBD - BLOCKS EXECUTION`, as each read of that outcome is. While an action stands in that list the loop sends its owner a transfer request whose target is the owner itself, in the deploy phase that decides the `Abandon` and then once a resend interval, while the shard's record reads the action's tenure under its host and no entry of the owner's held report for the shard names the request's operation (`ZoneLoop::deploy` and `Deploy::resend` in `failover/zone_loop/deploy.rs`). The send needs no command and no authorization, so it goes on under the controller's stop, under a latched halt and under a hold. No copy leaves where no deploy phase runs over a zone view, which is while the loop's actuation is stopped, while the deploy phase is closed and on a tick whose zone view is unread; on a tick that reads no record of the shard at the action's tenure; and in the rebuild wait of a gate that a reopen over no halt made new, which holds no row until its rebuild takes the handed record. A later deploy phase sends again once none of these holds and the interval has passed. The owner resumes that request in place, and its `resumed-*` in the owner's entry for the action's shard at the action's tenure ends the wait as proof 1 does: the tenure bound it above every copy of the abandoned request, and each such copy then reads `LowSequence` and starts nothing (`Ledger::admit`). The report names that request by an operation the gate derives from the abandoned action's id (`cancel_identity` in `failover/rollout/gate.rs`): the readback of that operation is `TBD - BLOCKS EXECUTION`, and until it exists this reading is the gate's alone. An action that stands in the gate's list no more shows that the gate holds no slot for it and names no cause, so it is no proof of this step: each proof above is read for itself.

  Under any other status (`received`, `draining`, `withdrawn`, `waiting`, `exited`, `overtaken`, `restarting-*`) the request
  is running, has moved the record or, under `overtaken`, lost it to another writer, and gives no proof 1: wait for 1 or 2, or obtain proof 3, which for a transfer
  counts only with the write read below. Elapsed time is no proof: a request's deadline counts from
  its receipt. For an abandoned transfer, the proof also accounts for the transfer write its former owner may have
  submitted, as [RB-wave](RB-wave.md) step 7 states for its own proofs: the `resumed-*` report of proof 1 above ends
  the request in place before its withdrawal and so before any transfer write, and the record of proof 2 above, at
  a tenure later than the action's (a higher generation, or the same generation at a higher attempt counter),
  shows that the write can no longer commit, since it is
  an exact-version compare-and-swap on the record version its certify committed at the action's `(g, E)` and every
  later write raises that version. A record at or below the action's tenure is no proof. The instance read of
  proof 3 above, RB-wave step 7's proof 1, counts for a
  transfer only together with a shard-record read issued after it that names a tenure later than the action's,
  or with the owner's report naming the operation id with
  `restarting-transfer-refused`: the instance's state shows nothing of a write already in transit to the store.
  Each report read of an operation id in these proofs, `resumed-*` and `restarting-transfer-refused` alike, counts
  only from the
  former owner's entry for the action's shard whose `entries.tenure` stands at the action's tenure, `(g, 2E)` for
  the action's `(g, E)`; the same id on
  another shard's entry or at another tenure is no proof. The report read of proof 2 above names no operation id:
  it counts from the entry for the action's shard of the host its record names owner, at that record's tenure.
  Where step 2 left restarts to their evidence, go back to [RB-wave](RB-wave.md) step 5 for them, and choose behind their end.
  Then choose: a new wave of another release id, or a rollback ([RB-rollback](RB-rollback.md)). A
  `Start` of the same release with a new authorization continues the stopped wave only when no action was
  abandoned in the zone, by step 2 or by the controller, its canary included, after a `Resume` if the gate is
  halted ([RB-wave](RB-wave.md) step 6): the wave
  proposes an abandoned shard again only once its record moves to a new tenure.
  Whichever is chosen, send each `Start` through [RB-wave](RB-wave.md) step 2 and each `Rollback` through
  [RB-rollback](RB-rollback.md) step 2: each of those Actions makes its pre-send checks ahead of the send, of
  the release's format comparison record, of the current deployment and of the list of the builds
  that ran against `{store_table}` and the list of the builds that attached a device of the zone, with the format of each shard record, and withholds
  the send where a check fails or a stop holds. A `Resume` of an installed wave goes behind RB-wave step 6's
  two checks and its read of the same two lists and of the shard records. A `Start` that renews a held rollback release on a gate that took its wave at a rebuild goes through RB-rollback step 2 as well, whose precondition takes it by the held release and not by the command.
- **Expected invariant:** every in-flight action ends by its evidence or an `Abandon`, and no deploy command is
  sent in the zone while an abandoned action's request can still withdraw its owner or an abandoned transfer's
  write can still commit. The gate keeps each abandoned action's host out of every admission until a tick reads an end of its request, and would accept
  a command for another host after the abandons: the controller's stop is the hold for the zone.
- **Timeout:** none for the three proofs. The bound on a copy that never arrives: `TBD - BLOCKS EXECUTION` (no
  production request transport exists on this tree; `RequestSink` in `failover/zone_loop/sources.rs`).
  [RB-activation](RB-activation.md#step-7-a-planned-request-in-transit-has-a-bound) keeps the production gate
  closed until one is stated. Once stated, that bound ends one wait alone: the wait for a copy that reached no
  owner, read from the owner's entry for the action's shard and volume at the action's tenure, built from a
  status the owner published after the bound has passed, that shows no mark of the operation and is no
  diagnostic entry of a held restart. Such an entry carries the tenure of the shard record its refusal names:
  ahead of a bump the restart saw commit, the record it read, whose tenure names no session of the held
  incarnation and can equal the action's, and behind one, the record that bump wrote, whose tenure the held
  incarnation never served under. On neither side does it show that the owner took a turn. A report with no entry for the
  shard at that tenure,
  and an entry whose exit names another operation, show nothing of this one: an entry holds its owner's last
  exit request alone (`Exit` in `failover/report.rs`). A report sealed
  after the bound can carry a status published ahead of it, so the seal's time does not give that reading, and
  the read that does is `TBD - BLOCKS EXECUTION`
  ([RB-activation](RB-activation.md#step-7-a-planned-request-in-transit-has-a-bound)): until it exists, and
  wherever the entry's session is unread, the three
  proofs alone end the wait.
  The bound counts from the last copy of the operation that a loop can still send. A deploy phase sends a copy
  of an action only while its gate holds the action unreleased, with the shard record at the action's tenure
  and no entry of the owner for the action's shard at that tenure naming the operation (`ZoneLoop::deploy` and `Deploy::resend` in
  `failover/zone_loop/deploy.rs`). `Gate::tick` takes a queued `Abandon` ahead of that phase's sends, so the
  phase whose decision of the `Abandon` reads `Accepted` and each later phase of that gate send none; a
  `Refused` decision releases nothing and starts no bound. A rebuild that takes a controller's log that still counts the action in flight, and no handover that holds its row abandoned, on a gate without that row, makes it unreleased again (`Gate::rebuild`), and so does a rebuild that takes a handover read ahead of that `Abandon` and leaves the action's row unreleased, which the rebuild of a record from a reopen's rebuild wait under a log that leaves the action out does not ([RB-wave](RB-wave.md) step 3): the action returns to step 2 for a new `Abandon`, and its copies can leave
  again, a restored first copy that waits behind a hold among them. A new gate, a successor's or that of a
  reopen over a gate with no halt, whose rebuild took no wave with a handover holds no wave and no
  authorization until a `Start` or a `Rollback` is decided `Accepted` on it (`Gate::rebuild` installs a wave
  from a handover alone): step 2's expiry proof has no `until_us` to read
  there, and such a gate admits no wave action and delivers no restart request. The new `Abandon` goes out on
  it only on a positive proof from the controller's record: the gate is such a new gate, and each `Start` and
  `Rollback` that the controller passed to `ZoneLoop::command` and that can have reached it, one carried in
  the queue across the reopen included, has a recorded decision other than `Accepted` or a recorded refusal of
  its enqueue. A missing entry counts as unknown, and the read of a command's decision is
  `TBD - BLOCKS EXECUTION`: where the record cannot give that proof, keep the stop, send no `Abandon` and
  escalate to `{escalation_owner}`. A new gate that took its wave at its rebuild holds that wave lapsed and
  takes step 2's proof for such a gate. A gate that a reopen over a latched halt kept holds its earlier wave and
  authorization, behind a `Resume` as well, and takes step 2's expiry proof. The bound therefore starts at the tick
  whose decision of the `Abandon` reads `Accepted` on the last gate that held the action unreleased, and only
  once the controller's log holds the action no longer and its record holds a handover read behind that `Abandon` (`ZoneLoop::handover`), so that no rebuild can restore it. That tick is a
  reading of the loop's clock in one run of the reconciler, and the owner publishes its status on its own
  clock: the read that applies the bound orders the two, by a stated bound on their offset that is added to
  the transit bound or by readings of one clock. The read of that start, the `Accepted` decision's tick, the
  controller's log and that ordering, is `TBD - BLOCKS EXECUTION`
  with the readbacks of step 2's target proof, and the wait ends by the bound only once that read exists too.
  An action whose owner's report shows the request taken, and an abandoned transfer whose write may be
  submitted, stay held to the three proofs and to the read of the write past the bound.
- **Deviation:** an abandoned action shows none of the three, or an abandoned transfer shows proof 3 with no read
  that accounts for its write. A request the gate never sent and a copy its owner
  refused leave no mark on a report, so they read the same as a copy still in transit: keep the dispatch stopped
  and escalate to `{escalation_owner}`. A tenure that holds 64 accepted operations (`OPERATIONS_MAX`) binds the loop's request `Full`: the refusal raises the tenure's sequence mark, so every earlier copy then reads `LowSequence`, and no report shows it, so the gate keeps the slot and lists the action. An owner that reports while the transport brings it no copy shows no mark either. For both, the step that ends the wait is the stop of the owner's instance, which `{escalation_owner}` decides: IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED, and `TBD - BLOCKS EXECUTION` (no runbook on this tree stops the instance of a serving owner). A planned move of the shard cannot be that step: its request meets the same ledger, which refuses it `Full` too. A stopped instance runs nothing, which is proof 3 once hibernation is ruled out.
- **Retry or reconcile:** read again; each proof is a read.
- **Rollback or roll-forward:** as chosen.
- **Evidence:** each abandoned operation id with its proof and the time of its read, for each report read the
  entry's `entries.shard` and `entries.tenure` with the report's boot and sequence, for a transfer under proof 3
  the read that shows its former owner's transfer write committed, refused or fenced, the person who holds the
  controller's stop, and the choice.
