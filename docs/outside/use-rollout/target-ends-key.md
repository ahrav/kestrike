# The key of a transfer's target

Outside seat `outside-use-rollout`, bet 8, part 1. Made between 05:57Z and 06:37Z on 23 December 2026 from the
code at `main` `742abf15d6e2`, ahead of the sequence and the walk, which stand behind the campaign's pause.
Step 4 of `RB-handoff.md` was read at that base for its six conditions and its four halting readings.

## What a row is

One end of the host that a planned transfer names owner, the target, from the transfer's write to its serving
status. A row has five answers of the code:

1. the arm that ends it;
2. what the target's process hands its host's agent there, which is what a sealed report can carry;
3. the shard record behind it, with `E` the attempt count the gate admitted the handoff at;
4. who ends the row, with the bound the code gives;
5. the gate's reading, by the case
   `failover::rollout::tests::target_ends::each_outcome_of_a_transfer_s_target_reads_its_grade_and_its_gate_state`.

## How each answer is grounded

- **Answers 1 to 4 are read from the arm, but for eight rows that three cases of mine run.** The cases under
  `host::incarnation::tests::standby::target::` run the named standby through the tree's incarnation driver:
  its wait, then its next incarnations over the record that names it owner.
  `a_target_serves_with_one_entry_after_a_transfer_and_after_its_own_unfinished_takeover` reaches W2, T3, R9,
  B1 and S1, and its readings stand under "The lead's question".
  `a_target_held_ahead_of_its_bump_serves_at_that_bump_and_one_held_behind_it_serves_one_above` reaches one
  refusal of R3 and two of R5, and
  `a_target_held_on_a_lost_bump_reply_hands_over_the_held_entry_at_the_tenure_it_read` one of R4. Their
  readings stand under "Four holds of the target's restart". Every other row is read. Where a case of the
  tree runs the end, the row or the list under "The tree's own runs" names it. I ran 22 of those cases at the
  base and they pass. Two more cases of that module belong to part 2 and stand in `target-ends-sequence.md`.
- **Answer 5 is by a case over an entry the case builds.** The gate, its grade (`graded`) and its tick are the
  shipped ones. The entry and the record of each row are built as answers 2 and 3 state them. The two held
  entries and the cold fallback's entry are checked against the shipped predicates of their shapes
  (`VolumeEntry::held_restart`, `held_unsent`, `held_load`, `fell_back`). The expected values were worked by
  hand from `rollout/grade.rs` ahead of the first run, and the first run agreed with all of them: 18 rows, then
  21 with three rows added.
- The counts of restart refusals come from bet 6's key of 141 rows over `restart::Check`. `failover/restart.rs`,
  `host/recover.rs`, `host/incarnation.rs` and `failover/takeover.rs` are unchanged between that branch's head
  and this base.

## The gate's side: 21 rows of the case

The handoff of shard 1 from host 1 to host 3 is admitted at `E`, and one tick read the former owner's exit
`withdrawn` beside the planned cause, so condition 2 is kept. Columns: the grade and the kept lineage reading
(condition 6) on the first tick behind the window; the state, reason and unreleased count on that tick; the
same with a new standby enrolled, where the row takes one; the same past the progress bound.

