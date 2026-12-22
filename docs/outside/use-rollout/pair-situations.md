# Pairs that hide two situations

A row of this list is a published pair of `gate.state` and `gate.reason` under which two situations stand that need
different first acts. Base: `main` at `c8ab5054a9474d4f83db2787ece02896f55736b1`. "case" means that a case of
`crates/kestrike/src/failover/rollout_tests/key.rs` reaches both situations and asserts the differing answer
(`one_published_pair_answers_one_command_two_ways`, or the rows of `gate-key-rows.txt`); "text" means that the
ground is the reason's own text in `crates/kestrike/src/failover/rollout/gate.rs` and the runbook line named.

## The 15 pairs

| # | Pair | Situation 1 and its act | Situation 2 and its act | The reading that decides | Published today | Ground |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | Halted/Digest | an action of the halted release is unreleased: a `Rollback` of another release id is `Refused(Busy)` until its evidence or an `Abandon` (step 7's proofs) | none is unreleased: the `Rollback` is decided on its release alone | count of unreleased actions (`Gate::unreleased`) | none | text (`Gate::start`; `RB-rollback.md:252-255`) |
| 2 | Halted/Incompatible | as 1 | as 1 | as 1 | none | text |
| 3 | Halted/RestartRefused | as 1 | as 1 | as 1 | none | text |
| 4 | Halted/Takeover | as 1 | as 1 | as 1 | none | text |
| 5 | Halted/Withdrawal | as 1 | as 1 | as 1 | none | text |
| 6 | Halted/LoadDamage | as 1; a restart that halted before its basic evidence is unreleased | a restart that read basic evidence is released: an `Abandon` does nothing, the halt ends by a `Resume` once the fault cleared or by another release id (`RB-wave.md:396-398`) | as 1 | none | text |
| 7 | Halted/StoreRegression | as 1 | as 1: the `Rollback` is `Accepted`, and halts again while the alarm stands | as 1 | none | case |
| 8 | Halted/ReplacementHeld | as 1 | as 1 | as 1 | none | text |
| 9 | Halted/ProgressUnverified | as 1; the action's copy reached its owner: `Resume` once it reads verified | the gate withheld the copy beside a standing move or for an omitted shard: the action reads no evidence; `Abandon` under proof 1 only | count of unreleased actions, and count of standing moves (`Gate::host_moves`) | none | text (`RB-wave.md:1319-1329`) |
| 10 | Halted/ResumedTwice | a restart's retry resumed: abandon it, then roll back | a handoff's retry resumed: abandon it, then an approved `Resume`; no rollback follows | the kind of the unreleased action (`Gate::unreleased`, the action's `kind`) | none | text (`RB-wave.md:1399-1404`) |
| 11 | Held/Rebuilding | the gate took no rebuild: every command but `Resume` is `Refused(Rebuilding)`; refer it to the controller's owner | the loop's warm-up, a zone host with no accepted report yet, or an open phase that ran no deploy phase yet: wait | `Gate::rebuilt` | `holds.warm_up` shows the warm-up alone | case |
| 12 | Held/Store | the tick's store reads failed, or a shard with a census slot has no record: no command, RB-store-degraded | a move outside the gate stands and the view holds no verified inventory: the `HostMoved` of each standing move | count of standing moves (`Gate::host_moves`) | `complete.store` shows a failed read; the move is not there | case |
| 13 | Held/Moved | a resumed action's record left its tenure: `Abandon` of that action under proof 2 | the canary's record names another owner or generation: `Abandon` under proof 3, then another release id; or every listed shard is done and a member moved: escalate, restart by another release id; or the tick holds no record of the canary's shard: wait | count of unreleased actions tells the last two from the first two; which action moved needs the action list | none | case for situation 1 (`gate-key-rows.txt`), text for the rest (`RB-wave.md:1211-1216`, `:1259-1263`) |
| 14 | Held/Busy | the other action on the host has not resumed: wait, its progress bound ends the hold | both resumed in place: neither retry is admitted; escalate | the action list with each action's host and whether it resumed | none | case for situation 2, text for 1 (`RB-wave.md:1216-1225`) |
| 15 | Held/Inventory | a refused candidate, by one of four causes: its report lists a volume of an omitted shard; a named volume stands attached to it; an unreleased action stands on an omitted shard with its volume unnamed; the gate's names passed their bound | no candidate is refused: the directory omits a member of a color whose listed shards are done (COMPLETE), or the tick is refused whole at the bound of the kept owners (KEPT) | see below | none | case for the first cause, text for the others (`RB-wave.md:1053-1105`, `:1243-1258`) |

## `Held/Rebuilding` also stands over a latched halt

Added at 18:08Z, behind the walk and the readers. Row 11 has a third situation. A gate that has not rebuilt
publishes `Held/Rebuilding` on every tick that forms a view, also while it holds a halt: one it inherited from the
gate it replaced (`Gate::succeeding`), or one it latched in its rebuild wait. The halt shows again as `Halted` on
the first tick behind the rebuild. So during the wait the `wave-halted` row has nothing to fire on, and the pair
tells the operator to wait or to call the controller's owner. RB-wave's rebuild rule states both the hidden halt
and a queued `Resume` that clears it (`RB-wave.md:909`, `:926`); step 4, where a `Held` pair is read, does not.

- The reading that decides: the latched halt, `Gate::halt`, a public read that no document prints. It is a fifth
  reading beside the four below.
- Ground: case `a_gate_ahead_of_its_rebuild_hides_its_halt_takes_a_resume_and_calls_a_logged_action_unknown` in
  `rollout_tests/key.rs`, and the repository's own case
  `a_seeded_gate_in_its_rebuild_wait_latches_a_fault_of_a_watched_row` in `rollout_tests/wait.rs`.

## `Held/Inventory` needs more than the four readings

None of the four readings named below tells its six causes apart. What would:

- **The tick refused whole (KEPT).** The gate knows it as its private `refused` flag. The public `Gate::kept` gives
  the kept owners, whose count against `MAX_SLOTS` and `MAX_KEPT` shows the bound.
- **An omitted member (COMPLETE).** The public `Gate::members` gives each member with `complete`; a member that is
  not complete and that the directory omits is this cause.
- **The four causes of a refused candidate.** They need the gate's names (`Gate::names`, the `named` set) and the
  flag that the names passed their bound (`unkept`). Both are private, and no public read returns them. The
  first cause alone shows in the reports the operator can read; the text says that a read which finds no entry
  rules out none of the other three (`RB-wave.md:1100-1103`).

So nothing short of a read of the names tells the candidate causes apart, and two of the six have a public read
today that no document prints.

## The count before a change

- **15 of the 37 pairs** hide two situations that need different acts (the table above).
- **At all 15 the text asks for a reading of the gate that it marks `TBD - BLOCKS EXECUTION`**: the action list
  (`RB-wave.md:1224`, `:1423`, `:1511-1512`; `RB-emergency-stop.md:100-102`), the host moves and the kept owners
  (`RB-wave.md:12`), the refused candidate and the kept names (`RB-wave.md:1100-1104`), the controller's record of
  rebuilds (Global abort, `RB-wave.md:11`). Step 4 asks for the host moves at every hold as well: "Whenever a wave
  admits nothing, read `Gate::host_moves`, whatever reason stands" (`RB-wave.md:1051`). That is 13 more pairs, the
  other `Held` reasons, so the text asks for a blocked reading of the gate at 28 of the 37 pairs.
- **Four readings** that the loop holds on every tick with no controller: the count of unreleased actions
  (`Gate::unreleased`), the count of standing moves (`Gate::host_moves`), whether the gate has rebuilt
  (`Gate::rebuilt`), and the hold-alarm bit (`TickOutcome::hold_alarm`).
- **Of the 15, the four readings tell the situations apart at 12**: rows 1 to 9 by the count of unreleased
  actions (row 9 with the count of moves), row 11 by the rebuilt flag, row 12 by the count of moves, and row 10
  only where the count is given by kind, restart or handoff; counted here as told apart. At row 13 the count
  tells two of the four situations from the other two. At rows 14 and 15 it tells nothing.
- **Of the 28, the readings give what the text asks at 25**: the 13 further holds by the count of moves, and the 12
  above. Rows 13, 14 and 15 stay behind a blocked readback.
- **What stays blocked in every row.** The id of the action to abandon. A count tells whether an `Abandon` is
  needed; step 7's target proof still needs the id from the action list.

The hold-alarm bit decides between no situations. It is the timeout of step 4 (`RB-wave.md:1267`): the gate
raises it on a hold that has stood past the bound (`Gate::alarm` in `rollout/gate.rs`), and nothing outside the
gate reads it (`TickOutcome::hold_alarm`; `status` in `zone_loop/deploy.rs` passes on the state and the reason
alone).
