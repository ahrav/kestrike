# RB-zone-hold: set or clear the operator zone hold

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 47 |
| Status | DRAFT |
| Outcome | The zone's reconciler starts no new attach and runs no replacement step past the correlated hold's write and the mark of a lost disk that one host reaches while the hold is set, and its deploy gate admits no planned restart, handoff or host move; once it is cleared the hold stops none of them. A run that cannot read back its claim on an inherited hold at step 1 leaves the hold set, releases the lock and stops. A run of RB-zone-return records its claim at step 1 under its own hold as well, ahead of any write of the flag; where it cannot read that claim back there, it writes no flag, leaves the hold as read, releases the lock, stops and starts no host. |
| Applies to / excludes | The directory's `zone_hold` flag of one zone. Excludes the zone host hold, which the loop computes from host verdicts. |
| Entry conditions | A zone event in which new attaches or replacements would add risk, a return decided under an installed wave ([RB-rollback](RB-rollback.md) step 2), an installed wave or rollback that can still admit restarts past [RB-wave](RB-wave.md)'s rule on `{wave_hosts}` and the unhealthy hosts, or whose unhealthy hosts cannot be counted, or its end. |
| Global abort | The directory file holds other edits than the flag and the version. |
| Required access | `{directory_file}` and the zone's directory lock `{directory_lock}` on `{reconciler_host}`; `{evidence_store}` to read the runs' Evidence for the reason and the setter of a hold read under the lock, and to write this run's claim and, at completion or rollback, its end if it relies on an inherited hold or is a run of RB-zone-return, which writes its claim under its own hold as well (step 1), and the abandonment record of such a run as step 1 states it, for which its two persons hold that lock and use that step's searches, with a search under the lock by its execution's name at any `version` ahead of its first claim, and a search by `zone` and directory `version` to read that claim back under the lock and to read other runs' Evidence ahead of a clear (step 1); ahead of a clear two such searches: one for the runs that relied on this hold, from the start that step 1 gives it, and one for the claims of runs of RB-zone-return, which starts at the `version` of a checkpoint of those claims, which the two persons write there under that lock in a holding that serves nothing else, and covers every `version` through it; where checkpoints count in the zone, as step 1's Action states it, the hold stays set without one that stands, and where none counts in the zone, none is written and that search starts at the lowest `version` possible for the zone and uses no first list; for a checkpoint, a search under that lock by the name of each checkpoint on which it rests, for a record that one is contradicted, the record that the site keeps of each change of `{reconciler_host}`, `{directory_file}`, `{directory_lock}` and `{state_dir}` of the zone, to read it and to enter there a contradiction whose record in that store was not read back, and the way in which the operator file has the zone's last checkpoint found (step 1); the hold stays set as well while that Evidence of other runs shows one of those runs, whichever kind of hold its claim was recorded under, to have recorded neither completion nor rollback, nor its abandonment, as step 1's Action states (step 1); where the operator file does not state the properties that step 1's Action asks of that store and of its search, the search cannot be completed and the pass leaves the flag as read; `{evidence_store_wait}` for the sum of that step's operations in that store under the lock, and by itself for those of each holding that writes a checkpoint alone; `{state_dir}`; the state and `InvocationID` of the unit `kestrike-reconciler` on `{reconciler_host}`, read by the command of step 2's check (steps 1 and 2); `{store_read_role}` for step 2's record reads; for a clear beside a `Replacing` row, `{ec2_read_role}` for the state of its volume, `{config}` for `replacements_inflight_max`, and root on `{reconciler_host}` for the read of which build runs; `{report_viewer}` for step 2's read of an owner's last host report (the file that holds that report is `TBD - BLOCKS EXECUTION`); the hand-over of the two lines of step 1's `install` to the controller of an installed wave (`TBD - BLOCKS EXECUTION`). The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` and `{approver}` |
| Highest effect and overlays | REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED |
| Execution ownership | `{oncall}` executes; `{approver}` observes. |
| Verification | `holds.operator` in `status.json` reads the value set, except at these step 1 stops. On a failed claim read-back under an inherited hold the pass read `true`; on a return's failed own-hold claim read-back it read its own hold or `false`. A return stopped by its execution's name or the search by name before the claim write, other than past `{evidence_store_wait}`, wrote no claim on that pass. At each stop the pass wrote no flag, left the hold as read and released the lock. For a return verify no host start while stopped. On `false` the pass provided no operator hold; verify the two persons' telling to the return's escalation owner after release from the record step 1 requires with the next write the store takes. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned action; step 2 of [RB-rollback](RB-rollback.md), for a return decided under an installed wave; the rule on `{wave_hosts}` in [RB-wave](RB-wave.md), for a wave that still admits; the standby-capacity row `fresh-held-operator` reads a fresh need under the hold. |
| Evidence | Both directory versions and the documents after them, and for each run the hold's value as read, the reason recorded for it and whether the run changed it, and for a run that relies on an inherited hold, that the run relies on the hold from that read on and the run's end (step 1), in `{evidence_store}`. A run that relies on an inherited hold records its claim there by `zone` and directory `version` at its read, giving the time of that read under the lock and naming its execution. A run of RB-zone-return records its claim there in that way under its own hold as well, with that the return's work is outstanding under its own hold in the place of reliance, and it records its end (step 1). Step 1's Action gives every such run the execution's name and the search by that name ahead of each first claim, has the claim, under either kind of hold, keep the hold set at another run's clear until one of the three dispositions that the Action names is recorded for that execution, and keeps its exception for a run that wrote no claim on any pass, for a run of RB-zone-return, only while no pass of it has written a claim. For the claim, its read-back, the run's end, the abandonment record and the search ahead of a clear, each run uses the directory file's `zone` number, read with `version` under the lock. The two persons of an abandonment write that record and read it back in one holding of that lock, as step 1 states, and take its `zone` and `version` from the claim or the record of going on that their search returns; a run's record of going on is recorded there as its claim is. |

## What the code does

Under the operator hold the plan withholds `RecordAttach`, `Attach` and reservations that need a new attach, and
runs a `Replace` only when its one write is the correlated hold or the mark of a judged tenure (HOLDS in
`failover/zone_loop/plan.rs`). That mark is the claim of `Reconciler::claim` for a shard whose disk one host reaches:
the receipt opened with the judged tenure, or the mark written again on a receipt that stands. The hold lets it through
because its evidence can leave the provider's listing within an hour: the shard keeps its place and goes on from the
receipt once the hold clears. Under the hold no disk is taken, and the shard record keeps its content
([RB-retirement](RB-retirement.md#a-single-reach-shard)). The other
steps continue: the reservation of a host with a live attach, the designation, the reclaim steps (end, detach,
release) with one exception, the census release and the retirement of a displaced volume
(`failover/zone_loop/replace.rs`). The exception is the end that frees a slot of a full volume (three live
attaches, `MAX_ATTACHED`) for a candidate's new attach: the plan withholds it under the operator hold and under
the zone host hold (`Zone::crowded` in `failover/zone_loop/plan.rs`), since it serves an attach the hold
withholds. The end of an attach whose host, outside the owner and standby roles, reads lost, is draining or
retired, or holds a stuck entry (`Zone::ends`; an attach whose enrolled pair the record holds once the record's owner
serves, `end_deferred`), and the detach and release of an ended entry (`Zone::unwinds`),
run under the hold.

A shard with a fresh need waits where the candidate the plan chooses needs a new attach, and where a reserved host
still needs its `RecordAttach` or `Attach`. Where such a shard holds no census entry and the census is at its cap,
it waits on the census as well: under either hold the plan does not count its need as one the census alone stops,
and so withholds no standby re-reservation to free an entry for it (FRESH-FIRST, `Zone::admit` in
`failover/zone_loop/plan.rs`). Under the hold a fresh need still gets its reservation when that candidate
already holds a live attach entry of the active volume, which `Zone::choose` ranks ahead of a host that needs a
new one, and its designation once that entry's pair is enrolled. `fresh-held-operator` reads `zones.needs.fresh`
while the hold is set: the count holds every shard the tick read whose need is fresh, less one with an unheld receipt of a later generation that awaits its flip, or stands at a later attempt than its first, beside a named standby whose latest entry of the active volume reads ended (`attempt_serves` in `failover/zone_loop/plan.rs`), whether or not the hold is
what stops that shard (step 2). On a failed or refused directory read the loop keeps the last admitted directory's
hold.

The deploy gate reads the hold of the directory its tick admitted. While it is set the gate admits no restart,
handoff or host move and sends no copy of a request it admitted. `holds.operator` in `status.json`, beside a
`directory_version` that is not null, shows the flag, and `gate` shows what a deploy phase read. `gate` reads null
while the loop holds no deploy phase, and the reconciler service of this tree opens none: a null `gate` shows
neither a hold that failed nor a clear. With a phase open, `gate` is the loop's cached outcome: that of the
last deploy phase that ran, the hold or the latched halt that a survey which was not whole puts in its place, or
`Held` with `Rebuilding` while the open phase has run none. So a document that shows the flag set can still
carry an earlier pair, for as long as no deploy phase runs, and so can a document behind a clear. A document
behind a deploy phase that read the hold reads `Held`
with `OperatorHold`, the label `operator-hold` of [RB-wave](RB-wave.md) step 4, unless a halt, the rebuild wait,
a tick refused whole at the bound of the kept owners (`Inventory`) or an earlier hold (warm-up, store, listings)
stands in front. The decision
of a `Rollback` reads no hold: one
that the gate installs under the hold restarts nothing until a tick reads the hold clear, so a rollback's restarts
wait for the clear, which follows step 1's rules: a hold whose reason is unresolved, or on which another run relies,
stays set. A `Rollback` that the gate decided under the hold is not sent a second time for the clear: the installed wave goes on by itself, the same command under the same order reads its first answer and changes nothing, and a new `Rollback` takes a new order ([RB-wave](RB-wave.md), ORDERED). A hold set
while the gate holds an unreleased action withholds each copy that the gate has yet to send. An action with no copy out spends none of its progress bound under it; one with a copy out that stays unverified, and that the gate has not read resumed in place, halts the gate once a tick reads its age past the bound, which a tick refused whole does not read ([RB-wave](RB-wave.md) step 4). Two actions with no copy out spend it all the same: one whose count began ahead of the hold, as where a check of its own withheld its copy first, and one that a gate took from the controller's log with no record, whose count runs from that rebuild. The gate can then halt `progress-unverified` under the hold ([RB-wave](RB-wave.md) step 5). That halt is no ground for a clear, which step 1 decides on the hold's own reason. A first attempt that the gate read resumed in place stands outside that bound: it waits for its one retry, which the gate judges anew once a tick reads the hold clear. A hold is best set while the gate holds no unreleased action. A return decided under an installed wave cannot wait for that: its hold is set at the decision ([RB-rollback](RB-rollback.md) step 2). A clear
ends no latched halt and renews no authorization. An installed wave or rollback goes on with no further command
where the authorization the gate holds still stands and no other check of the gate holds it; where that
authorization lapsed under the hold (its `until_us` passed, or a successor gate took the wave), the wave admits
no further restart until a `Start` or a `Rollback` of that release installs a new one, and a tick that reaches
that check reads `Held` with `Authorization`
([RB-wave](RB-wave.md) step 4). A set and a clear each raise the `directory_version` that the reads of an
installed wave or rollback, of a `Start` or a `Rollback` with no decision read and of a host's standing move
are bound to: [RB-rollback](RB-rollback.md) step 2 states the one edit across which
such a read carries on.

The hold also bounds how far a build comes whose owners end some time behind their start. The gate halts
`owner-ended` at the second such end that it sees, so a wave that runs on restarts more shards the longer an
owner lives: in simulated waves of 24 shards at a host cap of one it reached 7 shards at a life of 100 seconds and
13 at 300. The gate counts ends under the hold as well. With the hold set once the release's first restart
serves on the target, and kept for twice the life that the rollout wants to have seen, the same builds halted with
one shard on them
(`failover::rollout::tests::bad_build::a_zone_hold_of_two_lives_behind_the_first_restart_bounds_a_build_whose_owners_end_to_one_shard`).
`wave-held` rises at its bound meanwhile and names this hold. Mint the wave's authorization to outlast it.

The same hold bounds a build that, some time behind a host's restart, takes out the owners that the host stands by
for. The gate stops the wave once such an owner has been out for longer than one observation window, so the build
stands by then on each host restarted ahead of it: with a fault 300 seconds behind the restart, on four hosts. At
three unhealthy owner hosts no standby nominates an owner any more, so only a shard whose owner bears the mark of a
fence that began ahead of that is still taken over. With the hold kept 400 seconds behind the first restart it stood on one host in
each of six simulated zones of 8 to 24 hosts, the shards that it took out were taken over, and a `Rollback` brought
every host back
(`failover::zone_loop::tests::bad_build::a_zone_hold_of_40_ticks_behind_the_first_restart_keeps_a_fault_that_shows_at_300_s_to_one_host`).
Each color goes out by a `Start` of its own: give the next one only once the color before it has
served as long as a fault should have had to show.

The hold
takes back
no copy that left before it: a shard that such a handoff leaves with an owner and no standby waits for its
standby as step 2 reads the rows that the hold stops. For an enrollment in phase `Recorded` the loop sends no
`Attach` while the hold stands; each survey reads the row anew, so the row can leave that phase under the hold,
as where the volume's listing shows an attachment whose request left before the set or the loop ends a stuck
entry, and a row that leaves `Recorded` shows no clear.

### A `Replacing` row that waits for the hold alone

A volume that is lost under the hold leaves its shard's row at `Replacing` until the hold clears, since the plan gives
the row no step but the two writes above. The row waits for the operator hold and for nothing of its own where each of
these stands, read from one document and from the records behind it:

- `holds.operator` reads true, and the row prints no `blocker`.
- On shared reach (`reach: shared` in `kestrike-record 'shard#<shard>'`, [reading a store
  record](README.md#reading-a-store-record)), the volume of the record's `active:` line lists in state `error`, and
  `kestrike-record 'replacement#<shard>'` reads one of three ways. No replacement has begun: the row's `phase` is
  `Open`, and the read prints `no item:`, or an earlier replacement's receipt with the shard record's own
  `generation:` and its active volume in `phase: created`. The first attempt is open: the receipt is one generation
  above the record, with `held: false`, `attempt: 1` and `phase: open`. A create is out: the same receipt at any
  attempt reads `phase: issued`.
- On single reach, the receipt is one generation above the record, with `held: false` and `phase:` `open` or `issued`,
  and its `judged:` line reads as the record does, by the comparison of [RB-correlated-hold step
  2](RB-correlated-hold.md#step-2-read-the-held-receipt).

Every other `Replacing` row waits for something else as well, and a cleared hold by itself does not show that its
replacement goes on. At `Created` the loop still judges the volume, its host and its listing. A `blocker` names what
the row waits for. A read that fails passes no row. Beside another impaired or lost volume of the zone a loss of
shared reach is held, and its row reads `ReplacementHeld` in place of `Replacing`.

`holds.zone_host` and `holds.warm_up` withhold the same step. While either reads true a clear of the operator hold
starts nothing for the row, so a clear beside a row that waits for the operator hold alone waits until both read
false. In a build whose gate is closed, as every shipped one is
([RB-retirement](RB-retirement.md#a-single-reach-shard) says how to read it), the loop starts nothing under any hold:
the clear waits for neither of the two. A gate that cannot be read counts as open in this section, so that the count
told is never below what starts.

The count: what a clear sets free at once, on the first tick that admits it. In a build whose gate is closed it is 0,
and the rows stand behind the clear as they did before it. In a build whose gate is open it is each such row at
`Issued`, which holds its unit already, and, of the rows at `Open`, as many as units are free:
`replacements_inflight_max` of `{config}`, 1 by default, less the receipts of the zone that hold one ([step M2 of
RB-blocker](RB-blocker.md#step-m2-list-the-reach) lists them). The rows at `Open` go in shard order, and the rest
start as units come free. A replacement of shared reach creates a volume at the provider, and one of single reach
takes a disk from the list `disks`. A row at `Created` goes on with its attach or its flip behind a clear as well:
name it beside the count. Where the bound or a receipt cannot be read there is no count: leave the hold set, and
escalate to `{escalation_owner}` with the rows.

### Step 1: Set or clear the flag

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** `{approver}` agrees, with `gate` in the zone's document read ahead of a set and ahead of a
  clear, for what each does to the gate (What the code does). A clear waits on [RB-wave](RB-wave.md)'s rule on
  `{wave_hosts}` and the unhealthy hosts as well, since behind it the gate admits restarts and delivers those that it
  had admitted. A null `gate` shows that the loop holds no deploy
  phase. Where no controller serves the loop, as on the reconciler service of this tree, no wave, no queued
  command and no move stands, and the edit goes on. Where one does, a document ahead of the controller's open
  reads null as well while its record holds a wave, an unreleased action or a host's move: ask the wave's
  owner. Any other pair shows a state and
  a reason of the loop's cached outcome alone, and neither an unreleased action nor a copy on its way: ask the
  wave's owner. Where a wave or a rollback is installed, a `Start` or a `Rollback` that was sent has no
  decision read, or a host's move outside the gate stands, its controller takes, behind this edit's rename and
  ahead of the lock's release, the two lines of this edit's `install` and the document that [RB-rollback](RB-rollback.md) step 2's
  rule asks: without them the edit ends the reads bound to the `directory_version`. The hand-over of those lines
  to the controller: `TBD - BLOCKS EXECUTION`; until it exists a set that cannot wait goes on and ends those
  reads, and a clear waits for the owner's word that the wave's dispatch is stopped or that its reads are taken
  as ended. Where no word comes by `{zone_hold_review}`, and at once where a shard with a fresh need waits on
  the hold, escalate to `{escalation_owner}` with the wave, the hold and each such shard.
  Ahead of a clear beside a `Replacing` row, `{approver}`
  also has the count of the replacements that the clear sets free at once ([the rule
  above](#a-replacing-row-that-waits-for-the-hold-alone)). Such clears go one zone at a time: where another zone's
  hold was cleared beside such rows, this clear waits until each of those rows has left `Replacing` or is escalated,
  which [RB-correlated-hold](RB-correlated-hold.md) does past `{replacement_wait}` at the latest.
- **Target proof:** the directory file's `zone` is `{zone_name}`'s number, and the proof
  [editing the directory file](README.md#editing-the-directory-file) asks.
- **Action:** under the directory lock that the edit holds, and ahead of the write, on every pass through this
  step, the first or a repeat, of this runbook or of a runbook that sets or clears the hold through this step,
  and also where it writes no flag, first take the first reply and the pass's document as the check in step 2's
  Action places and judges them, and where a stop of that check ends the pass, follow it and read no hold;
  otherwise read `zone_hold` in the current file and record three things: the hold's value as read, the reason
  recorded for it, and whether this run changes it. The directory file holds the hold as one flag and has no
  field for a reason (`zone_hold` in `failover/zone_loop/directory.rs`;
  [the reconciler guide](../../agents/reconciler.md#directory-file) lists the file's fields), so the reason of a
  hold stands in the Evidence of the run that set the hold: read the reason there, and where no evidence names
  one, record that. A run is one execution of this runbook by itself, or of the runbook that sets or clears the
  hold through this step. For a hold read under the lock, look for the latest admitted set from `false` that
  meets the following rule for naming the setter, latest by order of admission and not by `version` alone; where
  the runs' Evidence does not show which run made that set, name no setter and record the reason as unknown. If
  the runs' Evidence links that admitted set to the run that made it and to this file without a later admitted
  clear and records no flag change above this `version`, name that run as setter, with its reason; otherwise
  name no setter and record the reason as unknown. Where a restore kept the hold set over an attempted set whose
  admission the runs' Evidence still leaves unknown, name a run as setter, with its reason, if the Evidence
  shows that it read `false` under the lock before the attempt and made both the attempt and the admitted
  restore, excludes any flag change between them, and links that run's admitted set from `false`, whether the
  attempt or the restore, to this file without a later admitted clear and records no flag change above this
  `version`. Its clear still waits for the two persons' read of relying runs from the attempted set's `version`
  (inclusive), or the lowest such attempted `version` (inclusive) where restores follow one another for this
  hold. At either start, the search and read cover all lower versions as well where the Evidence does not rule
  out a directory file below that start since the change that set the hold. Without that proof name no setter,
  record the reason as unknown and leave the hold set under step 2's reviews; this runbook gives no clear for
  it. For any hold that reads `true` under the lock with no setter named, the question goes to this runbook's
  escalation owner, who decides nothing new. A run changes the flag only where the value read is the opposite of
  the value it sets, and writes nothing otherwise. A hold that already reads `true` when the run begins is an
  inherited hold: another run set it, for that run's reason. A hold that this run itself set, at its start or
  behind another run's clear, is its own and not inherited, while this run is still the run that set it by that
  rule: where another run changed the flag since, the hold now read is an inherited hold, whatever this run
  recorded earlier.
  A run that reads the hold as inherited and goes on under it relies on the hold, and records that in its
  Evidence under this step before it releases the lock, also where it writes no flag: beside the three things,
  it gives its execution a name unique among the runs that relied on any hold of this zone and records the
  `zone` and
  `version` it read, the time of that read under the lock, and that it relies on the hold from that
  read on. Use the runbook being run, the names of this step's two persons at the execution's first read
  under the lock and the time recorded for that read as the execution's name on every claim; if they do not
  distinguish it (as when another relying run of that runbook for this zone records the same two names and the
  same time at its first read under the lock, whatever `{evidence_store}` returns of that run), leave the hold
  set, release the lock and stop. Before the write of each claim of this execution until one claim under its
  name counts as read back, each of them a first claim, and at no claim behind that one, search
  `{evidence_store}` by this execution's name for claims of this `zone` at any `version`, in the one
  uninterrupted holding of the lock in which that claim is written and, where required, read back; where the
  search returns a claim that this run did not record, also one whose completion, rollback or abandonment is
  already recorded, or where the search cannot be completed, leave the hold set, release the lock and stop. A
  claim counts as read back where the pass that wrote it read it back as this Action states, or where a later
  pass's search by the execution's name, completed under every property that this Action asks of the store,
  returns it as the run's own and returns no claim that this run did not record. A claim that a pass wrote and
  did not read back in that holding, the search for the read-back not completed, the claim not returned by it,
  or the pass ended past `{evidence_store_wait}` with the write or the read-back open, is a claim in doubt while
  no claim of the execution counts as read back, and the run writes no further claim ahead of the search by name
  of its next pass. A claim that this search returns is the run's own only where it names this execution and
  carries the `zone`, the `version` and the time of the read under the lock of the pass that wrote it, as this
  step's Evidence records them with that pass's failed read-back or, where `{evidence_store}` took no write of
  that record, as those persons of that pass who make this search hold them themselves; every other claim under
  the name, also one of which, without that record, no such person can say what that pass read and each one
  where the name does not distinguish this execution from another relying run of that runbook for this zone, is
  a claim that this run did not record. The run's own claim so returned by a search so completed and returning
  no claim that this run did not record settles which claim was the first and counts as read back from that
  search on; it stands in the place of no claim and of no read-back that this Action orders of the pass for its
  own read under the lock, behind which alone a pass goes on under an inherited hold, nor of the read for
  abandonment required of a stopped run, and it is no record that the run went on behind its stop. Where the
  search is completed under every property that this Action asks of the store and returns no claim under the
  name, the pass writes its claim as a first claim and reads it back in that holding. A pass that this search
  stopped ahead of any write wrote no claim, and the next pass makes the search again.
  Before releasing the lock, the run uses the same search in `{evidence_store}` as for a clear, by
  `zone` starting at the directory `version` it read (inclusive). Several claims can have that `zone` and
  `version`; only the one among the returned claims at that `zone` and `version` that names this execution
  and whose time shows it was recorded at this read under the lock
  counts as its read-back. If it cannot complete that search or read back that claim through it, it leaves
  the hold set,
  releases the lock and stops. Either failure alone stops the run: where the search cannot be completed, the
  stop on a failed read-back applies even where the search returned that claim. The same run records its end
  there only at its completion or its rollback, not when step 1 ends and the run continues; the completion or
  rollback names the same execution as the claim. A run of RB-zone-return records a claim under its own hold as
  well, and this Action asks no first claim of a run of another runbook under its own hold. On its first pass
  through this step that reaches the read of the hold, and on each further pass until one claim of the execution
  counts as read back, a return whose read finds the hold its own, or reads `false` and sets the hold, writes a
  claim and reads it back as this Action states for a claim, in the one holding of the lock that reads the hold:
  behind the search by the execution's name that this Action orders ahead of each first claim, and ahead of any
  write of the flag, which the pass makes only behind that read-back. That claim names the execution and gives
  the `zone` and the `version` that the pass read and the time of that read under the lock, with that the
  return's work is outstanding and that the run goes on under its own hold in the place of reliance on the hold
  from that read on: it adds no reliance and ends none, makes no hold an inherited one and changes nothing of
  which run this Action names as setter, names no stop and no pause and so is no record of going on, and for the
  execution's name, which is formed as this Action forms it and is unique among the runs that recorded a claim
  for this zone under either kind of hold, for the search by that name, for the read-back, for the searches and
  the reads of an abandonment and of a clear and for each property that this Action asks of the store it counts
  as a claim of that execution. Where such a pass stands behind a stop or a pause of the run and owes a record
  of going on, it writes one record, which names that stop or pause as this Action states and is both the claim
  and that record. Where a return's read finds the hold inherited, the claim that this Action asks of a run that
  relies on the hold is also the record of the return's outstanding work: this Action asks no second claim
  beside it, and one claim serves both. Without the read-back of its claim the return leaves the hold as read,
  with no write of the flag, releases the lock and stops as this Action states for a failed read-back: it has
  not gone on and starts no host behind that stop, and while no claim of the execution counts as read back its
  next pass makes the search by the execution's name ahead of any further claim, as this Action has it for a
  claim in doubt, and makes it at no claim behind one that counts as read back. Where the pass so stopped, or a
  pass of a return that was stopped ahead of any write, at an execution's name that does not distinguish the
  execution or by the search by the execution's name, read `zone_hold` `false` under the lock, it writes no flag
  and nothing of it holds the zone: behind the release the two persons of the step being run tell the escalation
  owner of the runbook being run, who decides nothing new, as they tell where the stop past
  `{evidence_store_wait}` ends a pass that read `false`, with that the claim was not read back, or that the name
  or the search stopped the pass, and why, in the place of the operation that ran out, and with the next write
  `{evidence_store}` takes from the run they record in its Evidence the particulars so told, their names and the
  times of the stop and of the telling; where the stop past that wait does not end the pass, no later pass of
  the run waits for the telling, for an answer or for that record; where the stop past that wait ends such a
  pass, this Action's order for a pass that it ends holds as it reads and in the place of this one, with what
  that order asks before the run goes on. Only the three recorded dispositions that end a relying run's claim
  end this claim, an abandonment record of it identifying the `zone` and the `version` that the claim gives in
  the place of a hold recorded as relied on, and every run of RB-zone-return that wrote a claim, under either
  kind of hold, records its end as this Action, this step's Rollback and this step's Evidence have a run that
  relies on an inherited hold record it. A claim of a return that counts as read back stands through every later
  stop of that return, a claim or a record of going on that is not read back and the stop past
  `{evidence_store_wait}` among them, until one of the three ends it: the pass so stopped owes no further record
  in `{evidence_store}` before it releases the lock, the records that this Action and this step's Evidence order
  with the next write that the store takes stay owed as they read, no release and no stop waits for them, and no
  clear reads for them; that claim gives no leave to go on and stands in the place of no claim, no record of
  going on and no read-back that a later pass owes for its own read, and the search by the execution's name is
  owed at no claim behind it. This Action's exception for a run that wrote no claim on any pass and whose reads
  rule out reliance on an inherited hold stands as it reads for a run of another runbook, and for a run of
  RB-zone-return only while no pass of it has written a claim, whichever stop ended each pass so far ahead of
  any write of a claim.
  A run leaves an
  inherited hold set, at its rollback and at its completion, unless the hold's original reason is accounted for
  and the two persons of this step agree to clear it. The reason is accounted for where the evidence of the run
  that set the hold names the reason and the event that reason names has ended, by a record or a reading that
  this run names in its Evidence. A reason that no evidence names is not accounted for, and its hold stays set
  under step 2's reviews.
  Ahead of any clear, of a run's own hold or of an inherited one, and under the same lock, the two persons of
  this step search `{evidence_store}` by `zone` starting at the directory `version` of the change that set
  the hold (inclusive), and read the Evidence of every other run that recorded this hold as relied on; if
  the Evidence does not rule out a directory file since that change at a `version` below the start (a running
  loop refuses a file at a `version` below the one it last admitted, and a restart starts the chain again from
  the file on disk), the hold stays set unless the search and read cover all lower versions as well. For the claims
  of runs of RB-zone-return a clear makes a second search and a second read, which cover every `version` of the zone
  at every clear, whichever run set the hold now read and at whichever `version`, through a checkpoint of those
  claims: ahead of any clear, and in the same holding of the lock, the two persons of this step search
  `{evidence_store}` by `zone` from the checkpoint's `version` (inclusive), and read the Evidence of every other
  execution of RB-zone-return whose claim that search returns, whichever hold, setter or `version` the claim names
  and whether it records reliance on a hold or that the return's work is outstanding under the run's own hold, and
  of every other one whose claim the checkpoint lists as open or uncertain. While one such execution has recorded
  neither completion nor rollback, nor the abandonment that this Action states, the hold stays set. The hold stays
  set as well where that search or that read cannot be completed: where the store does not give or the operator file
  does not state a property that this Action asks for the search ahead of a clear, the search then being one that
  cannot be completed also where it returns no claim; where the Evidence of such an execution cannot be read; or
  where a record leaves it unknown whether such an execution has recorded one of the three. This read stands beside
  the read of the runs that recorded this hold as relied on, the condition for an inherited hold and the two
  persons' agreement, and replaces none of them. No search from the checkpoint's `version` stands for the search for
  the runs that recorded this hold as relied on: that one keeps the start that this Action gives it, and its read
  takes in each such run, a run of RB-zone-return among them also where a checkpoint lists its claim as ended. Both
  searches are made under the properties that this Action already asks of the store for the search ahead of a clear.
  The operations of both count in the one sum that this Action holds against `{evidence_store_wait}`, past which the
  hold is left unchanged as this Action states, and for the read that this step's Rollback asks ahead of a restore
  that writes `false` that Rollback's order holds as it reads. A read that finds no such execution takes away this
  ground alone: it orders no clear and shows no return complete.
  For a checkpoint, and for a record that one is contradicted, the store must give, and the operator file must state
  for each of the two by name, what this Action asks for a claim: the read-back in the same holding; the return to
  every later holder of the lock that searches the `zone` from its `version` or below; and, of a write whose outcome
  is not known at the release of the lock, that every such search returns it or it never commits. The operator file
  must state as well that such a search returns a checkpoint whole, as it was written, or not at all, and that no
  later write changes it. It must state that a search by a checkpoint's name returns to every later holder of the
  lock that checkpoint and each record that it is contradicted, whatever the `version` of that record: each one that
  the store took ahead of the search, also behind a release of the lock. It must name a record that the site keeps of
  each change of the zone's `{reconciler_host}`, `{directory_file}`, `{directory_lock}` and `{state_dir}`, whose
  `status.json` the check in step 2's Action reads, and state that the two persons of this step can enter there that
  a checkpoint is contradicted, and that it gives every later holder of the lock each such entry. Where the operator
  file does not state each of these, no checkpoint counts in the zone and none is written: a clear there makes its
  search for the claims of runs of RB-zone-return from the lowest `version` possible for the zone, over every
  `version`, and reads the Evidence of each other execution whose claim that search returns, also where it returns a
  checkpoint that lists that claim as ended. A checkpoint counts only in a holding under the `{reconciler_host}`, the
  `{directory_file}`, the `{directory_lock}` and the `{state_dir}` under which it was written. Where the site's
  record shows a change of one of the four at any time, or leaves that unknown, no checkpoint counts in the zone and
  none is written, and each clear makes that search of every `version`. Where checkpoints count, a clear rests on one
  that stands, and without one that stands no clear is made. A checkpoint stands where it
  is neither missing nor incomplete nor in doubt. It is missing where none is recorded or that search does not return
  it. It is incomplete where it lacks a thing that this Action has it hold, or where one of its lists holds another
  number of claims than it states. It is in doubt where a record or a reading contradicts it, and where a claim can
  have been recorded since at a `version` below the checkpoint's. Two readings together rule such a claim out:
  without the first the checkpoint is in doubt, and without the second none counts. The first is an equal
  `InvocationID` of the reconciler unit: one invocation admits no `version` below one that it admitted, and the check
  in step 2's Action lets no pass read the hold, and so none record a claim, at a `version` that the loop has not
  admitted. The two persons read the one `InvocationID` in the checkpoint, as the search returns it, and the other by
  the command of that check, under the lock in the holding that reads the checkpoint. An `InvocationID`
  that differs from the checkpoint's, one that cannot be read and a checkpoint that records none each leave the
  checkpoint in doubt. The second is of the site, since an equal `InvocationID` shows one invocation on one host,
  and not that its loop was the zone's reconciler at every claim since. In each holding that writes a checkpoint, and
  in each that clears, the two persons show from the site's record of the changes of those four values that none of
  the four changed at any time, and that they are those that the checkpoint names. The values that the operator file
  gives now do not show that by themselves. A timeout, or a checkpoint that is missing, incomplete or in doubt,
  authorizes no clear: that search is then one that cannot be completed, and the hold stays set. A checkpoint rests
  on the earlier one that gave its search the start, on each one on whose first list it leaves a claim out, and on
  each one that these rest on. Where a record or a reading contradicts one of these, the checkpoint is in doubt as
  well, and so it is where the two persons cannot tell whether it rests on one so contradicted. Its start goes back,
  from the one that gave it to the one that gave that one its own, to a checkpoint that searched from the lowest
  `version`: where a record or a reading shows that the first of the two readings was lacking between two of these,
  the checkpoint is in doubt as well. In each holding that writes a checkpoint, and in each that clears, the two
  persons search by the name of each checkpoint on which theirs rests, and not of the last one alone, for a record
  that it is contradicted: a clear rests on its checkpoint and on each one on which that one rests. Where one of
  these searches cannot be completed, that holding makes no clear and writes no checkpoint that rests on one of
  these. Two persons who find a contradiction record it by the name of each checkpoint that it contradicts, as this
  step's Evidence states. Where they have not read that record back when they are to release the lock, also past
  `{evidence_store_wait}`, they first enter the contradiction in the site's record of the four values, by that name
  and with what shows it, and read the entry back there. The two persons of each later holding that writes a
  checkpoint or clears read the entries there with the changes of the four, and an entry contradicts the checkpoint
  that it names. Where the last checkpoint is missing or incomplete and not in doubt as well, an earlier one that
  stands serves, which leaves more to read. Where the last one is in doubt, no earlier one serves: no clear is made
  until a checkpoint stands that was written after that doubt was found and searched from the lowest `version`, or a
  later one that rests on it. An end in the first list of a checkpoint that does not stand is used no further: the
  claim's Evidence is read again, for an end that stands behind that execution's last claim and last work as this
  Action asks it.
  The two persons of this step write a checkpoint in one uninterrupted holding of the zone's directory lock that
  serves nothing else. In it they read no hold, record no claim and no reliance on a hold, and write no flag. It is
  no pass through this step and no act by which a stopped or paused run goes on. Its operations in
  `{evidence_store}` count against `{evidence_store_wait}` as a sum of their own, past which the two persons release
  the lock and stop, and they count in no sum of the holding that clears. They read `zone` and `version` from the
  directory file and take the first reply and the document as the check in step 2's Action places and judges them
  ahead of a read of the hold; where a stop of that check would end a pass, they write no checkpoint and release the
  lock. These two persons, and the two of a clear, find the zone's last checkpoint in the way that the operator file
  names. That is a lookup of the store that returns to every later holder of the lock each checkpoint of the zone
  recorded under it, or a reference that each holder who writes one hands on: its name, its `zone` and its
  `version`, which the next takes only where the search from that `version` returns a checkpoint that reads the same
  three. The last one is the one among those returned that no other names as the one before it, whatever their
  times. Where the operator file names neither way, no checkpoint counts in the zone and none is written, and each
  clear searches every `version`, as where the operator file states nothing for a checkpoint. Where a reference is to
  be handed on and none was, or where more than one of those returned is named by no other, no checkpoint counts in
  that holding, and its search for these claims covers every `version`. They make this Action's
  search by `zone`, under every property that this Action asks for the search ahead of a clear, from the `version` of
  an earlier checkpoint that stands and serves in this holding (inclusive) or, without one, from the lowest `version`
  possible for the zone, with no lower start left out; where that search cannot be completed, they write no
  checkpoint and release the lock. They read the Evidence of each execution of RB-zone-return, the run that they act
  for among them, whose claim that search returns or that earlier checkpoint lists as open or uncertain, and stop
  reading while the wait still holds the write and its read-back. A holding that ends ahead of the write records
  nothing but a contradiction that it found, and what it read serves no later holding, which makes its own search.
  The checkpoint is one record, its header and its two lists together, recorded by that `zone` and `version` under a
  name that no other checkpoint of the zone has. It is written once, and no write replaces it or adds to it. Its
  header gives the time of that read under the lock, the `InvocationID` of that first reply, the
  `{reconciler_host}`, `{directory_file}`, `{directory_lock}` and `{state_dir}` of that holding, the names of the
  two persons, the checkpoint before it, or that they found none, the start of its search with the checkpoint that
  gave that start, or that none did, and each checkpoint on whose first list it leaves a claim out, with each
  checkpoint so given by its name, its `version` and its time. It holds two lists of claims of runs of
  RB-zone-return, each list with the number of its claims, and each claim by its execution, its `version` and its
  time. The first list holds each claim whose execution that Evidence shows ended, with the one of the three recorded
  dispositions that ended it. The second list holds every other claim of such a run that the search returned or that
  the earlier checkpoint has in its second list: as open where that Evidence shows none of the three recorded, and as
  uncertain where it was not read, cannot be read or leaves that unknown, with which of these it is. No silence, no
  age and no passed wait takes a claim off the second list. A claim that a checkpoint returned by the same search has
  in its first list is read no further and is listed no second time, in this holding as in a clear's read of these
  claims, only where that checkpoint stands; a later claim of the same execution is read as any other. A search from
  the lowest `version` uses no first list, for a checkpoint as for a clear, also where it returns one. One of the two
  persons writes the record. Ahead of the write the other compares, by himself, the header with what the two read,
  each such claim that the search returned and each one of the earlier checkpoint's second list with the two lists,
  and each end in the first list with the record that shows
  it, and the record is written only where the header agrees and each claim stands in one of the two or in such a
  first list of a checkpoint that the header names. What is written is the record so compared, unchanged. Before they
  release the lock the two persons read it back through that search from its own `version` (inclusive), and the other
  holds the record returned to the one that he compared, whole: its header, both lists and the number of each.
  Without that read-back they release the lock and stop: the checkpoint counts neither as recorded nor as absent
  until the search of a later holder of the lock shows which, and an earlier one is judged in each holding as before.
  Where the record returned reads otherwise in any part, that reading contradicts the checkpoint. One that such a
  search returns is judged as any other, read back by its writers or not. While the last checkpoint lists a claim as
  uncertain because its Evidence was not read, the two persons write a further one ahead of a clear, each in a
  holding of its own. A first checkpoint, and the next one behind a doubt, asks one search for the zone's whole
  history: where that search takes longer than `{evidence_store_wait}`, no checkpoint can be written, and a history
  so long clears no hold. Each checkpoint has to be written and read back whole inside that wait as well: where its
  second list is too long for that, it cannot be written either. A search from a checkpoint's own `version`, with the
  searches by name beside it, can pass that wait at every holding as well, as where the directory stays at that
  `version` and each claim recorded at it is returned again. In each of these cases, and where a further
  checkpoint leaves no fewer claims unread than the one before it, as where claims are recorded as fast as they are
  read, the hold stays set and the question goes to this runbook's escalation owner, who decides nothing new. A
  checkpoint is no claim, no record of going on and no end of a run, also where a search by an execution's name
  returns it: it ends no claim, orders no clear and gives no run leave to go on. This step's Rollback writes no
  checkpoint and changes none.
  Before writing a first claim, require the store to give and the operator file to state this further
  property for claims, records of going on and abandonment records: after a successful write, the read-back
  search by `zone` from the record's `version` returns that record to its writer in the same uninterrupted
  holding of the lock. Otherwise take the stop for a search by name that cannot be completed.
  For the read-back and for any clear, this Action's search must return each claim recorded under the lock
  to every later holder of the lock searching the
  claim's `zone` from its `version` or below. Where the store does not give that search or the operator file
  does not state that property, the search cannot be completed and the hold stays set. That search and that
  property are asked for each abandonment record as for each claim, by name: for the read-back of an abandonment
  and for the read for an abandonment that this Action asks before a stopped run goes on, the search must return
  each abandonment record recorded under the lock to every later holder of the lock searching the `zone` that
  the record names from the `version` that it names or below, and the operator file must state the property for
  the abandonment record by name. A statement of it for claims alone does not stand for it, and neither does the
  read-back of the persons who wrote the record: the property is of what a later holder's search returns. Where
  the store does not give that search for that record or the operator file does not so state the property, the
  read for an abandonment cannot be made and the run stays stopped, and no abandonment is recorded.
  For the claim, its read-back, the run's end, the abandonment record and the search ahead of a clear,
  `{evidence_store}` must be used for records of this directory's fleet alone; where it is not or the
  operator file does not state that property, the search cannot be completed and the hold stays set. For the
  search ahead of an execution's first claim, this Action's search by the execution's name must return each
  claim of this `zone` that names the execution and was recorded under the lock, at any `version`, to every
  later holder of the lock searching by that name; where the store does not give that search or the operator
  file does not state that property itself, also where the file instead states the property of the search by
  `zone` from a `version`, the search by name cannot be completed and the hold stays set. For every search that
  this Action orders under the lock, the search by the execution's name, the search that reads a claim back and
  the search ahead of a clear, the store must give one property more, of a write whose outcome is not known at
  the release of the lock, and the operator file must state that property itself, as a property of its own: each
  write of a claim whose outcome is not known when the lock is released, whether `{evidence_store_wait}` passed
  with the write open, the store answered it with an error or its read-back failed, either is returned by every
  search that a later holder of the lock makes, by the execution's name at any `version` and by the claim's
  `zone` from its `version` or below alike, or never commits. Neither the passing of that wait nor the store's
  silence shows that such a write will not commit. Where the store does not give that property or the operator
  file does not state it, also where the file instead states the property of the search by `zone` from a
  `version`, the property of the search by the execution's name or both, each of those searches cannot be
  completed, also where it returns no claim, and the hold stays set: a run at its search by name or at its
  read-back writes no first claim, goes on under no inherited hold and stops as this Action states for a search
  that cannot be completed, no clear is made, and for the read that this step's Rollback asks ahead of a restore
  that writes `false` a search that so cannot be completed is one that cannot show that there is no such run,
  and that Rollback's order holds as it reads. Where the operations that this step makes in `{evidence_store}`
  under the lock, the claim's read-back and the search ahead of a clear among them, take in sum longer than
  `{evidence_store_wait}`, the time that the operator file gives for them, count the operation then open as not
  completed, also where the store answers later: leave the hold unchanged, release the lock and stop. That count
  does not show that a claim was not recorded, and it ends no claim. Where the stop past that wait ends a pass
  that read `zone_hold` `false` under the lock and made no write of the directory file in that holding, being a
  pass of a run that still needs the hold, the first or a repeat and whatever ordered it, of this runbook or of
  step 1 of RB-zone-return, or a pass of step 5 of RB-zone-return, and not the read that this step's Rollback
  asks ahead of a restore that writes `false`, where that Rollback's order holds, the pass writes no flag, makes
  no other write of the directory file and makes or awaits no further operation in `{evidence_store}` in that
  holding, and nothing of it holds the zone: behind the release the two persons of the step being run tell the
  escalation owner of the runbook being run, `{escalation_owner}` of its row Escalation, who decides nothing
  new, what they read: the run, the step, the `zone`, the `version` and the value `false` as read, that no flag
  was written, the operation that ran out, the release and the stop, and that the zone stands with no hold while
  the run still needs one; with the next write `{evidence_store}` takes from the run they record in its Evidence
  those particulars, their names and the times of the stop and of the telling; no release and no stop waits for
  the telling, for an answer or for that record, and the telling grants no leave to go on; on a return no
  further host starts, the return does not stop the hosts already started, and its step 5 records no completion;
  and the run goes on only by beginning step 1 of the runbook being run again, behind step 5 of RB-zone-return
  at that runbook's step 1 and not at its step 5, as a whole pass under a new holding of the lock with that
  step's approval, proofs and reads and this Action's read of a stopped run, and not before `{evidence_store}`
  has taken that record. Where a pass of a run that still needs the hold, of this runbook or of step 1 of
  RB-zone-return, owes the read for an abandonment that this Action asks before a stopped run goes on, reads
  `zone_hold` `false` under the lock and cannot make that read, for whichever reason, and the stop past
  `{evidence_store_wait}` does not end the pass, the pass writes no flag and no claim, and nothing of it holds
  the zone: behind the release the two persons of the step being run tell the escalation owner of the runbook
  being run, who decides nothing new, as they tell where that stop ends a pass, with that the read for an
  abandonment could not be made and why in the place of the operation that ran out, and with the next write
  `{evidence_store}` takes from the run they record in its Evidence the particulars so told, their names and the
  times of the stop and of the telling, and no later pass of the run waits for the telling, for an answer or for
  that record.
  A run about to clear the hold leaves it set while one of those runs has recorded neither completion nor
  rollback, nor the abandonment that this Action states. This read stands beside the condition for an inherited
  hold and replaces none of it. Where a restore kept the hold set and the reads from the attempt through the
  restore left admission of the attempted set unknown, every later read of relying runs starts at the
  attempted set's `version` (inclusive), not the restore's. Later Evidence does not raise that start; where
  restores follow one another for this hold, keep the lowest such attempted `version` (inclusive).
  Three recorded dispositions end a relying run's claim, and alike the claim that a run of RB-zone-return
  recorded under its own hold: its completion, its rollback, and its abandonment, a record of its own in that
  run's Evidence, made by the persons who hold the roles that that run's runbook names for its decisions.
  The abandonment record precedes the clearing run's read; no note in the clearing run stands in its place. The
  property that this Action asks of the store for a write of a claim whose outcome is not known at the release
  of the lock is asked for a write of an abandonment record as well, and the operator file must state it for
  that record by name: such a write either is returned by every search or read for an abandonment that a later
  holder of the lock makes, or never commits. Where the store does not give it for that record or the operator
  file does not state it or states it for a claim's write alone, the read for an abandonment that this Action
  asks before a stopped run goes on cannot be made, and the run stays stopped.
  The record gives its time, names each of the two different persons with the role held then, and identifies
  the execution and the hold that run recorded as relied on (zone and directory `version` at that read).
  Both record that the run will not go on, that no step of it is in flight and that nothing it started still
  awaits its required verification.
  Name the run's last record, which both read, or what the run last issued; cite the record or reading made
  after it that showed, at abandonment, the outcome of any operation so named, no step in flight and no
  required verification still due for work the run started. A passed review interval, the run's silence, a
  true hold sample or a bare assertion by both persons does not by itself show this. Without such a record or
  reading, record no abandonment: the hold stays set and the question goes to this runbook's escalation owner,
  who decides nothing new. The two persons record an abandonment only in one uninterrupted holding of the zone's
  directory lock, the lock of this step; in that holding they read no hold, take no check of step 2 and write no
  flag. They first make this Action's search by that execution's name at any `version`, for every claim and
  every record of going on of that execution, and name in the abandonment record the last of them that the
  search returns. Where the search returns a claim or a record of going on that the run's Evidence shows, or
  does not exclude, to stand behind the last record or the stop that they name, the claim that they name as the
  run's last record being itself no such record where the search returns no record of going on of that
  execution, and the last claim or record of going on returned, where the search returns a record of going on,
  being such a record unless a stop or a pause of the run stands behind it as this Action states, or where the
  search cannot be completed, as it cannot where the store does not give or the operator file does not state a
  property that this Action asks for that search or for a write whose outcome is not known at the release of the
  lock, they record no abandonment and release the lock: the hold stays set and the question goes to this
  runbook's escalation owner, who decides nothing new. A record of going on of that execution, the claim that a
  pass recorded as that record being one, holds until the run stops again: where the search returns one, behind
  a record of going on they record no abandonment unless the run's Evidence shows a stop or a pause of the run
  behind the last claim or record returned, also where that last is a later claim that names no stop, and no
  reading takes that stop's place. The two persons tell it in that holding from records alone. Where the search
  returns a claim or record of going on of RB-zone-return, even its first claim, require that stop or pause
  behind the last returned. The return's own Evidence must show that its executor acknowledged it or cannot act
  again except through the locked read for abandonment. Without that proof record no abandonment, release the
  lock and take the escalation above. A record of going
  on is known by the stop or the pause that it names, which stands ahead of it and is no such stop, and a first
  claim of a run that never stopped names none. A stop or a pause, the run's staying stopped or paused behind
  the pass that wrote that record among them, stands behind the last returned only where the run's own record of
  it, made as the run's runbook has it recorded and standing in the run's Evidence ahead of that holding, names
  that claim or record, by its `zone`, its `version` and its time, as what the run last recorded ahead of it,
  the record that the read-back of that very claim or record failed being such a record where it so names it, or
  names an act of the run that the run's records place behind that claim or record by what they name; a pause
  serves only where the run's runbook has the run go on from it through this Action's read of a stopped run. The
  time of the stop, the time at which its record was written and the clocks of two hosts place nothing. Where
  the run's Evidence leaves it unknown, does no more than not exclude it or cannot be read, none stands behind
  it. The run's silence, a passed review interval, a true hold sample, a bare assertion by both persons, a
  reading that shows no step in flight, a sentence of the abandonment record, a note of a clearing run and a
  word of the escalation owner are no such stop, the two persons record none for the run in that holding or out
  of any of these, and a run that falls silent behind a record of going on is ended by no abandonment while no
  such stop stands on record. A stop or a pause so shown shows by itself nothing that this Action asks to be
  shown: the two persons name it in the abandonment record beside the last claim or record of going on returned,
  and the record or reading that they cite is one made after it. Where the search is completed under every
  property that this Action asks of the store and returns no claim and no record of going on of that execution,
  they record no abandonment, release the lock and send no question to this runbook's escalation owner, and
  nothing changes for the hold.
  Where the search returns a claim or a record of going on of that execution and none stands so, they write the
  record in that holding, giving in it beside its own time the time at which that search was completed under the
  lock, and before they release the lock they read it back through this Action's search by `zone` from the
  `version` that the record names (inclusive): only the record among those returned that identifies that
  execution and whose time shows that it was written in this holding counts as its read-back. Without that
  read-back, or where that search cannot be completed, they release the lock and stop: they count no claim as
  ended, write the record no second time in that holding and send the question to this runbook's escalation
  owner, who decides nothing new, and the abandonment counts neither as recorded nor as absent until the search
  of a later holder of the lock shows which. The search, the write and the read-back of that holding are
  operations of this step in `{evidence_store}` under the lock and count in the sum that this Action holds
  against `{evidence_store_wait}`:
  past it the operation then open counts as not completed, also where the store answers later, and the two
  persons release the lock and stop in that same way. A claim or a record of going on that a run records behind
  a stop ends that stop as a ground of an abandonment and voids no abandonment already recorded; an abandonment
  read back ahead of it ends the execution for good. A run recorded as abandoned goes on no further: work taken
  up again is a new run, which reads the hold under the lock by this Action. Before a stopped run goes on, read
  its step 1 Evidence for an abandonment while still holding the directory lock for this step's read of the
  hold, unless it wrote no claim on any pass and its reads rule out reliance on an inherited hold: where one is
  recorded, the run goes on no further, and where that Evidence cannot be read, the run stays stopped. That read
  is made in that holding through this Action's search by `zone` from the lowest `version` at which a pass of
  the run wrote a claim (inclusive) or, where no pass of the run wrote a claim, from the lowest `version` that a
  pass of the run, this pass or an earlier one, read under the lock (inclusive), behind the read of the hold
  and, where the run's first claim is a claim in doubt, behind the search by the execution's name, with no claim
  written ahead of either; a copy of that Evidence opened by other means, also a readable one, stands in the
  place of that search for nothing, and where the search cannot be completed, or where no pass of the run wrote
  a claim and the run's records do not give that lowest `version`, the read cannot be made and the run stays
  stopped. Where the read finds no abandonment, the run records in that holding that it goes on and reads that
  record back before it releases the lock. A record of going on names the execution and gives the `zone` and the
  `version` that the pass read, the time of that read under the lock, that the run goes on, and the stop or the
  pause behind which it goes on, by the run's last record ahead of it. Where the pass goes on under an inherited
  hold, the claim that it records for that read carries those things and is that record. Where the pass reads
  the hold as the run's own, or reads `false` and sets the hold, a return that owes a record of going on and
  still lacks a claim that counts as read back writes the combined first claim above and reads it back before
  any flag write. On either reading, a run that wrote a claim on an earlier pass (for RB-zone-return, a claim
  that now counts as read back) owes no claim for that read and writes the record of going on in a claim's form,
  with that the run
  goes on under its own hold in the place of reliance on the hold from that read on: it adds no reliance and
  ends none, and for this Action's searches, for the read-back and for each property that this Action asks of
  the store it counts as a claim of that execution. The run reads the record back as this Action states for a
  claim; without that read-back it leaves the hold unchanged, with no further write of the flag, releases the
  lock and stops as this Action states for a failed read-back, and it has not gone on.
  A recorded pause or stop that names a point of resumption is none of the three, and the claim stands
  under it. A recorded stop that names no point of resumption is none of the three either: only the three
  records end a claim. The stop behind a failed read-back is such a stop, recorded or not: the failure does not
  show that the claim was not recorded, and a claim that was recorded stands until one of the three records ends
  it. Do not try the read-back again in that pass under the lock; to resume, begin this step again and take the
  read for abandonment required of a stopped run before going further. If a record shows that after a recorded
  end the same execution made a claim or went on, the two persons about to clear the hold leave it set until a
  record shows that, after both its last claim and its last work, that execution ended with one of the three
  recorded dispositions this Action states: its completion, its rollback or its abandonment. A record of going
  on and an abandonment record each carry the time of the read under the lock of the holding that wrote them,
  the pass's read of the hold and the two persons' search, and the order of the two for one execution is taken
  from what the records name, each written under the lock, and not from the clocks of two hosts: an abandonment
  record stands behind the claim or the record of going on that it names as the last returned, and a record of
  going on stands behind the stop or the pause that it names. Where a later reader, a pass before a stopped run
  goes on, the two persons of an abandonment or the two persons about to clear the hold, finds for one execution
  an abandonment record and a claim or a record of going on that the abandonment record does not name and that
  no record places ahead of it or behind it, or times that contradict that order, the two cannot be ordered: the
  hold stays set, the run stays stopped, and the question goes to this runbook's escalation owner, who decides
  nothing new. Where the write records for the set or attempted set (the records that this step's Evidence asks
  for each write through this step) leave the starting `version` unknown, a contradiction with another record or
  reading leaves that start unknown, that search in `{evidence_store}` cannot be completed, any Evidence for
  this zone from that `version` (inclusive) onward cannot be read, or a record leaves it unknown whether a run
  relies on the hold or has recorded one of the three, the hold stays set; where those write records leave the
  starting `version` unknown, it is otherwise unknown or that Evidence cannot be read, the question goes to this
  runbook's escalation owner, who decides nothing new. A run about to clear a hold that it set itself records
  the compared versions of that set in its Evidence before that search, where it kept them but has not yet
  recorded them.
  A review's
  timeout alone shows neither an end nor a pause: where the review interval of step 2 passes with no further
  record of the relying run, the hold stays set and the question goes to this runbook's escalation owner, who
  decides nothing new. At the Rollback's stop where its read calls for writing `true` instead of clearing the
  hold by a restore (unless that question was already sent on that read), or where this Action or this step's
  Rollback leaves or keeps the hold set on one of these grounds, also where the run stops there, the two persons
  of this step send the question to this runbook's escalation owner, who decides nothing new, and record in this
  step's Evidence that they sent it: an execution's name does not distinguish it, or this Action's search by the
  execution's name returns a claim that this run did not record, also one whose completion, rollback or
  abandonment is already recorded; a run cannot read back its claim; this Action's search cannot be completed; a
  setter is named and no evidence names the hold's reason; the Evidence does not rule out a directory file at a
  `version` below that search's start since the change that set the hold and the search and read do not cover
  all lower versions; a record shows that after a recorded end the same execution made a claim or went on; or a
  record leaves it unknown whether a run relies on the hold or has recorded one of the three.
  Then, where the run changes the flag, set `zone_hold` to `true` (or `false`) as
  [editing the directory file](README.md#editing-the-directory-file) states: its commands run the reconciler's
  `check` on the new file ahead of its `install`, and the run goes on to `install` only where `check` exits 0
  and its first line names `{directory_file}` as the file last admitted, with the `version` raised by one and
  `zone_hold` alone behind it. Where the Precondition asks for
  the controller's proof, hand over the two lines that part 5's `install` printed behind its rename; the line
  that part 4's `check` printed ahead of the rename is no proof.
- **Expected invariant:** the next document reads the new `directory_version` and `holds.operator`. After a pass
  that read the hold and wrote nothing, the document reads the `directory_version` that pass found and
  `holds.operator` as that pass read the flag.
- **Timeout:** one tick.
- **Deviation:** a document that counts reads `refused` or `unread` under `directory_read.outcome`: the loop
  refused the file, or could not read it, and the two take different acts; leave
  the unit running, since a restart stops on a file that fails a check, and
  follow the README's rule, and ahead of a restore that writes `false` make the read if this step's Rollback
  asks for it. Where the file that the loop refused is itself a restore that this step's Rollback orders, make
  no repair of it by that rule and follow that Rollback. A run cannot complete the search for its claim's
  read-back, or cannot read back that claim through it: it stops as the Action states.
  The README's rule acts on `directory_read` alone and waits three tick periods where this step's timeout is
  shorter.
  Check the restore with `--prior` and the kept copy, as that rule's repair states: its line names the kept copy as
  the file last admitted and reads from the kept version to the restore's, with `zone_hold false -> true` beside it
  where the restore keeps the hold set over a kept copy that reads `false`, and it holds only under the
  `InvocationID` read at the edit.
- **Retry or reconcile:** no retry of the write; repeat this step when step 2's Action calls for it.
- **Rollback or roll-forward:** the opposite value at a raised version, for a run that changed the flag, where
  the flag read under the lock is still that run's own change; a restore that returns the flag to its value
  before the refused attempt leaves nothing to return. Where a restore kept the hold set over an attempted set
  whose admission the reads from the attempt through the restore left unknown, the run that made the restore
  leaves the hold set and writes nothing more in the
  rollback that wrote the restore. A restore is shown admitted only by a document that reads its `version` in
  `directory_version` and `holds.operator` as the restore wrote the flag. Where the reads do not show the
  restore admitted, do not count it as having returned the flag or kept the hold set: record in this step's
  Evidence whether the reads exclude its admission or leave it unknown. Where the README's wait ends without
  proof, change nothing and take its escalation. On a refusal of this file follow the README's rule for the
  end of an edit and the repair of a refused edit, and ahead of a restore that writes `false` make the read if
  this Rollback asks for it. That repair is for the edit that was refused and not for its restore: where a
  restore that this Rollback orders, whichever value of `zone_hold` it wrote and with or without the read ahead
  of it, itself ends `refused` by the README's rule for the end of an edit, then at that first refusal make no
  repair of it, no second restore and no write of the opposite value, change nothing more, leave the unit
  running, keep the kept copy and its digest, release the lock, take the README's escalation and stop; the
  rollback stays open, the record in this step's Evidence names the refused restore's version, the tick of the
  refusal and its `check` or `succession`, that escalation carries them with the admitted version and with the
  attempted version of the edit that was refused, and neither the release nor the stop waits for that record or
  for a reply. A restore of a refused edit after which the run goes on is not the run's end and ends no claim;
  record that run's end only where the execution goes no further.
  For a later clear by that run, follow the Action's rule for the run it
  names as setter, with the two persons' read of relying runs under the lock first. A run
  that found the hold inherited and wrote nothing returns nothing: the hold stays set, and so does a hold that
  another run set since.
  Where the opposite value is `false`, this rollback is a clear, and the read that the Action asks ahead of any
  clear comes first: the hold stays set while that read finds a run that has recorded neither completion nor
  rollback, nor its abandonment.
  A restore that writes `false` over a set that the reads since the attempt do not rule out as admitted is a
  clear as well, and the same read comes first, starting at the attempted set's `version` (inclusive) or the
  lower start the Action keeps: while it finds such a run, or cannot show that there is none,
  instead write the previous content with `zone_hold` `true` at a version above both and stop. For either clear
  of this Rollback, the opposite value `false` and the restore that writes `false`, the read that comes first
  takes in the read that the Action asks ahead of any clear for the claims of runs of RB-zone-return, over every
  `version` of the zone and whichever run set the hold or attempted the set: while that read finds another
  execution of RB-zone-return that has recorded neither completion nor rollback, nor its abandonment, or cannot
  show that there is none, the opposite value `false` is not written and the hold stays set, and the restore
  writes the previous content with `zone_hold` `true` at a version above both in the place of `false` and stops,
  as this Rollback orders. At the read that this Rollback asks ahead of a restore that writes `false` over a set
  that the reads since the attempt do not rule out as admitted, the claim of the run that makes the restore
  counts, where that run is a run of RB-zone-return that has started a host in step 3 of that runbook (a run of
  RB-zone-return that has started no host in that step is not meant) and has recorded neither completion nor
  rollback, nor its abandonment, as does the claim of another execution of RB-zone-return that has recorded none
  of the three, also where that read finds no such execution, so that the restore writes the previous content
  with `zone_hold` `true` at a version above both in the place of `false` and stops, as this Rollback orders.
  Where `{evidence_store_wait}`, as the Action counts it, passes inside the read that this Rollback asks ahead
  of a restore that writes `false`, the operation then open counts as not completed and that read as one that
  cannot show that there is no such run, also where the store answers later, and for that read alone this order
  holds in the place of the Action's stop past that wait: in the same holding of the lock and ahead of the
  release that the stop orders, make that write of the previous content with `zone_hold` `true` at a version
  above both by the README's rule for the repair of a refused edit, take the repair to its own end, then release
  the lock and stop; where the repair cannot be begun or does not end admitted, change nothing more, leave the
  unit running, keep the kept copy and its digest, release the lock, take the README's escalation and stop; in
  either case write no `false`, make no second restore and make or await no further operation in
  `{evidence_store}` in that holding, and the record that the read ended on that wait and the records of the
  restore go with the next write `{evidence_store}` takes from this run.
  A run that relies on an inherited hold records its rollback as its end in its Evidence under this step,
  naming the same execution as the claim.
  Where a run stops while it still needs the hold, as a run of [RB-zone-return](RB-zone-return.md) that has
  started a host in step 3 of that runbook needs it before step 5's Action there clears the hold or completes
  the return, the opposite value `false` and the record of a rollback as the run's end do not apply, on a repeat
  of this step that wrote no flag or at any other point: leave any claim standing, and record a stop, not a
  rollback. A run of RB-zone-return that wrote a claim under its own hold records its rollback as its end as
  this Rollback has a run that relies on an inherited hold record it, by the same record, naming the same
  execution as the claim.
- **Evidence:** both versions, and the three things the Action records. For this pass, keep the reconciler
  unit's state and `InvocationID` from the check's first reply, taken under the lock behind the last reading of
  this step's target proof and before the hold was read, the `InvocationID` under which this step's target proof
  counted its document on that pass, and `directory_version`, `tick` and `run.invocation` from the status
  document read under the same lock behind that reply. For a pass that a stop of that check ended, keep of these
  what the pass read, and that it read no hold and took no document of the check; the other records that this
  Evidence asks are those of a pass that reaches the read of the hold, also where it writes no flag, and no
  release of the lock waits for the record of a pass that a stop ended. For each write through this step,
  including a rollback, keep the compared versions and what the comparison showed, without key material. Record
  the document showing the written `directory_version` and `holds.operator` if seen, and any refusal; mark an
  unproved outcome unknown. On a refusal of an edit that is no restore record the attempted version, the tick of
  the refusal and its `check` or `succession`, whichever the document that reads `refused` holds; on a refusal
  of a restore that this step's Rollback orders record the refused restore's version, the tick of the refusal
  and its `check` or `succession`. If the previous content was not restored, record that. For a restore, link
  those records to its recorded new version.
  Keep the document showing the restored version and flag, or record whether the reads exclude its admission
  or leave it unknown. Record whether the reads from the attempt through the restore rule out admission of the
  attempted edit. A run that sets the hold records its
  own reason here, where a later run reads it as the hold's reason. A run that clears an inherited hold records
  what showed that the reason's event had ended.
  A run that relies on an inherited hold records here that it relies on the hold from its read on, with its
  execution, the time of that read under the lock,
  and the `zone` and `version` it read, and later its end: its completion or its rollback (not a
  restore of a refused edit after which the run goes on), naming
  the same execution. Before it
  releases the lock, that run uses the Action's search in `{evidence_store}` to read back only the claim for
  that `zone` and directory `version` that names this execution and whose time shows it was recorded at
  this read under the lock; without that read-back it leaves the hold
  set, releases the lock and stops. With the next write `{evidence_store}` takes from this run, record here that
  the claim's read-back failed, with the `zone`, the `version` and the time of the read under the lock that the
  claim carries, and when the run released the lock and stopped; a person of the pass whose read-back failed
  makes that record, also behind a later search, from what that pass read and wrote and from no claim that a
  search returned, and names in it the two persons of that pass and which of them makes it; a record that lacks
  either, or names another as making it, is one that this Evidence shows to have been made otherwise, and a
  record that this Evidence, or what the persons who make the search by this execution's name themselves hold,
  shows to have been made otherwise, by no person of that pass or from a claim that a search returned, is none
  for the Action, which then stands as where `{evidence_store}` took no write of that record; where neither
  shows that, a record of that failed read-back that stands here is the record for the Action, also for persons
  who were not of that pass. If the store takes no write, the stop stands whether recorded or not. Where the
  search by this execution's name of a later pass, completed under every property that the Action asks of the
  store, returns that claim as the run's own and returns no claim that this run did not record, record here with
  the next write `{evidence_store}` takes from this run the claim as returned, with its `zone`, its `version`
  and its time, and that it counts as read back from that search. An abandonment of that run is recorded here as
  well, as the Action states it. So is each record of going on, with the things that the Action gives it, read
  back before the run releases the lock; the abandonment record names the last claim or record of going on that
  the two persons' search returned and gives the time at which that search was completed under the lock, and
  where its read-back failed the two persons record here, with the next write `{evidence_store}` takes for that
  run, that it failed and when they released the lock and stopped. Where the Action requires a stop or pause
  behind the last claim or record returned, the abandonment record names it beside that claim or record, by the
  run's record of it. A run that wrote a record of going on (or, for RB-zone-return, a claim) and records a stop
  or a pause behind it, its staying stopped or paused behind the pass that wrote one among
  them, names in that record the last claim or record of going on that it recorded ahead of the stop or the
  pause, by its `zone`, its `version` and its time. For each question this step sends to this runbook's
  escalation owner, the persons who sent it record here, with the next write `{evidence_store}` takes from this
  run, the hold it was sent for (`zone` and directory `version`), its ground, the time it was sent and their
  names: no question waits for that record, and no stop and no release of the lock waits for the question, for
  an answer or for that record; only a later read that finds that record for the same hold and the same ground
  sends no second question; and the record changes no ground on which the hold stays set and is no evidence of
  an end of reliance and no permission to clear or to resume. A run of RB-zone-return records here as well the
  claim that the Action has it write under its own hold: its execution, the `zone` and the `version` that the
  pass read, the time of that read under the lock, and that the return's work is outstanding and that the run
  goes on under its own hold, read back before the run releases the lock as the Action states. What this
  Evidence asks of a run that relies on an inherited hold for its claim, for a read-back that failed, for a
  claim that the search by the execution's name of a later pass returns and for its end, its completion or its
  rollback, it asks of that run for that claim alike; and where a pass of it whose claim was not read back, or
  which was stopped ahead of any write, at an execution's name that does not distinguish the execution or by the
  search by the execution's name, read `zone_hold` `false`, the two persons record here, with the next write
  `{evidence_store}` takes from the run, what they told the escalation owner, their names and the times of the
  stop and of the telling. That claim, where the store kept it, stands here, under either kind of hold, until
  one of the three dispositions that the Action names is recorded for its execution, and until then it is the
  record by which another run's read ahead of a clear, where that read finds it, leaves the hold set, as the
  Action states; the Action gives every such run the execution's name and the search by that name ahead of each
  first claim; and its exception for a run that wrote no claim on any pass reaches a run of RB-zone-return only
  while no pass of it has written a claim.
  Each checkpoint of the claims of runs of RB-zone-return is recorded here with what the Action has it hold, and
  where its read-back failed the two persons record that with the next write that `{evidence_store}` takes. Two
  persons who find a checkpoint incomplete or in doubt record that here, before they release the lock where the wait
  still holds the write and else with the next write that `{evidence_store}` takes: by the `zone` and the `version`
  that they read under the lock, with the checkpoint's name and what shows it. A contradiction whose record they have
  not read back here ahead of that release they enter in the site's record of the four values as well, as the Action
  states. A run that clears the hold records the checkpoint on which the clear rested, by its name, its `version` and
  its time, or that the clear rested on none and the `version` at which its search started; and the end that it read
  for each claim of an execution other than its own that the checkpoint lists as open or uncertain, and for each
  other such claim whose Evidence the Action had it read. Its own claim stays in the checkpoint for the clears of
  other runs; its end is recorded at its completion or its rollback, and this Evidence asks none of it ahead of its
  own clear. A run that leaves the hold set for want of a checkpoint that stands records whether it was missing,
  incomplete or in doubt, and by what.

### Step 2: Watch what waits

- **Effect:** READ-ONLY
- **Precondition:** the hold is set.
- **Target proof:** the zone's document.
- **Action:** read every shard row of `status.json` that waits, and read `holds.operator` in the same document
  at each review, whoever set the hold (step 1): the run that set an inherited hold can clear it only if
  step 1's read of other runs' Evidence under the lock shows none of their claims still stands. A hold
  that another run changed since is inherited, whatever this run recorded. Where it
  reads false while this run still needs the hold, run step 1 again: where its read under the lock still shows
  `false`, it sets the hold as this run's own once that set is admitted. Where the locked read is `true`, it
  writes no flag, and the hold is inherited unless step 1 still finds
  this run as the run that set it.
  Where the document that read false reads `directory_version` null, do not take this branch: follow the rule on
  a null version below.
  At each review a run that still needs the hold, whoever set it, compares the status document's
  `directory_version`, if not null,
  with the `version` it read with the hold under the directory lock on its latest pass through step 1, before
  any write on that pass; where the reader of either may have rounded it, use the digits in that document and
  the digits read from the file on that pass. Where either version is not known digit for digit, count it as not
  read, record that and do not rely on the hold.
  With no such read, watch without comparing versions; take step 1 before relying on the hold.
  Equal versions stand for the hold read on that latest pass only where two readings hold together, drawn from
  item 9 of the capacity proof of [RB-host-replacement](RB-host-replacement.md). The first is of the unit: on
  that pass, under the lock, behind the last reading of step 1's target proof and before reading the hold, take
  the reconciler unit's state and `InvocationID` from one further reply
  (`systemctl show -p ActiveState -p InvocationID kestrike-reconciler` on `{reconciler_host}`) and record the
  `InvocationID`; behind the last document of this check take both again from one reply of the same command.
  This reading holds where both replies read `active`, the first reads the `InvocationID` under which step 1's
  target proof counted its document on that pass and the second reads the recorded `InvocationID`; a reply that
  lacks one of the two is a reading that failed, and an `InvocationID` of the target proof that was not read or
  not recorded counts as one that differs. Where the first reply fails, lacks one of the two or reads another
  state than `active`, or its `InvocationID` differs from the target proof's, also where the pass writes no
  flag, read no hold, do not rely on the hold and take no document of this check: write nothing, release the
  lock and run step 1 again. The second is of the documents: on that pass, still under the lock, behind the
  first reply and before reading the hold, read the status document's `directory_version`, `tick` and
  `run.invocation`; it is the pass's document where its `directory_version` equals that `version` digit for
  digit. Where that document cannot be read, reads `directory_version` null or not equal to that `version` digit
  for digit, or reads in `run.invocation` null or another value than the first reply's `InvocationID`, also
  where the pass writes no flag, it is no document of this check: read no hold, do not rely on the hold, write
  nothing, release the lock and, where that document reads `directory_version` null and reads in
  `run.invocation` the first reply's `InvocationID`, follow first what the rule on a null version below says of
  that tick and of the refused file, recording no displayed hold and taking no review by that rule; then, unless
  step 1's Rollback, so followed, stops the run, run step 1 again. This reading holds where the review's
  document reads a higher `tick` than the pass's document and both documents read in `run.invocation` the
  `InvocationID` of the first reply and of the second reply.
  Together the two show one invocation of the unit from the first reply to the second, the one under which step
  1's target proof counted its document on that pass. For documents read from the state directory it holds, it
  published the review's document and the pass's document, under the limits of step 1's target proof. They do
  not show that a tick read the directory file as this run read it under the lock. Nor do they show that the
  file was not set back to its previous content and `version` and then written again at the `version` read under
  the lock without a restart: ruling that out rests on every writer keeping the rule of [editing the directory
  file](README.md#editing-the-directory-file). Where the review's document is a fresh document, read while this
  run holds no directory lock, and reads `holds.operator` true and the `tick` of the pass's document, with the
  same `directory_version` digit for digit and in `run.invocation` the `InvocationID` of the first reply, and no
  reply already taken behind it (none is taken to learn this) would fail as the second reply, it decides
  nothing: record that, rely on no hold by it, set, start, clear and complete nothing on it, leave the pass's
  document as taken and, still holding no directory lock, read the status document again until it reads another
  `tick` or another `run.invocation`, for at most two tick periods (`tick_us`) of elapsed time behind the first
  read of the document that decided nothing; no later read, reply or document starts that time again, and it
  holds in the place of the calling step's timeout for that read; the first document that reads so is the
  review's document and the last document of this check, whatever it reads; a read so made is no repeat of step
  1; and where each read inside that time still shows that `tick` under that `run.invocation`, the reading of
  the documents is lacking, which is no case of a fresh document that cannot be read. If a fresh document cannot
  be read at a review or the review's document reads `directory_version` null, follow first the rule below on a
  fresh document that cannot be read or the rule on a null version below, each of which takes this review again.
  Otherwise, where the versions differ, or equal versions lack either reading, go back to step 1 under the lock
  to read the hold and look for its setter again, whatever `holds.operator` reads.
  After this run sets the hold, expect one repeat at the raised version; if the hold still reads true, that pass
  writes no flag.
  If a fresh document cannot be read, record that, do not rely on the hold an older document displays, and, if
  its step 1 precondition holds, open [RB-control-plane](RB-control-plane.md), whose step 1 tells an outage from
  a stopped service. `status.json` stays after the service stops, so judge liveness by whether new documents
  keep arriving ([reading the reconciler status](README.md#reading-the-reconciler-status)); take this review
  again on a fresh document before relying on the hold.
  If `directory_version` is null, record the displayed hold but do not rely on it or edit the hold by it: that
  tick admitted no directory, so open [RB-control-plane](RB-control-plane.md), whose step 1 reads the refusal;
  where the refused file is this run's own edit of the hold through step 1, take no repair of the directory file
  from that runbook: its restore is step 1's, by that step's Deviation and Rollback. Where that file is itself a
  restore that step 1's Rollback orders, follow that Rollback, and nothing more of this rule on a null version
  applies. After the repair, take this review again on a fresh document whose `directory_version` is not null
  before relying on the hold.
  A row prints `need` only in state `Enrolling`, and
  the operator hold adds no blocker to a row it stops. The zone host hold adds one to one row: while
  `holds.zone_host` reads true and `holds.operator` false, an `Enrolling` row in phase `Unreserved` with the need
  `Standby` whose candidate needs a new attach prints `NoEligibleHost` where it would print no blocker. The same
  row prints no blocker for either hold while `holds.operator` reads true, so a set of the operator hold takes
  `NoEligibleHost` off that row, and a clear beside `holds.zone_host` true puts it there. Past the in-flight limit
  the row prints the host its assessment chose, which an earlier reservation of the same tick can have filled. Where
  that reservation took the host's last free role, the row prints the limit `EnrollInflightMax` and no blocker,
  whatever the two flags read.
  `fresh-held-operator` counts a fresh need whatever the state of its
  row (`need_of` in `failover/zone_loop/plan.rs`), so read each of these rows:
  - `Enrolling` rows print the need (`Standby` or `Fresh`). The hold stops a row in phase `Unreserved` whose
    candidate needs a new attach, a row in phase `Reserved` at its `RecordAttach` and a row in phase `Recorded` at
    its `Attach`. It stops at its `Attach` too a row in phase `Unreserved` whose `need` reads `Standby` and whose
    host holds a recorded attach of the active volume under a census entry at an earlier attempt of the record's
    owner: the loop writes that reservation again at the record's target, which needs no new attach, and sends no
    attach request behind it. It stops neither a row in phase `Attached`, which waits on its host to enroll its pair, nor the
    designation of a row in phase `Enrolled`.
  - `Replacing` rows get a `Replace` under the hold only when its one write is the correlated hold or the mark of a
    judged tenure. [The rule above](#a-replacing-row-that-waits-for-the-hold-alone) tells the row that waits for the
    hold alone from every other one.
  - `NoCandidate` and `Closed` rows hold a need the row does not print, fresh or standby. Rows in the states the
    plan reads before the need (`RetirementRequested`, `ReplacementHeld`, `Replacing`, `LossUnconfirmed`,
    `ReplacementExhausted`, `VolumeImpaired`) can hold a fresh need as well. Take the need of such a row from its
    shard record and the record of its active volume ([reading a store record](README.md#reading-a-store-record)),
    as the `need-fresh` row of [RB-route-standby-capacity](RB-route-standby-capacity.md) states, from the lines
    `kestrike-record 'shard#<shard>'` and `kestrike-record 'volume#<volume id>'` print. The need of a row whose
    records cannot be read or decoded stays undecided.
  - A `Closed` row with blocker `AttachClosed`, or a `NoCandidate` row with blocker `Headroom`, on a volume with
    three live attaches can wait on the end that would free a slot for its candidate's new attach: the hold
    withholds that end.
  - A `StandbySilent` or `StandbyUnhealthy` row on a volume with three live attaches can wait on that same end:
    the row of a shard whose named standby is silent reads the standby's state in place of `Closed` or
    `NoCandidate` (`Zone::name_silent` in `failover/zone_loop/plan.rs`), and the hold withholds the end that
    would free a slot for the successor's new attach.
  - A `NoCandidate` row with blocker `CensusFull` can hold a fresh need: a shard with no census entry while the
    census is at its cap. Where the candidate the plan chooses for it needs a new attach, the plan under either
    hold does not count the need as one the census alone stops (FRESH-FIRST, `Zone::admit` in
    `failover/zone_loop/plan.rs`), so it withholds no standby re-reservation to free a census entry for it
    ([RB-census](RB-census.md)). With an entry free, the row reads `Enrolling` in phase `Unreserved` and waits as
    the first bullet states. The row prints neither the need nor the candidate: take the need as the bullet on
    `NoCandidate` rows states, and read a `CensusFull` row with a fresh need as one the hold can stop.
  - `OwnerUnknown` rows hold a standby need whose owner does not read live.
- **Expected invariant:** no new attach starts. A shard with a standby need has an owner the loop's evidence does
  not show lost, with one exception: a row in phase `Recorded` whose host is the standby the shard record names,
  which reads live with its pair enrolled and whose instance a whole listing of the active volume omits, reads
  need `Standby` whatever the owner reads
  (the `enrolling-past-stuck-bound` row of [RB-route-standby-capacity](RB-route-standby-capacity.md)), so read
  that row's owner apart, from the shard record and the owner's last host report. A shard with a fresh need has
  an owner the loop counts as lost: the owner reads lost, or it holds
  no live attach of the active volume (`need_of`). That reading does not show that no owner serves the shard: read
  the shard record and the owner's last host report ([reading a host report](README.md#reading-a-host-report)), as
  step G1 of [RB-route-standby-capacity](RB-route-standby-capacity.md) states, before concluding it. A last report that is old or lacks the entry shows no outage. The file that
  holds a host's report is `TBD - BLOCKS EXECUTION`: until one exists, whether an owner still serves such a shard
  stays undecided. A fresh need waits until a candidate that already holds a live attach entry of the active
  volume is reserved and designated, which the hold allows where that entry needs no `Attach`, or until the hold
  clears and a new attach starts.
- **Timeout:** `{zone_hold_review}` between reviews of the hold.
- **Deviation:** a shard with a fresh need waits on a step the hold stops, as the action lists them, and so does a
  `Replacing` row that waits for the hold alone: weigh clearing the hold, with step 1's count for such rows,
  where step 1 gives a clear for this hold; where step 1 gives none, the hold stays set. A run of
  [RB-zone-return](RB-zone-return.md) that has started a host clears it by its own step 5 alone. A hold that a return set clears by [RB-rollback](RB-rollback.md) step 2 alone, behind the rollback's install or behind the stop that step names: for a shard that waits on such a hold, weigh that stop. Weigh it as well for a row in phase `Recorded` under the standby its record names where the owner
  reads lost (Expected invariant): the hold withholds the attach that standby needs before it can take over,
  unless the row's blocker reads `ControlPlaneUnavailable`, where the volume's health is unread and
  [RB-control-plane](RB-control-plane.md) comes first. A
  row the hold does
  not stop gains nothing from a cleared hold. Planned work can wait as well: with a deploy
  phase open `gate` reads `Held` with `OperatorHold` with or without a wave, a rollback or a handoff behind it,
  and with none open it reads null (What the code does), so learn from the wave's owner whether one waits
  ([RB-wave](RB-wave.md) step 4) and weigh the clear, which step 1's Precondition holds to that owner's reads.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** step 1 with `false`, where step 1 gives a clear for this hold; otherwise the
  hold stays set.
  That is a clear and no undo of this review, which writes no flag and has nothing to return: take it only as
  step 1's own decision, on every condition that step sets for a clear.
  Where a review stops while this run still needs the hold, leave the hold set: that stop is none of the three
  records that end a run's claim, its completion, its rollback and its abandonment, and any claim of this run
  stands under it.
- **Evidence:** the documents. For each review's check, keep the review's document (`directory_version`, `tick`
  and `run.invocation`), the reconciler unit's state and `InvocationID` from the second reply behind the
  review's document, and whether both readings held together.