| Case row | Record | The target's entry | Grade, lineage | First tick | Standby enrolled | Past the bound |
| --- | --- | --- | --- | --- | --- | --- |
| `wait/record-unchanged` | owner 1 at `E` | role standby | inconclusive, no | verifying, 1 | | halted `progress-unverified`, 1 |
| `write/no-entry` | target at `E + 1` | none | inconclusive, no | verifying, 1 | | halted `progress-unverified`, 1 |
| `write/standby-entry-kept` | target at `E + 1` | role standby, of the wait | inconclusive, no | verifying, 1 | | halted `progress-unverified`, 1 |
| `bump/no-entry` | target at `E + 2` | none | inconclusive, no | verifying, 1 | | halted `progress-unverified`, 1 |
| `bring-up/setup-fault` | target at `E + 2` | owner, no tenure, phase `starting`, label `fault` | inconclusive, no | verifying, 1 | | halted `progress-unverified`, 1 |
| `bring-up/unsupported-root` | target at `E + 2` | owner, no tenure, `lineage` `completed`, metadata `unsupported` | inconclusive, no | verifying, 1 | | halted `progress-unverified`, 1 |
| `takeover/serving-at-the-write` | target at `E + 1` | serving, kind `takeover` | unhealthy `takeover`, no | halted `takeover`, 1 | | the same |
| `takeover/recovering-at-the-write` | target at `E + 1` | recovering, kind `takeover` | unhealthy `takeover`, no | halted `takeover`, 1 | | the same |
| `takeover/at-the-bump-count` | target at `E + 2` | serving, kind `takeover` | unhealthy `takeover`, no | halted `takeover`, 1 | | the same |
| `lineage/serving` | target at `E + 2` | serving, served 10, `lineage` `completed` | inconclusive, yes | verifying, 1 | idle `no-wave`, 0 | idle, 0 |
| `lineage/standby-absent` | the same | the same | inconclusive, yes | verifying, 1 | | halted `progress-unverified`, 1 |
| `restart/first-read-above-the-bump` | target at `E + 3` | serving, kind `restart` | inconclusive, no | verifying, 1 | verifying, 1 | halted `progress-unverified`, 1 |
| `bump/unknown-reply` | target at `E + 1` | held, tenure at `E + 1`, `refused` at `bump`, store `unknown` | unhealthy `restart-refused`, no | halted `restart-refused`, 1 | | the same |
| `bump/unknown-reply-committed` | target at `E + 2` | the same entry | unhealthy `restart-refused`, no | halted `restart-refused`, 1 | | the same |
| `bump/unsent` | target at `E + 1` | held, `refused` at `bump`, store `refused` | unhealthy `restart-refused`, no | halted `restart-refused`, 1 | | the same |
| `load/held-refused` | target at `E + 2` | held at `E + 2`, `lineage` `completed`, metadata `unloadable`, a load refusal, served 0 | unhealthy `load-damage`, yes | halted `load-damage`, 1 | | the same |
| `load/fell-back-cold` | target at `E + 3` | serving, kind `restart`, metadata `open`, a load refusal and cause | unhealthy `load-damage`, no | halted `load-damage`, 1 | | the same |
| `serving/no-read-completed` | target at `E + 2` | serving, served 0, `lineage` `completed` | inconclusive, yes | verifying, 1 | verifying, 1 | halted `progress-unverified`, 1 |
| `serving/withdrawn-for-a-report` | target at `E + 2` | withdrawn, cause `report` | unhealthy `withdrawal`, yes | halted `withdrawal`, 1 | | the same |
| `serving/authority-held` | target at `E + 2` | serving, `hold` `held` | unhealthy `restart-refused`, yes | halted `restart-refused`, 1 | | the same |
| `serving/retention-damage` | target at `E + 2` | serving, a retention account with damage | unhealthy `load-damage`, yes | halted `load-damage`, 1 | | the same |

Three things the table shows, each also the gate's own text or case:

- **Six rows read alike:** a target that waits, one whose process is between its wait and its restart, one
  whose restart held with no status handed over, and one whose bring-up ended early. The gate reads no entry of
  the owner role at the record's tenure, grades `inconclusive`, publishes `verifying` with no reason, and halts
  `progress-unverified` at the progress bound.
- **Condition 6 is read only from an entry at the record's tenure at exactly `E + 2`.** The early end over an
  unsupported root carries `lineage` `completed` on an entry with no tenure, and the gate keeps nothing of it.
- **A halt can stand beside a kept condition 6:** the held load, the withdrawal, the authority's hold and the
  retention damage each halt on the tick that also keeps the lineage reading.

## The host's side: 37 rows

`T` is the target and `H` the former owner. "Nothing with an entry" means that the process hands its agent no
status that carries a report entry of the shard, so a sealed report holds none once the agent's table drops the
earlier one.

### W: the wait (`host::recover::stand_by`, once a view period, behind its role read)

