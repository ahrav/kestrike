# Step 3 of RB-wave, read whole against the gate and the loop

This file records one reading of step 3 of `docs/runbooks/failover/RB-wave.md`, "Watch the wave", at the commit
this branch starts from. The step is 9,884 words, and its Action is 8,509 of them. Each sentence of the Action
is classed by what it is, and each sentence that states what the code does is set beside a case or a place in
the code. The cases added for it are `failover::rollout::tests::moves::*` in
`crates/kestrike/src/failover/rollout_tests/moves.rs` and four cases at the end of
`crates/kestrike/src/failover/zone_loop_tests/deploy.rs`:

```sh
cargo test -p kestrike --test failover_unit -- failover::rollout:: failover::zone_loop::
```

## How the sentences were fixed

The Action's lines were joined and cut at each ". " that stands ahead of an upper-case letter or a code span.
That gives 173 sentences, numbered 001 to 173 in the table at the end. The list was fixed ahead of the first
verdict.

## The classes, and the words of each

Every sentence has one primary class:

- `P`: the sentence gives the runbook's reader an act: a read, a record, a stop, an escalation, an approval.
- `R`: a rule for the controller's own record, read, wait or send. The tree ships no controller.
- `G`: the sentence states what the gate or the loop does.
- `X`: a reference or a convention of the text.

Flags beside it: `A` names a command or a call that the code answers, `B` holds a blocked mark, `E` ends in an
escalation that the controller makes, and `g` marks an `R` or `P` sentence that also states what the code does.

| Class | Sentences | Words | Share of the Action |
| --- | --- | --- | --- |
| `R`, the controller's rule | 84 | 4,143 | 49 % |
| `G`, what the code does | 61 | 2,887 | 34 % |
| `P`, the reader's act | 23 | 1,346 | 16 % |
| `X` | 5 | 133 | 2 % |

The flags: `A` on 13 sentences (807 words), `B` on 14 (710 words), `E` on 8 (461 words).

The step's other fields hold 1,375 words: the Evidence field 1,009, the Timeout 190, and the Deviation 8, which
are the two links a reader follows from a `Held` or a `Halted` wave.

## What the reader's sentences rest on

| What the act rests on | Sentences | Words |
| --- | --- | --- |
| `status.json` and the hosts' reports, which the tree's programs print | 001 | 27 |
| reads ahead of a move that the controller makes | 006, 008, 009, 010, 016, 026 | 392 |
| a stop, a record or an escalation at an end that the controller reaches | 014, 018, 020, 021, 024, 036, 043, 067, 072, 083, 093, 103, 156, 171 | 792 |
| the escalation owner's handoff | 080, 082 | 135 |

One sentence of 27 words is an act a person can make today with what the tree ships. A gate behind the loop
accepts no first `HostMove` (068), and the service's loop is built with no controller (173), so the reads ahead
of a move have no occasion yet.

## The sentences that state what the code does

95 sentences state what the gate or the loop does: the 61 of class `G` and 34 with the flag `g`.

| Ground | Sentences | Words |
| --- | --- | --- |
| a case, existing or added here | 71 | 3,769 |
| a case for one part and a reading of the code for another | 5 | 319 |
| a reading of the code alone | 19 | 923 |
| the code contradicts the sentence | 0 | 0 |

The table cites 59 existing cases and 3 added ones. The 59 pass at the base, and each was read whole. Two sentences,
128 and 129, differ from another part of the same runbook and are set out below.

## Two sentences that contradict step 2

Sentences 128 and 129 tell the controller to let no further `ZoneLoop::actuate` run behind an outcome that a
survey displaced or whose source its record cannot name. Step 2 of the same runbook states that a stop of
actuation "withholds every other step the loop runs for the zone", that its command, approvals, readback and
effects stand under a blocked mark, and that the step "licenses no stop of actuation". Sentence 019 of step 3
repeats that the mark covers the stop of the loop's actuation.

Two cases show what stands on each side:

- `the_gate_holds_each_action_of_a_phase_whose_outcome_an_unread_survey_displaced`: behind a phase that admitted
  a transfer by a `Handoff`, and behind one that admitted a wave's canary, five surveys with a failed zone view
  each leave a cached outcome with no decision and no admission, and `Gate::unreleased` lists the admitted
  action on each of them. A phase that admits a transfer and takes its `Abandon` in one tick reports no
  admission in its own outcome, and the list is empty.
- `a_shard_that_needs_a_host_gets_it_on_a_tick_with_an_actuation_and_on_no_survey_without_one`: a shard that
  needs a standby, and a shard whose owner is lost and that needs a fresh host, each keep the need and the
  planned reservation through 30 surveys with no actuation, with the stored records and the census unchanged.
  One actuation writes the reservation.

## The 14 blocked marks of the Action, and what would end each

