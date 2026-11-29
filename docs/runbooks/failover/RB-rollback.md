# RB-rollback: rollback and rollback refusal

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 8 |
| Status | DRAFT |
| Outcome | A compatible earlier artifact is deployed by a forward wave; or step 1's comparison fails and the procedure ends there, with the current artifact in place and no command sent; or the gate refuses an incompatible format set and the procedure ends before any host restarts. |
| Applies to / excludes | A return of one zone and color to a retained earlier artifact. Excludes a stop now ([RB-emergency-stop](RB-emergency-stop.md)). |
| Entry conditions | A retained earlier artifact with its declared format set; a halted or finished wave, or an operator's decision to return; after an emergency stop, a proof for each action it abandoned ([RB-emergency-stop](RB-emergency-stop.md) step 4). |
| Global abort | The gate refuses the rollback (its decision reads `Refused` with `digest` or `incompatible`): the procedure ends. A step would restart hosts outside the gate, restart the fleet cold or rewind a counter. |
| Required access | As [RB-wave](RB-wave.md). The command that prints a build's declared format set, which step 1 compares, and its access: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}` requests; `{approver}` approves. |
| Highest effect and overlays | REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED (step 2) |
| Execution ownership | `{oncall}` executes through the controller; `{approver}` observes. |
| Verification | `gate.state` reads `done` with every host of the wave reporting the earlier artifact's digest; or step 1's recorded comparison shows a family that fails in a direction, and no rollback command was sent; or the rollback command's decision reads `Refused` with `digest` or `incompatible` and no host restarted. The command's decision is not in the published `gate`; the surface that prints it: `TBD - BLOCKS EXECUTION`. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned rollback; `wave-halted` through the deploy guide `RB-route-deploy`. |
| Evidence | The artifact digests, both format sets, the gate's documents, in `{evidence_store}`. |

## What the code does

A rollback is a forward wave whose target is a retained earlier artifact (`Command::Rollback` in
`failover/rollout/gate.rs`); it clears a latched halt. The gate admits it only when each build reads every format
version the other writes over each build's `FormatSet` (`rollout::compatible` in `failover/rollout/formats.rs`),
checked against the target and every digest a fresh zone host reports. An incompatible set is refused before any
restart is admitted: the command's decision reads `Refused(Incompatible)`, or `Refused(Digest)` for a missing set.
The refusal changes no gate state, so a latched halt stays latched. The check compares version numbers only, so
it admits builds whose ranges match even where a layout changed under an unchanged version.

A rollback rewinds nothing: each restart bumps `E`, and the store client's watermark refuses a lower version,
`(g, E)` or page fence (`storage/store/watermark.rs`). Attempt counters, record versions, coverage fences and
generations only rise across it.

### Step 1: Compare the format sets

- **Effect:** READ-ONLY
- **Precondition:** the earlier artifact's declared format set and the digests the zone's hosts report.
- **Target proof:** the artifact digest and the zone and color.
- **Action:** compare the earlier artifact's set with the set of every digest a fresh host of the zone reports,
  in both directions and family by family: the earlier artifact reads every version each present build writes,
  and each present build reads every version the earlier artifact writes (`rollout::compatible`; `Family` in
  `failover/rollout/formats.rs`: shard record, volume record, coverage page, census, receipt, host record,
  activation, record header, recovery block, watermark, assignment, frame, clock contract, mappings, link, report,
  status, request, heartbeat, probe, attachment era). The comparison tool: `TBD - BLOCKS EXECUTION` (no production
  command prints a build's format set).
- **Expected invariant:** each build reads every version the other writes, in every family, against every
  reported digest.
- **Timeout:** none.
- **Deviation:** a host of the zone has no fresh report, so its digest is not compared here: the gate holds the wave
  `stale` while a zone host's build is unknown (`rebuilding` while a host of the zone has sent no report), and halts
  `digest` or `incompatible` once that host's report shows a build the release lacks or cannot read
  (`Gate::advance`, `Gate::halt_input`), so no restart is admitted on the missing comparison. A family fails in
  either direction: the gate will refuse; the procedure ends here with the current artifact in place. The one
  exception is [the rehearsal](#rehearsal-game-day-gd-13), which goes on to step 2 to observe that refusal.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** roll forward to a newer compatible artifact instead.
- **Evidence:** the comparison.

### Step 2: Submit the rollback

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step 1; `{approver}` agrees; the controller's authorization for this release; every unreleased
  restart of another release and every unreleased handoff reads verified or was abandoned
  ([RB-wave](RB-wave.md) step 7), since the gate refuses the rollback `busy` while one stands. A restart of this
  release may stand.
- **Target proof:** the release names the earlier artifact's digest and format set.
- **Action:** `TBD - BLOCKS EXECUTION`. The rollback is `Command::Rollback { release, authorization }` through
  `ZoneLoop::command`.
- **Expected invariant:** the command's decision reads `Refused` with `digest` or `incompatible` and nothing is
  admitted, or it is accepted and `gate.state` reads `admitting`.
- **Timeout:** two ticks.
- **Deviation:** `Refused` with `digest` or `incompatible`: **the procedure ends**. No host restarts; do not
  restart hosts by hand. `Refused` with `busy`: an unreleased action is not a restart of this release. It is a
  restart of another release or a handoff, which belongs to no release; release it on its
  evidence or by an approved `Abandon`, then send the rollback again; for a live host whose action will not verify,
  the target proof of that abandon reads `TBD - BLOCKS EXECUTION`. `Refused` with `authorization`, `rebuilding`,
  `store` or `order`: the gate and any latched halt are unchanged; correct the named input and send again. Only an
  accepted rollback clears the halt.
- **Retry or reconcile:** a lost reply: the readback of the command's decision is `TBD - BLOCKS EXECUTION` (the
  published `gate` holds only `state` and `reason`); send the rollback again only once that readback shows it
  neither applied nor remains queued.
- **Rollback or roll-forward:** none needed after a refusal.
- **Evidence:** the documents.

### Step 3: Run it as a wave

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS
- **Precondition:** step 2 admitted.
- **Target proof:** as [RB-wave](RB-wave.md) step 3.
- **Action:** follow [RB-wave](RB-wave.md) from step 3.
- **Expected invariant:** no generation, attempt or fence goes back; no volume is created.
- **Timeout:** as that runbook.
- **Deviation:** as that runbook.
- **Retry or reconcile:** as that runbook.
- **Rollback or roll-forward:** roll forward.
- **Evidence:** as that runbook.

## Rehearsal (game day GD-13)

GD-13 submits two rollbacks: first one whose artifact cannot read the present formats, then a compatible one. For
the first, step 1's comparison is the drill's reach: it shows the family and the direction that fail. The drill
then goes on to step 2 on purpose, under step 2's approvals, to observe the gate's own decision,
`Refused(Incompatible)`. That submission is safe to make: the gate checks the format sets before it installs the
release, so the refusal admits nothing, no host restarts, and the gate's state, a latched halt included, stays as
it was (`Gate::start` in `failover/rollout/gate.rs`). Step 2's deviation then ends the procedure for that
artifact. The second, compatible artifact runs steps 1 to 3 as written. Outside this drill an operator never
submits an artifact that step 1 shows incompatible.