| Row | End | Arm | Hands its agent | Record | Who ends it | Case row |
| --- | --- | --- | --- | --- | --- | --- |
| W1 | the role reads `Standby`, the pair enrolled, no witness | the last branch returns at `witness()?` | the standing status, at most `STATUS_US` (1 s) apart: phase `Standby`, an entry of role `Standby` with `named` true, no tenure and no serving state (STANDBY-PUBLISHES) | `H` at `E`, `T` standby | the owner's transfer write. Every resume and restart of bet 7's key leaves the target here | `wait/record-unchanged` |
| W2 | the role reads `Restart`: the record names `T` owner at `E + 1` | `Role::Restart` gives `Rerun(RoleChanged)` | nothing new. The last standing status stays in the agent's table until `STALE_US` or the next incarnation's `Starting` status | `T` at `E + 1`, no standby | the supervisor's next start, one backoff behind the end: 1 s at first, doubling to 8 s over consecutive incarnations that published no `Serving` (BACKOFF-FIRST, `host/supervise.rs`). The wait sees the write at its next role read, up to one view period behind it | `write/standby-entry-kept`, then `write/no-entry` |
| W3 | the role reads `Standby` and a witness names the record's tenure | `Takeover::run` in the same period | rows T1 to T5 | | | |
| W4 | the role reads `Unnamed`: the record names another standby, or none, under `H` | `Role::Unnamed` returns `None` | the standing status, with `named` from the records | `H` at `E` | nothing on this side. The owner's machine resumes (`resumed-standby`, bet 7) | `wait/record-unchanged` |
| W5 | the role reads `Retired` | `Role::Retired` returns `None` | the standing status of that read | the volume retired | nothing: role reads only | not built |
| W6 | the live attach holds no enrolled pair | one `enroll_standby` a period | the standing status, role `Unrecorded` | `H` at `E` | the enrollment's commit. No takeover runs ahead of it | not built |
| W7 | a role read fails and the client stays usable | `Err(_)` publishes again | the last read's status while that read is under `STALE_US` old, then nothing | unread | the store's return, with no bound | `wait/record-unchanged` or `write/no-entry` |
| W8 | a role read fails on a withdrawn client | the wait ends `Rerun(Records)` | nothing new | unread | the supervisor's next start | `write/no-entry` |
| W9 | the stop flag is set | `Exit::Stopped` | nothing new | any | the stop's sender | not built |
| W10 | the fencer holds a device at entry | `Exit::Fault` ahead of the first period | nothing | any | the supervisor's next start | not built |

### T: a takeover by the target in the transfer's place (`Takeover::run`, from row W3)

| Row | End | Arm | Hands its agent | Record | Who ends it | Case row |
| --- | --- | --- | --- | --- | --- | --- |
| T1 | the takeover completes from the admitted tenure | the tenure by `ServingAuthority::restarted`, the attempt of kind `takeover` completed | the tenure's statuses: the entry at `(g, 2(E + 1))`, kind `takeover` | `T` at `E + 1` | it serves on. The owner's transfer write fails its condition and the owner ends `Deposed` | `takeover/recovering-at-the-write`, `takeover/serving-at-the-write` |
| T2 | the takeover refuses ahead of its write | `Next::Stop`: `recovery.refuse`, and the wait goes on | the standing status, which carries no recovery part | `H` at `E` | a later witness | `wait/record-unchanged` |
| T3 | the takeover's write commits and its attempt ends behind it | `Next::Restart` gives `Rerun(Takeover)`. A write with an unknown reply that committed leaves the same record | nothing with an entry | `T` at `E + 1`, no standby | the supervisor's next start, whose role read gives `Restart`: rows R1 to R9 | `write/no-entry`, and behind R9 and B1 `lineage/serving` |
| T4 | the takeover unwinds | `Rerun(Unwound)` | nothing | `E` or `E + 1` | the supervisor's next start | `wait/record-unchanged` or `write/no-entry` |
| T5 | the takeover succeeds and its fencer keeps a command | `Exit::Held` at the new session's tenure | nothing: `held_status` builds a status for a restart held at its bump alone | `T` at `E + 1` | the supervisor's next start. Its restart finds the own pair holding, takes the plain arm and serves at `E + 2` with kind `restart` | `write/no-entry`; at `E + 2` the gate's own case "a restart at the own bump": never released |
| T6 | the owner restarted in place behind a transfer write that did not commit, and `T` takes the shard over from that tenure | as T1 | as T1, at `(g, 2(E + 2))` | `T` at `E + 2` | it serves on | `takeover/at-the-bump-count` |

### R: the restart from the tenure the transfer wrote (`incarnation::begin`, `recover`, `Restart::run`)

The counts are rows of bet 6's key, one a refusal of `restart::Check`.