| Sentence | The mark stands on | What would end it |
| --- | --- | --- |
| 011 | the evidence that the directory's version, its shard list and each record's format stay in force until the move has ended | the controller |
| 019 | the suspension of the installed wave's admissions and deliveries at the gate, with its readback | a change of the gate, and the controller |
| 027 | the evidence that no other writer of ownership gives the host a shard before its restart ends | the controller |
| 033 | the evidence that no owner begins a roll before the host's restart ends | the controller |
| 068 | the acceptance of a move through the loop | a verified inventory in the loop's survey |
| 073 | the read of the installed color, the colors recorded done and the colors still to run | a reading in `status.json` |
| 081 | the read of the build that the standby's host runs and that its supervisor would start | the host's report for the first half, the controller for the second |
| 082 | a handoff that must reach a named standby | a change of the `Handoff` command, or the controller |
| 089 | a read that tells a closed phase from an open one and changes nothing | a reading in `status.json` that names its process |
| 103 | the read that shows whether the lost gate latched a halt behind its last published status | no reading of a later process can; see the halted gate of a reopen, below |
| 128 | the read of the gate's unreleased actions | the loop handing `Gate::unreleased` to its caller |
| 131, 148 | the read that shows the order of a reading, each actuation and the open | the controller's record |
| 173 | the evidence that the loop's configuration names the controller | a field of the service's configuration file |

Three of the 14 (073, 089, 128) end with a reading that the loop or its status can publish. None ends with the
store decoder: the reads of the stored shard records in 008 and 009 carry no mark.

## One move in each situation the gate can hold it in

The fixture zone has hosts 1 and 2 of color A and hosts 3 and 4 of color B. In the cases that use a host
without a shard, shard 4's record is taken out, so host 4 owns none and stands by for shards 2 and 5.

| Situation | What `Gate::host_moves` lists | The gate's answers | Case |
| --- | --- | --- | --- |
| no move, the host fits | nothing | a first `HostMove` reads `Accepted` | `host_move::a_host_move_waits_out_the_rebuild_...` |
| a first `HostMove` that is refused | nothing | one reason for each check: `host-move`, `receipts`, `unknown`, `rebuilding`, `halted`, a hold of the zone, a standing halt input, `owns`, `inventory`, `busy`, `host-cap`, `owner-in-flight`, `stale`, `owner-not-serving`, `roll` | twelve cases of `host_move::`; through the loop, `deploy::a_host_move_is_refused_on_the_loop_s_view_...` |
| standing, read on the latest tick | time, flag set, no refusal | a copy of the `HostMove` reads `Accepted`; the `HostMoved` ends it | `host_move::a_repeated_host_move_and_every_host_moved_answer_accepted` |
| standing, a check of a first `HostMove` fails on the latest tick | time, flag set, the refusal | the same | `host_move::a_standing_move_lists_the_refusal_...` for 8 reasons; `moves::the_list_shows_...` for the warm-up, a held replacement, a flight above the host cap and a latched halt |
| standing, the latest tick gave no evidence | an earlier time, flag clear | the same | `host_move::a_tick_stamps_a_standing_move_only_when_its_store_reads_are_whole` |
| standing and lapsed | no time, flag clear | the same; the wave admits nothing on the host | `host_move::a_tick_that_reads_the_host_as_an_owner_lapses_...`, `..._whose_view_no_longer_lists_the_host_...`, `a_rebuilt_gate_holds_the_controller_s_standing_moves_...` |
| standing, the gate in its rebuild wait | no time, flag clear | a copy reads `Accepted`; another identity reads `HostMove`; a `HostMoved` of another identity reads `Unknown`; a first move of another host and a `Handoff` read `Rebuilding`; the `HostMoved` ends the move | `moves::a_gate_in_its_rebuild_wait_...` |
| ended | nothing | a copy of the `HostMoved` reads `Accepted`; a copy of the `HostMove` reads `Unknown` | `host_move::a_copy_of_an_ended_move_s_commands_...` |
| standing, on a tick refused at the bound of the kept owners | flag clear | a copy of the `HostMove` reads `Accepted`; the `HostMoved` reads `Refused(Inventory)` and the move stays | `refused::a_refused_tick_answers_a_copy_of_a_move_s_commands_and_ends_no_move` |

The reason `handoff-cap` has no case: a first `HostMove` reads it only on a flight that already holds more
transfers than the cap, which a rebuilt log can give. Every command that step 3 names for a move is answered by the
gate as the sentence says, in the situation the sentence names.

## The reads ahead of a move, and what the gate holds of each

Sentences 005 to 033 give a move its preconditions. The gate decides a first `HostMove` on the tick's view. It
reads no list of builds, no stored format and no record of a comparison.