| Row | End | Arm and exit | Hands its agent | Record | Who ends it | Case row |
| --- | --- | --- | --- | --- | --- | --- |
| R1 | step 1 refuses on the records | a failed read, `Fresh`, `Reach`: `Rerun(Records)`, 19. `Deposed`: `Exit::Deposed`, 1. `Volume`, `Exhausted`: `Retire`, a park with a flip request, 8. `SuffixOnly`: a park, 1 | nothing with an entry | `T` at `E + 1` | the rerun for the first group, a later tenure for `Deposed`, no step of the process for a park | `write/no-entry` |
| R2 | step 2 refuses on the host-local record | six values of `Local` park, `Ended` among them. `Retained` parks with a flip request. `Unreadable` reruns. `Named` parks | nothing with an entry | `T` at `E + 1` | no step of the process for a park | `write/no-entry` |
| R3 | a device step ahead of the bump refuses | the driver 2, the ready wait 1, the host ID 1, Report #1 1, `Lineage::Full` 1: `Held` at the tenure read. `Unheld`: a park, 1. `NotHolding`: `Held` 1, `Retire` 6. `Unobserved` 1 and `RecordedHolder` 1 hold at either Report | nothing with an entry | `T` at `E + 1`: no `E` consumed | the rerun, behind a backoff of up to 8 s, from the same `E + 1` | `write/no-entry` |
| R4 | the bump has no acknowledged success | `Check::Bump`: `Held`, 16. `held_status` builds a final status for 2 of them, the unknown reply and the bump that was not sent | for those two the held entry at `(g, 2(E + 1))`. For the other 14 nothing | `T` at `E + 1`, or at `E + 2` where an unknown bump committed | the rerun | `bump/unknown-reply`, `bump/unknown-reply-committed`, `bump/unsent`; `write/no-entry` for the 14 |
| R5 | a step of the lineage arm behind the acknowledged bump refuses | `Register`, `Reread`, `Preempt`, `Confirm`, `Superseded`: `Held` at the bumped tenure, 37 | nothing with an entry | `T` at `E + 2`: one `E` consumed | the rerun, which bumps to `E + 3` | `bump/no-entry` |
| R6 | the coverage fence refuses | `Check::Coverage`: `Held` 19, a park 5, `Deposed` 1 | nothing with an entry | `T` at `E + 2` | the rerun, or no step for a park | `bump/no-entry` |
| R7 | the sequence succeeds and its fencer keeps a command | `Exit::Held` at the acquired tenure | nothing | `T` at `E + 2` | the rerun | `bump/no-entry` |
| R8 | the sequence unwinds | `Rerun(Unwound)` | nothing | `E + 1` or `E + 2` | the rerun | `write/no-entry` or `bump/no-entry` |
| R9 | the restart completes through the lineage arm | `finish` marks the attempt `lineage` and completes it, and the tenure takes the driver | nothing yet: the tenure's first status with an entry comes from its bring-up | `T` at `E + 2` | rows B1 to B6 | `bump/no-entry` until that status |