| Precondition | Sentences | Does the gate hold it at a first `HostMove`? | Ground |
| --- | --- | --- | --- |
| the host owns no shard | 005, 026 | yes: `owns` | `host_move::a_host_move_is_refused_for_an_owner_and_for_a_host_the_view_does_not_list` |
| no transfer onto the host until the move ends | 026 | yes: a `Handoff` reads `host-move` | `host_move::a_handoff_onto_a_host_under_a_move_outside_the_gate_is_refused_until_the_move_ends` |
| the owners the host stands by for can lose it | 029 to 033 | yes, at the `HostMove` and as the list's refusal on each later tick | `host_move::a_standing_move_lists_the_refusal_...`, `moves::the_list_shows_...` |
| a set for each digest a fresh host reports, compatible with the target's | 016 | in part: under an installed release and against that release's own list, a fresh report of the moved host or of any other host reads `digest` or `incompatible`. A stale report is not read, and a gate that holds no release reads no build | `moves::a_first_host_move_reads_each_fresh_host_s_build_against_the_installed_release_and_no_stale_report` |
| the directory's version and shard list stay in force | 010, 011 | in part: a view that omits the host lapses the move | `host_move::a_tick_whose_view_no_longer_lists_the_host_lapses_its_move` |
| the moved host's report is fresh | 016, 023 | no: the move reads `Accepted` on a stale report | the `moves::` case above |
| step 1's two lists, read again with their stops | 006, 007, 012 to 015 | no | read in `Gate::joins` |
| every stored shard record in a format the target reads | 008, 009 | no | read in `Gate::joins` |
| the format comparison record check | 016 | no | read in `Gate::joins` |
| the current deployment check | 016, 022 | no | read in `Gate::joins` |
| no other writer gives the host a shard | 027 | no: the next tick lapses the move and stops nothing | `host_move::a_tick_that_reads_the_host_as_an_owner_lapses_its_move_and_keeps_the_host_out_of_every_handoff` |

The gate holds 3 of the 11 whole and 2 in part. The other 6 rest on the controller alone, and a `HostMove` sent
without them reads `Accepted`. Of the reads those 6 need, the stored shard record's format is printed by
`kestrike-record`, and the record that holds either list of step 1 stands under a blocked mark in step 1.

## The bound of a refused move against a healthy wave

Sentence 036 bounds the wait behind a refused `HostMove` at one progress bound from the first refusal, for
every reason alike, and then has the move recorded as withheld and the rollout as partial.
`moves::a_host_move_reads_host_cap_for_longer_than_the_progress_bound_while_one_host_restarts_two_shards` runs
a wave at a cap of one host. Host 1 restarts its two shards, each in 6,000 of the 10,000 the bound allows. A
`HostMove` of host 2, sent on every tick, reads `host-cap` from 1,500 to 12,500 and `Accepted` at 13,000, the
tick the second restart completes. The text's bound ends at 11,500. The wave never halts.

## A lost gate, and the halted gate of a reopen

Sentences 084 to 106 give a controller one road to an open deploy phase on the successor of a lost gate: the
lost gate is recorded `Halted` behind every decision, its cause is repaired and the approver agrees. A gate lost
with no halt on record reads as a gate of unknown cause (098), and its successor's phase stays closed behind the
blocked mark of sentence 103. A loop whose configuration names a controller reads every host as under a move
while its phase is closed or its gate has not rebuilt (106, 166), so it gives no host a new standby role, no
fresh takeover host and no replacement role
(`deploy::a_served_loop_gives_no_host_a_role_until_its_controller_s_open_phase_has_rebuilt`,
`survey::the_plan_chooses_no_host_under_a_move_as_a_new_standby_a_fresh_host_or_a_replacement_s_host`).

Five ends of the step leave a served loop in that reading with no bound: the closed successor of 086, of 098 to
103, the gate left in its rebuild wait by 055, 056, 109 and 136, the one left there by 141, and the loop that
refused its open `Unserved` (167 to 171). The last names its remedy.

A gate that holds a halt and has rebuilt does not cost the zone its roles. The state is reached by a halt, a
reopen and a rebuild:

| Question | Answer | Case |
| --- | --- | --- |
| Does the loop give a standby to a shard without one? | yes | `deploy::a_halted_gate_of_a_reopen_behind_its_rebuild_admits_and_sends_nothing_and_the_loop_reserves_a_standby` |
| Does it give a fresh host to a shard whose owner and standby are lost? | yes | `deploy::a_halted_gate_of_a_reopen_behind_its_rebuild_leaves_the_loop_to_reserve_a_fresh_host` |
| Does the gate admit a `Handoff`? | no: `Refused(Halted)` | both cases |
| Does it send a request? | no; a row its rebuild restores is sent only behind a `Resume` | both cases; `deploy::a_row_restored_over_a_latched_halt_or_a_reopen_s_carried_halt_is_sent_only_behind_a_resume` |
| What does the status read? | `Halted` with the carried reason, which the alarm row `wave-halted` reads | both cases |
| Does a `Resume` read the cause? | no: it reads `Accepted` and clears the halt | `moves::a_resume_on_the_gate_of_a_reopen_clears_the_carried_halt_and_only_an_engaged_gate_halts_again` |
| Is a cause that still stands caught on that tick? | only on a gate that holds a wave, an unreleased action or a restored record | the same case |

In that last case a gate rebuilt from an empty log reads `Idle` behind the `Resume` while the store client's
alarm stands, and the first `Start` then reads `Accepted` and halts on its own tick with nothing admitted. A
gate rebuilt with the log's row halts again on the `Resume`'s tick, for the alarm and for a row past its
progress bound alike.

The ten halt reasons by what a later gate can read of them, from `Gate::action_halt`, `Gate::halt_input`,
`Gate::host_halt` and `Gate::remember`. The rows for `store-regression` and `progress-unverified` have the case
above, and the others are read in the code:

| Kind | Reasons | What a later gate reads |
| --- | --- | --- |
| a state of the zone | `replacement-held`, `store-regression` | read again on each tick of an engaged gate while it stands; the store client's alarm is the state of one process |
| a state of a watched row | `restart-refused`, `load-damage`, `progress-unverified`, `resumed-twice` | read again once the rebuild restores the row |
| a state read under an installed wave | `withdrawal`, `digest`, `incompatible` | read again behind an install |
| an event | `takeover` | the tick that latches it records the new owner, so no later tick of that gate or of a gate that takes its record reads it |

## What this reading did not reach

- No controller ran, since the tree ships none. The 84 sentences of class `R` have no code behind them.
- 19 of the 95 sentences that state what the code does rest on a reading of the code alone.
- The step's fields outside the Action, 1,375 words, were read and not split.
- The loop's clock (077) and the owner's answer `LowSequence` (085) were read in earlier work on this
  directory's other files and not again.

## The table