A rerun whose own pair already holds takes the plain arm. Its three steps behind the bump (the preempt, Report
#2 and `NotSole`) hold or retire as R5 does: 9 rows of bet 6's key.

### B: the bring-up (`serve::bring_up`, `incarnation::settle`, `fallback::fall_back`)

| Row | End | Arm and exit | Hands its agent | Record | Who ends it | Case row |
| --- | --- | --- | --- | --- | --- | --- |
| B1 | the warm load installs and the tenure reaches `Live` | the bring-up returns the tenure | the duties' statuses | `T` at `E + 2` | rows S1 to S6 | |
| B2 | the warm load ends refused, and the fallback's verdict drops nothing or its clear does not commit | `Exit::Held` at the tenure; `held_load_status` (HELD-LOAD) | the final entry: phase `Held`, tenure `(g, 2(E + 2))`, metadata `unloadable`, the refusal, served 0, `lineage` `completed` | `T` at `E + 2`, the checkpoint still named | the rerun, which meets the same refusal | `load/held-refused` |
| B3 | the warm load ends refused and the fallback clears the checkpoint | `fall_back` returns a drop, and the held status stays unpublished | nothing from this incarnation. The next one opens cold one bump higher, and its entry reports the fallback (`fell_back`) | `T` at `E + 3`, no checkpoint | the next incarnation serves cold | `load/fell-back-cold` |
| B4 | a setup step refuses ahead of the first turn | `Exit::Fault`; `setup_fault_status` (EARLY-END) | an entry of role `Owner` with no tenure and no recovery part, phase `Starting` | `T` at `E + 2` | the rerun, at `E + 3` | `bring-up/setup-fault` |
| B5 | the bring-up holds over a root of an unsupported version | `Exit::Held`; `unsupported_status` (EARLY-END) | an entry of role `Owner` with no tenure, metadata `unsupported`, `lineage` `completed` | `T` at `E + 2` | the rerun | `bring-up/unsupported-root` |
| B6 | any other end short of `Live` | `Held`, `Retire` for a foreign format, `Fault` | nothing: "Every other end of a bring-up publishes nothing" (EARLY-END, `host/serve.rs`) | `T` at `E + 2` | the rerun, or no step for a park | `bump/no-entry` |

### S: service (the duties' status, `host/duties_status.rs`)

| Row | End | Arm | Hands its agent | Record | Who ends it | Case row |
| --- | --- | --- | --- | --- | --- | --- |
| S1 | serves and completes a read | the duties' turn | the owner entry at `(g, 2(E + 2))`: `serving`, served above 0, `lineage` `completed`, the label `rerun` of the volume's last end | `T` at `E + 2` | the gate, once a standby is enrolled | `lineage/serving`, `lineage/standby-absent` |
| S2 | serves and completes no read | the same | the same with served 0 | `T` at `E + 2` | the first completed read | `serving/no-read-completed` |
| S3 | the gate first reads the record above `E + 2` | the target restarted again, or the ticks between read no record | the entry of the later tenure, kind `restart` | `T` at `E + 3` or above | an approved `Abandon` alone | `restart/first-read-above-the-bump` |
| S4 | the tenure withdraws for another cause than a plan | the authority's withdrawal | the entry with that cause | `T` at `E + 2` | that cause's own road | `serving/withdrawn-for-a-report` |
| S5 | the serving authority holds | the authority's `HoldState::Held` | the entry with `hold` `held` | `T` at `E + 2` | the hold's end | `serving/authority-held` |
| S6 | the load installed with damage | the retention account | the entry with `first_damage`, a damaged suffix or omitted entries | `T` at `E + 2` | nothing on this side | `serving/retention-damage` |

## The tree's own runs

Twenty-two cases of the tree run a target or a waiting standby through these ends. I ran them at the base, the
first eight at 06:13Z and the others at 06:39Z, and all pass. None is read here for what its target's report
entry holds: that is part 2.

| Case, under `host::duties::transfer_tests::` | Rows it runs |
| --- | --- |
| `a_requested_transfer_hands_the_shard_to_its_standby_which_serves_every_acknowledged_mutation` | W2, R9, B1, S1 |
| `an_accepted_transfer_stops_emitting_at_the_withdrawal_and_its_standby_serves_the_cut` | the same |
| `a_crash_at_each_step_of_the_transfer_leaves_one_restart_serving_the_cut` | the same, behind an owner that crashed with its transfer written |
| `a_takeover_that_races_the_transfer_leaves_one_successor` | T3, R9, B1, S1 |
| `a_parked_transfer_write_leaves_one_serving_host_on_either_side_of_the_owner_s_next_bump` | R9 on one side of the owner's bump |
| `a_target_lost_after_the_committed_transfer_is_succeeded_warm_by_a_designated_third_host` | who ends a lost target |
| `target_tests::a_handoff_to_a_target_of_one_pool_slot_fewer_clears_the_record_and_leaves_the_target_cold` | B3 |
| `target_tests::a_handoff_to_a_target_of_equal_slots_and_a_larger_reserve_clears_the_record_and_leaves_the_target_cold` | B3 |

| Case, under `host::incarnation::tests::standby::` | Rows it runs |
| --- | --- |
| `a_role_change_while_a_standby_waits_ends_its_begin_with_no_sequence_of_the_new_role` | W2 |
| `a_role_change_while_a_standby_waits_through_the_driver_ends_with_its_transport_and_no_stop` | W2 |
| `a_standby_s_begin_waits_out_its_view_periods_and_takes_over_at_a_nomination_of_its_target` | W1, W3, T1 |
| `a_standby_s_takeover_through_the_driver_opens_warm_and_serves_to_the_stop` | T1 |
| `a_nomination_of_another_target_is_refused_and_the_standby_s_wait_goes_on_to_its_stop` | a nomination that starts no takeover, beside T2 |
| `a_takeover_refused_behind_its_write_hands_its_driver_to_the_caller_s_stop` | T3 |
| `a_takeover_that_ends_behind_its_write_hands_the_stop_what_its_fencer_released` | T3, in two forms |
| `a_standby_s_takeover_held_on_a_refused_warm_load_is_followed_by_exactly_one_fall_back` | B2 or B3 behind a takeover |
| `a_named_standby_attached_with_no_pair_enrolls_through_the_branch_and_waits_on` | W6 |
| `a_named_standby_attached_with_no_pair_enrolls_through_the_driver_by_the_caller_s_persist_step` | W6 |
| `a_stop_while_a_standby_waits_ends_its_begin_stopped_with_no_device` | W9 |
| `a_standby_through_the_driver_waits_in_the_caller_s_park_and_ends_stopped_with_its_transport` | W9 |
| `control_a_fencer_started_ahead_of_the_arm_ends_a_standby_s_begin_before_any_view_period` | W10 |

One more passed in the same run, `host::standby_tests::a_named_standby_attached_with_no_pair_enrolls_before_it_reads_a_witness`, for W6.

## The lead's question: a good handoff against a takeover of the target that ended behind its write

The lead asked which fields of the target differ between the two, or that none does. The host's case runs both
through the tree's incarnation driver (`World::standby`: C is the named standby of the warm volume at `E = 4`).

| | A transfer | A takeover that ended behind its write |
| --- | --- | --- |
| The wait's end | the park of the first view period writes the record a committed transfer leaves, and the next role read ends the wait `Rerun(RoleChanged)` | a nomination in the first view period starts the takeover, its write commits, its connect returns an attach error, and the wait ends `Rerun(Takeover)` |
| The record behind the wait | C owner at `E = 5`, no standby | the same record: the case asserts that the two are equal |
| Device commands of the wait | none | none |
| Statuses the wait published | `Starting` alone | `Starting`, then one standing status of phase `Standby` and role `Standby` |
| The next incarnation's first status | `Starting`, label `rerun`, no entry | the same |
| Its restart | completes through the lineage arm, and the record stands at `E = 6` | the same |
| Its serving status | phase `Serving`, label `rerun`, tenure `(3, 12)`, kind `lineage`, outcome `completed`, attempts 1, served 0 | the same |
| Fields of the two serving entries that differ | 0 of the fields of `VolumeEntry`, compared by their debug form | |

**None differs.** Two folds make it so. The label of the volume's last end reads `rerun` in both, since
`Ended::from` gives every `Rerun` one label (`host/link.rs`), and the reason, `RoleChanged` or `Takeover`,
ends with the process. The count of attempts reads 1 in both, since the driver gives each incarnation a
recovery status with no attempt. By reading, a caller that kept one status across a volume's incarnations would
read 2 behind the takeover: `RecoveryStatus::start` counts every start. The tree ships no caller of either kind.

What does differ stands outside the entry that the gate grades: the reason inside the wait's exit; the former
owner's exit, which is bet 7's side; and the target's detector part while it held the nomination, which I did
not read. The standing status in the table's fourth row differs by where the case's park acts, and a wait that
ran a period longer would publish one in both histories.

Limits of this run: one fixture and one history of each kind. The takeover ends on an attach error, and a
takeover's write whose reply is unknown did not run. The drive stops at the first turn whose owner holds an
entry, so served reads 0. No report was sealed and no gate read these entries.

## Four holds of the target's restart

Two more cases of the host's side run the same wait and transfer, then one restart under a fault, then, for
the first three columns, one more restart with the fault taken back. In this fixture C's pair is registered
already, so the arm issues three device commands: Report #1, the preempt and Report #2.

| | Report #1 fails (R3) | The preempt fails (R5) | Report #2 fails (R5) | The bump's reply is lost (R4) |
| --- | --- | --- | --- | --- |
| The held restart's exit | `Held` at `(3, C, 5)`, which is `E + 1` | `Held` at `(3, C, 6)`, which is `E + 2` | `Held` at `(3, C, 6)` | `Held` at `(3, C, 5)` |
| The record behind it | `E = 5`: none consumed | `E = 6`: one consumed | `E = 6`: one consumed | `E = 5`: the bump did not commit |
| Its recovery part | `restart`, `refused`, check `first-report` | `lineage`, `refused`, check `recorded-holder` | `lineage`, `refused`, check `recorded-holder` | `restart`, `refused`, check `bump`, store `unknown` |
| What its link's cell held at its end | nothing | nothing | nothing | the final status: phase `Held`, label `held`, an entry at `(3, 10)` that `held_restart` accepts |
| The next restart's serving entry | `(3, 12)`, which is `E + 2`: `lineage` `completed`, label `held` | `(3, 14)`, which is `E + 3`: `lineage` `completed` | `(3, 14)`: `restart` `completed`, since its own pair holds | not run |
| The gate's reading | condition 6 can be read | the gate's own case "a lineage recovery first read one above the own bump": the slot is kept until an `Abandon` | `restart/first-read-above-the-bump`: the same | `bump/unknown-reply`: halted `restart-refused` |

So one device command of the arm that fails behind the bump leaves a target that serves and an action that
never verifies. Step 4 of `RB-handoff.md` says so for the arm's hold. In the first three columns the held
restart hands its agent no entry, so no report shows which of them a held target is in.

**One hand value was wrong.** I expected the rerun behind the second failed command to read `restart`, and it
reads `lineage`. I had taken the arm to issue a Register in this fixture, which would make the preempt its
third command. The case prints the commands, and the table above is by that print. The other hand values of
the host's cases held on their first run: the two exits of the wait, the equal records, the held tenures and
the three bump counts. The count of store reads ahead of the bump, 6, is taken from a run with no fault.

## Rows that carry risk, by the four kinds of the start note

1. **The target serves and the action never releases.** S2 and S3. T5. A success at `E + 3` behind R5, which two
   runs reach, R6, R7,
   B4 or B5: the first completed recovery then stands above `E + 2`, or the rerun's own pair holds and its kind
   reads `restart`. B3 serves cold with the gate halted `load-damage`.
2. **No host serves and the gate reads nothing that halts.** W2, in every handoff that goes well: from the
   owner's withdrawal to the target's service lie the rest of one view period, one backoff of 1 s or more, the
   restart and the load. I measured none of them. R1 to R3, 14 refusals of R4, R5 to R8 and B4 to B6 hold or
   park with no entry, and the first thing the gate publishes for them is `progress-unverified` at the progress
   bound. The transfer's write clears the record's standby, so until the loop enrolls a new one no host is named
   to take a held target's shard over.
3. **A reading that rests on an entry the target hands to no agent.** The halt `restart-refused` for a refused
   restart: 2 of the restart's 141 refusals hand an entry over. This is bet 6's finding on the target's side.
4. **The gate releases while the target does not serve.** None by reading: the release asks for `serving` and a
   served count above 0 at the record's tenure on the releasing tick. No run looked for one.

T3 stands beside the four: where the former owner also reported its exit beside the planned cause, the gate
releases as a handoff an action whose transfer write did not commit. The gate's text names it
(`recovered` in `rollout/grade.rs`), and whether the owner reports that exit in the takeover's history is bet
7's side.

## What the key does not hold

- 29 of the 37 rows are read from their arm and reached by no run of mine. R3 and R4 are each reached at one
  of their refusals, and R5 at two.
- W5, W6, W9 and W10 have no row in the gate's case.
- At which Report `Unobserved` and `RecordedHolder` refuse for a target.
- A target on another reach than `Shared`, and the fresh role.
- Condition 5, the new standby's enrollment, which is the loop's and another host's.
- Every time: the view period, the restart, the load.
- A sealed report and an agent: part 2 puts each entry to the grade as its run handed it over, and no agent sealed it.

## The rows as the cases printed them

`target-ends-gate-rows.tsv` holds the 21 rows of the gate's case, `target-ends-host-rows.tsv` the 22 lines of
the cases of the host's side, the count of differing fields and the six grades among them, and
`target-ends-fleet-rows.tsv` the 48 lines of the fleet's case. Part 2 stands in `target-ends-sequence.md`: the
gate's grade of the entries the runs handed over, four handoffs of the fleet by round, the walk of step 4 and
of the section on an ended target, and the rows.