| # | Class | Flags | Ground | Case or place |
| --- | --- | --- | --- | --- |
| 001 | `P` |  |  | the reader reads gate and the hosts' reports each tick |
| 002 | `G` |  | read | fn document of crates/kestrike-reconciler/src/status.rs prints the pair alone; labels in status_contract.json |
| 003 | `X` |  |  | a convention of the text |
| 004 | `X` |  |  | the step's scope |
| 005 | `G` |  | case | rollout rules::a_host_that_owns_no_shard_takes_no_action_and_reads_done |
| 006 | `P` |  |  | read step 1's two lists again |
| 007 | `R` |  |  | when a hold counts as standing |
| 008 | `P` |  |  | what the read takes in |
| 009 | `P` |  |  | what the read takes in |
| 010 | `P` |  |  | record |
| 011 | `R` | B |  | the controller's evidence that both stay in force |
| 012 | `R` |  |  | when the read counts |
| 013 | `R` |  |  | the host is not moved |
| 014 | `P` |  |  | stop the dispatch, escalate, record |
| 015 | `X` |  |  | reference to step 2's end |
| 016 | `P` |  |  | four more preconditions, the last on the controller's evidence |
| 017 | `R` |  |  | the host is not moved |
| 018 | `P` | g | read | the gate's commands hold no suspension (Command in rollout/gate.rs) |
| 019 | `G` | B | read | the queue of ZoneLoop::command; Command holds no suspension |
| 020 | `P` |  |  | go on to no later step, send no Abandon |
| 021 | `P` |  |  | the block and its one exit |
| 022 | `R` |  |  | when the deployment check fails |
| 023 | `R` |  |  | a host kept in place stops no wave |
| 024 | `P` |  |  | record the move as withheld, escalate |
| 025 | `R` |  |  | the host leaves the hosts left to move |
| 026 | `P` | g | case | rollout host_move::a_tick_stamps_a_standing_move_only_when_its_store_reads_are_whole |
| 027 | `G` | B | case | rollout host_move::a_tick_that_reads_the_host_as_an_owner_lapses_its_move_and_keeps_the_host_out_of_every_handoff |
| 028 | `R` | A | case | HostMove: rollout host_move::a_host_move_waits_out_the_rebuild_the_zone_holds_a_standing_halt_input_and_a_latched_halt |
| 029 | `R` | g | case | rollout host_move::a_tick_short_of_whole_evidence_at_the_stamp_s_own_time_clears_current_under_a_repeated_host_move |
| 030 | `G` |  | case | rollout host_move::a_standing_move_lists_the_refusal_that_a_first_host_move_reads_on_the_latest_tick |
| 031 | `R` |  |  | the controller's last read |
| 032 | `R` | g | case+new | the same case for 8 reasons; moves::the_list_shows_a_warm_up_a_standing_halt_input_a_full_flight_and_a_latched_halt_as_a_move_s_refusal for 4 more |
| 033 | `G` | B | read | Gate::read_starts reads one tick |
| 034 | `R` | A | case | HostMoved: rollout host_move::a_repeated_host_move_and_every_host_moved_answer_accepted |
| 035 | `R` | g | case | rollout host_move::a_host_move_waits_out_the_rebuild_the_zone_holds_a_standing_halt_input_and_a_latched_halt |
| 036 | `P` | g | case | zone_loop deploy::a_host_move_is_refused_on_the_loop_s_view_which_reads_the_directory_s_shards_alone; rollout host_move::a_gate_at_its_bound_of_moved_hosts_refuses_a_further_host_and_passes_a_host_with_a_receipt |
| 037 | `R` |  |  | the count is not restarted |
| 038 | `R` |  |  | owns takes the other path |
| 039 | `R` |  |  | the host leaves the hosts left to move |
| 040 | `R` | g | case | rollout host_move::a_tick_stamps_a_standing_move_only_when_its_store_reads_are_whole |
| 041 | `R` |  |  | what ends the wait |
| 042 | `R` | g | case | the same case: the time shown is an earlier tick's |
| 043 | `P` |  |  | record the rollout as partial, escalate |
| 044 | `R` | A | case | HostMoved of a standing move: rollout host_move::a_repeated_host_move_and_every_host_moved_answer_accepted |
| 045 | `R` |  |  | the move stays standing |
| 046 | `R` |  |  | a reading stops no restart in progress |
| 047 | `R` | g | case | rollout host_move::a_rebuild_refuses_conflicting_moves_and_restores_each_listed_move_once; zone_loop deploy::a_move_a_successful_rebuild_restores_reads_lapsed_and_its_host_moved_ends_it_in_the_warm_up |
| 048 | `R` |  |  | the record is written ahead |
| 049 | `R` |  |  | an unrecorded result counts as a refusal |
| 050 | `G` |  | case | rollout host_move::a_rebuild_refuses_conflicting_moves_and_restores_each_listed_move_once; zone_loop deploy::a_refused_rebuild_reads_rebuilding_over_a_latched_halt_that_a_rebuild_and_a_reopen_keep; deploy::a_survey_gives_no_new_role_before_the_rebuild_and_a_rebuild_supersedes_the_survey_ahead_of_it |
| 051 | `R` | g | read | Gate::rebuild sets the rebuilt flag alone |
| 052 | `R` | A,g | case | rebuild: rollout complete::a_rebuilt_gate_keeps_its_own_record_through_a_failed_and_a_repeated_rebuild; host_move::a_rebuild_refuses_conflicting_moves_and_restores_each_listed_move_once |
| 053 | `G` |  | case | rollout rules::a_start_of_another_release_forgets_the_verified_restarts_past_their_spacing_and_no_other_row |
| 054 | `G` |  | read | Gate::unreleased lists the unverified rows alone |
| 055 | `R` | E |  | reconcile or escalate |
| 056 | `R` | E |  | the order of the reading and the replay |
| 057 | `G` |  | case | zone_loop deploy::a_reopened_phase_keeps_the_queued_commands_and_a_resend_past_the_progress_bound_is_refused; deploy::a_rollback_refused_oversized_and_a_resume_refused_full_or_closed_reach_no_phase_and_keep_the_halt |
| 058 | `R` |  |  | the record writes no Start ahead |
| 059 | `G` |  | case+read | Predecessor: rollout rules::a_rebuild_refuses_two_rows_of_one_shard_with_different_predecessors; the bound: wait::a_seeded_gate_reads_the_progress_bound_behind_its_rebuild_wait; a forgotten row restored unreleased: read in Gate::staged |
| 060 | `G` |  | case | zone_loop deploy::a_row_restored_over_a_latched_halt_or_a_reopen_s_carried_halt_is_sent_only_behind_a_resume (latch_and_abandon) |
| 061 | `R` | g | case | zone_loop deploy::a_move_a_successful_rebuild_restores_reads_lapsed_and_its_host_moved_ends_it_in_the_warm_up |
| 062 | `R` | A,g | case+new | HostMoved: the same case for the warm-up; moves::a_gate_in_its_rebuild_wait_hides_a_move_s_time_refuses_each_new_move_and_ends_the_move_it_holds for the wait; moves::the_list_shows_a_warm_up_a_standing_halt_input_a_full_flight_and_a_latched_halt_as_a_move_s_refusal for a halt |
| 063 | `G` | A | case | rollout refused::a_refused_tick_answers_a_copy_of_a_move_s_commands_and_ends_no_move; complete::a_removal_on_a_refused_tick_makes_room_under_the_bound |
| 064 | `G` |  | case | zone_loop deploy::a_move_a_successful_rebuild_restores_reads_lapsed_and_its_host_moved_ends_it_in_the_warm_up; deploy::a_survey_reserves_no_host_under_a_move_as_a_shard_s_new_standby |
| 065 | `R` |  |  | a lapse ends the gate's evidence alone |
| 066 | `R` | E |  | record and escalate, the HostMoved follows |
| 067 | `P` |  |  | record the host and escalate |
| 068 | `G` | B | case | zone_loop deploy::a_host_move_is_refused_on_the_loop_s_view_which_reads_the_directory_s_shards_alone |
| 069 | `G` |  | case | rollout host_move::the_wave_admits_no_restart_of_an_owner_whose_standby_is_under_a_move; host_move::a_host_under_a_move_takes_a_place_under_the_host_cap_until_its_move_ends |
| 070 | `R` |  |  | a host that gained a shard stays in place |
| 071 | `G` |  | case | rollout rules::a_host_that_owned_no_shard_and_gains_two_keeps_its_slot_between_them |
| 072 | `P` | g | case | rollout rules::a_finished_release_stays_done_when_a_shard_moves_onto_one_of_its_hosts; complete::a_member_handed_to_a_host_of_a_done_color_holds_its_wave |
| 073 | `G` | B | read | fn document of crates/kestrike-reconciler/src/status.rs prints state and reason alone |
| 074 | `R` |  |  | a later color waits |
| 075 | `R` |  |  | the bound of that wait |
| 076 | `R` |  |  | a later run sends behind the answer |
| 077 | `G` |  | read | the loop's clock, read in bet 3 in crates/kestrike-reconciler/src/run.rs and not again |
| 078 | `R` |  |  | a count does not carry across a restart |
| 079 | `G` |  | case | rollout rules::a_finished_release_stays_done_when_a_shard_moves_onto_one_of_its_hosts |
| 080 | `P` | A |  | a handoff by RB-handoff is the escalation owner's other path |
| 081 | `X` | B |  | a blocked read |
| 082 | `P` | B,g | read | Gate::handoff takes the target from the record's standby at the admitting tick |
| 083 | `P` |  |  | the path ends, record |
| 084 | `R` | A |  | open, then rebuild |
| 085 | `R` | g | case+read | zone_loop deploy::a_replayed_command_sends_one_request_and_a_reopened_phase_sends_above_the_earlier_sequence; LowSequence at the owner read in bet 2 and not again |
| 086 | `R` | E |  | the successor's phase stays closed |
| 087 | `R` | g | case | zone_loop deploy::the_zone_status_carries_no_gate_until_the_phase_opens |
| 088 | `R` | g | case | zone_loop deploy::a_served_loop_gives_no_host_a_role_until_its_controller_s_open_phase_has_rebuilt; deploy::a_survey_gives_no_new_role_before_the_rebuild_and_a_rebuild_supersedes_the_survey_ahead_of_it |
| 089 | `X` | B |  | a blocked read |
| 090 | `G` |  | case+read | Gate::new holds no halt; a rebuilt row is sent again: zone_loop deploy::a_replayed_command_sends_one_request_and_a_reopened_phase_sends_above_the_earlier_sequence |
| 091 | `G` |  | case | zone_loop deploy::a_survey_publishes_the_halt_ahead_of_the_phase_that_decides_a_resume_and_the_next_publishes_the_resumed_gate; deploy::a_failed_volume_record_lookup_publishes_a_store_hold_over_the_last_phase_s_state; deploy::the_first_survey_of_an_opened_or_reopened_phase_carries_its_gate |
| 092 | `G` |  | read | follows from 091 |
| 093 | `P` |  |  | the approver agrees, record, escalate |
| 094 | `R` | g | case | zone_loop deploy::a_survey_publishes_the_halt_ahead_of_the_phase_that_decides_a_rollback_and_the_next_publishes_the_admitting_gate |
| 095 | `G` |  | case | rollout baseline::a_copy_of_the_replaced_gate_s_rollback_leaves_the_carried_halt_on_the_gate_of_a_reopen; baseline::a_rollback_of_an_earlier_color_of_the_replaced_gate_s_release_leaves_the_carried_halt_on_the_gate_of_a_reopen |
| 096 | `R` | g | case | zone_loop deploy::a_survey_publishes_the_halt_ahead_of_the_phase_that_decides_a_resume_and_the_next_publishes_the_resumed_gate |
| 097 | `R` |  |  | a reading's place in the record |
| 098 | `R` |  |  | the lost gate's cause is unknown |
| 099 | `G` |  | case | zone_loop deploy::a_rollback_refused_oversized_and_a_resume_refused_full_or_closed_reach_no_phase_and_keep_the_halt |
| 100 | `G` |  | case | zone_loop deploy::a_reopened_phase_keeps_the_queued_commands_and_a_resend_past_the_progress_bound_is_refused; deploy::a_reopen_over_a_latched_halt_keeps_the_halt_on_the_new_gate_until_a_resume |
| 101 | `R` |  |  | the record is written ahead |
| 102 | `R` |  |  | the successor's phase stays closed |
| 103 | `P` | B |  | record the lost gate's last state |
| 104 | `G` |  | case | zone_loop deploy::the_command_queue_refuses_past_its_bound_and_a_closed_phase_refuses_every_command; deploy::the_zone_status_carries_no_gate_until_the_phase_opens |
| 105 | `R` | A |  | take each withheld action out of the log |
| 106 | `G` |  | case | zone_loop deploy::a_served_loop_gives_no_host_a_role_until_its_controller_s_open_phase_has_rebuilt |
| 107 | `R` | g | case | rollout complete::a_reopened_gate_takes_the_installed_wave_s_owed_members; handed::a_gate_hands_on_the_canary_it_verified_from_its_log_ahead_of_a_start |
| 108 | `R` |  |  | the controller reads the pair and keeps the gate |
| 109 | `R` | A,E |  | rebuild, reconcile or escalate |
| 110 | `G` |  | case | zone_loop deploy::a_reopen_over_a_latched_halt_keeps_the_halt_on_the_new_gate_until_a_resume |
| 111 | `G` |  | case | the same case |
| 112 | `G` |  | case | zone_loop deploy::a_refused_rebuild_reads_rebuilding_over_a_latched_halt_that_a_rebuild_and_a_reopen_keep |
| 113 | `G` |  | case | zone_loop deploy::an_unread_survey_publishes_the_latched_halt_where_a_whole_survey_s_phase_reads_the_refused_rebuild; deploy::the_first_survey_of_an_opened_or_reopened_phase_carries_its_gate |
| 114 | `G` |  | case | rollout baseline::the_gate_of_a_second_reopen_carries_the_pair_that_the_gate_it_replaces_carried |
| 115 | `G` |  | case | rollout baseline::a_resume_ends_the_carried_release_and_the_same_rollback_installs_behind_it; baseline::a_resume_on_a_tick_refused_at_the_kept_baseline_bound_leaves_the_carried_halt_and_release |
| 116 | `G` |  | case | rollout baseline::a_copy_of_the_replaced_gate_s_rollback_leaves_the_carried_halt_on_the_gate_of_a_reopen |
| 117 | `G` |  | case | rollout baseline::a_rollback_of_the_carried_release_id_under_another_descriptor_is_refused_on_the_gate_of_a_reopen |
| 118 | `G` |  | case | rollout baseline::a_logged_restart_of_the_carried_release_toward_another_digest_refuses_the_rebuild_of_a_reopen; baseline::a_record_of_the_carried_release_under_another_target_refuses_the_first_rebuild_of_a_reopen; baseline::a_record_of_the_carried_release_with_a_member_outside_its_colors_refuses_the_first_rebuild_of_a_reopen |
| 119 | `G` |  | read | the Errors text of Gate::rebuild |
| 120 | `G` |  | case | rollout baseline::a_logged_restart_of_the_carried_release_toward_another_digest_refuses_the_rebuild_of_a_reopen; baseline::a_record_of_the_carried_release_with_a_member_outside_its_colors_refuses_the_first_rebuild_of_a_reopen |
| 121 | `G` |  | case | rollout complete::a_reopened_gate_takes_the_installed_wave_s_owed_members; handed::a_gate_hands_on_the_canary_it_verified_from_its_log_ahead_of_a_start |
| 122 | `R` | g | case | zone_loop deploy::a_survey_publishes_the_halt_ahead_of_the_phase_that_decides_a_resume_and_the_next_publishes_the_resumed_gate |
| 123 | `G` |  | case | zone_loop deploy::an_unread_tick_publishes_no_decisions_and_a_long_outage_raises_the_hold_alarm; new deploy::the_gate_holds_each_action_of_a_phase_whose_outcome_an_unread_survey_displaced |
| 124 | `G` |  | case | zone_loop deploy::the_first_survey_of_an_opened_or_reopened_phase_carries_its_gate |
| 125 | `G` |  | case | zone_loop deploy::a_tick_with_an_unread_zone_view_publishes_a_hold_and_keeps_its_commands; deploy::actuate_refuses_a_survey_taken_before_a_reopen_of_the_deploy_phase |
| 126 | `R` |  |  | the record takes each phase's outcome |
| 127 | `R` | g | new | zone_loop deploy::the_gate_holds_each_action_of_a_phase_whose_outcome_an_unread_survey_displaced |
| 128 | `R` | B,E | differs | the stop of actuation: step 2, lines 645 to 652, licenses none; finding outside-finding-actuation-stop-by-step-three |
| 129 | `R` |  | differs | the same stop |
| 130 | `R` |  |  | the record of the loop's calls |
| 131 | `R` | B |  | where the record lacks an actuation |
| 132 | `R` | g | case | zone_loop deploy::a_refused_rebuild_reads_rebuilding_over_a_latched_halt_that_a_rebuild_and_a_reopen_keep |
| 133 | `R` | A |  | rebuild with the same rows |
| 134 | `R` | g | case | zone_loop deploy::a_rebuilt_gate_reads_its_latched_halt_ahead_of_the_warm_up_of_a_host_with_no_accepted_report |
| 135 | `R` |  |  | the replay goes on the record |
| 136 | `R` | E |  | the replay's limit |
| 137 | `R` |  |  | one replay |
| 138 | `G` |  | case | rollout host_move::a_rebuild_refuses_conflicting_moves_and_restores_each_listed_move_once; zone_loop deploy::a_survey_gives_no_new_role_before_the_rebuild_and_a_rebuild_supersedes_the_survey_ahead_of_it |
| 139 | `G` |  | case+read | a Resume in the wait: rollout baseline::a_logged_restart_of_the_carried_release_toward_another_digest_refuses_the_rebuild_of_a_reopen; the same refusal while its cause stands: read in Gate::stage |
| 140 | `R` | g | read | a rebuilt gate ticks whatever the record holds |
| 141 | `R` | E |  | no third rebuild, no command, no move |
| 142 | `R` | g | case | the approver's branch; zone_loop deploy::a_reopened_phase_keeps_the_queued_commands_and_a_resend_past_the_progress_bound_is_refused |
| 143 | `G` |  | case | zone_loop deploy::a_rebuilt_gate_reads_its_latched_halt_ahead_of_the_warm_up_of_a_host_with_no_accepted_report |
| 144 | `G` |  | case | zone_loop deploy::an_unread_survey_publishes_the_latched_halt_where_a_whole_survey_s_phase_reads_the_refused_rebuild |
| 145 | `G` |  | read | follows from 144 |
| 146 | `R` | g | case | zone_loop deploy::actuate_refuses_a_survey_taken_before_a_successful_rebuild_of_the_gate; rollout host_move::a_rebuild_refuses_conflicting_moves_and_restores_each_listed_move_once |
| 147 | `R` | g | case | zone_loop deploy::a_rebuilt_gate_reads_its_latched_halt_ahead_of_the_warm_up_of_a_host_with_no_accepted_report |
| 148 | `R` | B |  | no reading that counts, no reopen |
| 149 | `R` |  |  | the approver agrees ahead of a reopen |
| 150 | `R` | g | case | zone_loop deploy::a_survey_publishes_the_halt_ahead_of_the_phase_that_decides_a_resume_and_the_next_publishes_the_resumed_gate |
| 151 | `R` | g | read | Gate::latch returns at once on a gate that holds a halt |
| 152 | `R` | g | case | zone_loop deploy::a_rollback_refused_oversized_and_a_resume_refused_full_or_closed_reach_no_phase_and_keep_the_halt |
| 153 | `R` | g | case | rollout baseline::a_copy_of_the_replaced_gate_s_rollback_leaves_the_carried_halt_on_the_gate_of_a_reopen |
| 154 | `R` |  |  | a later halt takes its own path |
| 155 | `R` |  |  | the interval of the reading |
| 156 | `P` |  |  | record the halt and escalate |
| 157 | `R` | A |  | take each withheld action out of the log |
| 158 | `R` | A |  | rebuild under the replay rule |
| 159 | `G` |  | case+read | rollout host_move::a_rebuild_refuses_conflicting_moves_and_restores_each_listed_move_once; a Start reads rebuilding in Gate::start_head |
| 160 | `G` |  | case | rollout complete::a_rebuilt_gate_keeps_its_own_record_through_a_failed_and_a_repeated_rebuild |
| 161 | `G` |  | case | rollout wait::a_seeded_gate_in_its_rebuild_wait_latches_a_fault_of_a_watched_row |
| 162 | `G` |  | case | zone_loop deploy::a_refused_rebuild_reads_rebuilding_over_a_latched_halt_that_a_rebuild_and_a_reopen_keep; deploy::an_unread_survey_publishes_the_latched_halt_where_a_whole_survey_s_phase_reads_the_refused_rebuild |
| 163 | `G` |  | case | rollout wait::a_seeded_gate_in_its_rebuild_wait_compares_each_recorded_owner_and_records_the_listed_one; wait::a_gate_that_watches_nothing_records_each_listed_owner_in_its_rebuild_wait |
| 164 | `G` |  | read | Gate::refuse compares no owner; a known row |
| 165 | `G` |  | case | rollout wait::a_seeded_gate_reads_the_progress_bound_behind_its_rebuild_wait |
| 166 | `G` |  | case | zone_loop deploy::a_served_loop_gives_no_host_a_role_until_its_controller_s_open_phase_has_rebuilt |
| 167 | `G` |  | case | zone_loop deploy::a_loop_no_controller_serves_refuses_the_open_and_gives_no_host_a_role_from_the_refusal |
| 168 | `G` |  | case | the same case; zone_loop replace::a_loop_no_controller_serves_flips_no_replacement_from_the_open_it_refused |
| 169 | `G` |  | read | stated in SERVED of zone_loop/deploy.rs |
| 170 | `G` |  | read | ZoneLoop::moving for a loop no open has reached |
| 171 | `P` |  |  | record the refusal and refer the configuration |
| 172 | `R` | g | read | SERVED of zone_loop/deploy.rs |
| 173 | `G` | B | read | the service's configuration takes no field for a controller |
