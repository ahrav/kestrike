# The deploy controller

A deploy controller is the program that runs a deploy wave in a zone. It mints the wave's authorizations, sends the deploy gate its commands (`Start`, `Rollback`, `Handoff`, `Resume`, `Abandon`, `HostMove`, `HostMoved` and `Removed`) through `ZoneLoop::command`, opens and rebuilds the loop's deploy phase, and keeps a record and an action log of its own.

This tree ships no such program. `ZoneLoop::command` has no production caller, and the reconciler service opens no deploy phase. The controller's contract is open work: the rollout runbooks name it O-12 and mark each command and each read that waits for it `TBD - BLOCKS EXECUTION`.

This document is for whoever writes that contract and builds the controller. It holds two things:

- [What a controller has to show](#what-a-controller-has-to-show): the premises that no built part of this tree refuses, each with what breaks without it and the case that shows it.
- [The controller's rules by step](#the-controllers-rules-by-step): the rules that the rollout runbooks state for the controller's own record, reads, waits and sends.

The runbooks [RB-wave](../runbooks/failover/RB-wave.md), [RB-rollback](../runbooks/failover/RB-rollback.md) and [RB-emergency-stop](../runbooks/failover/RB-emergency-stop.md) keep what a person reads, waits for, decides, records, sends and escalates, with the condition of each act. A rule that guards a person's act stands with that act in the runbook. What the code does at a step stands in the runbook's section "What the code does", under the heading "The code at step" with the step's number. So read a step's rules here beside the step and beside that heading.

## What a controller has to show

Each condition below is a premise of the gate's rules that no built part of this tree refuses. A controller that breaks one may read no refusal for it. Each entry states the rule for the controller, what breaks without it, and the case that shows it where a case stands on this tree; where none does, the entry says so. A case is named by its function and its file. Two figures come from a review that ran the fleet harness on its doubles at an earlier revision: they are marked, and no case of this tree repeats those runs.

### 1. One gate acts for each zone

One gate acts for each zone, and the controller shows what keeps a second one out. The gate's caps and its rule that keeps an owner's host apart from its standby's host hold inside one gate (SERIAL in `crates/kestrike/src/failover/rollout/gate.rs`): a second gate counts the first one's action only once a host's report shows the exit. Two gates over one view each admit under their own caps: `two_gates_exceed_the_cap_only_by_actions_no_report_shows_yet` in `crates/kestrike/src/failover/rollout_tests/gate.rs` shows two handoffs admitted under a host cap of one. No loop refuses a second loop of its zone in another process.

The review outside this tree ran two loops of one zone on two releases, and the host of a shard's owner and the host of its standby were in flight together in 178 of the 180 runs that ended. The fleet harness of this tree admits no such shape (`a_wave_or_planned_handoff_shape_of_two_reconcilers_is_refused_before_any_draw` in `crates/kestrike/src/net/takeover_history_tests/fleet/wave_tests.rs`), so no case here repeats that run. One form of the premise was measured there: a claim word in the zone's census, which a loop that will act writes at its start and each survey reads at no added request a tick. It is a measured form and no decision of this tree.

The first shipped service that opens a deploy phase brings the part that keeps a second gate from sending, with a case of the fleet harness that fails without it: the store holds one record for each zone with the start time of its open deploy phase, each phase reads it ahead of each send, and a phase that reads a later start than its own sends nothing (the entry of 2026-12-28 on that service under "Failover rollout" in `docs/DECISIONS.md`).

### 2. An admitted action is stored ahead of its send

The controller stores each admitted action ahead of the loop's next `ZoneLoop::actuate`, which sends the action's first copy (LOGGED-FIRST in `crates/kestrike/src/failover/zone_loop/deploy.rs`). The loop returns an admission in `ZoneLoop::deployed` and sends nothing of it on that tick, and `ZoneLoop::unreleased` gives the same rows where a survey replaced the outcome. No built part checks that the caller stored them.

A successor whose log is short of an action whose copy left holds no row for it: it charges no slot for the request in transit and proposes the shard again once the first restart has moved the record's tenure. In the review outside this tree a successor with such a log restarted the shard a second time in 378 of 488 fleet runs; no case here drives a log short of a sent action. `a_request_leaves_only_on_a_tick_after_the_one_whose_outcome_returned_its_admission` and `a_successor_that_rebuilds_from_a_log_without_the_last_admission_finds_no_request_of_it_delivered` in `crates/kestrike/src/failover/zone_loop_tests/deploy.rs` hold the loop's half: an admission that was never logged had left no request. A rebuild counts each transfer that it adds from the log as sent, since the log does not say whether a copy left (`Gate::rebuild`).

The first shipped service that opens a deploy phase brings the part that holds this condition, with a case of the fleet harness that fails without it: each admitted action stands in the store ahead of its send, where a successor reads it (the entry of 2026-12-28 on that service under "Failover rollout" in `docs/DECISIONS.md`).

### 3. The gate's record has no stored form

The gate's record crosses a process only in a form that this tree does not hold. `Gate::handover` returns the gate's whole decision state as `Handover`, whose one field is private and which has no stored form: a successor in the same process takes it through `ZoneLoop::rebuild_deploy`, and a controller that starts again in a new process holds its log alone. Such a controller writes that form, with a reader that refuses every value no gate returns, or it opens the new phase with `Predecessor::Unread` and gives it the log.

A gate rebuilt from the log alone restores each logged row unreleased and counts its progress bound from the rebuild. It holds no halt that its predecessor latched, no wave with its colors recorded done, no verified or abandoned row, no owner that a tick recorded and no order but a floor. `a_successor_made_from_a_gate_s_record_behind_any_tick_answers_as_that_gate_from_then_on` in `crates/kestrike/src/failover/rollout_tests/succession.rs` holds for a successor that takes the record, in one process, and `a_log_one_tick_behind_its_record_refuses_the_rebuild_and_each_alone_is_taken` in `crates/kestrike/src/failover/rollout_tests/handover.rs` shows the log alone restoring a handoff that the record holds verified. No case writes or reads a stored form.

### 4. A record is as fresh as the controller's last read of it

`Handover` carries nothing that a rebuild compares with the tick it was read at: `Gate::rebuild` takes a record of any age whose rows the log repeats. The controller therefore reads `ZoneLoop::handover` behind each `ZoneLoop::actuate` whose outcome it acts on and keeps the last record it was given. It passes `Predecessor::Read` where the opened phase is the zone's first, or where that record and its reading of `ZoneLoop::deployed` were both taken behind the earlier loop's last actuation. It passes `Predecessor::Unread` in every other case, the successor of a gate that awaited its first successful rebuild among them (PREDECESSOR in `crates/kestrike/src/failover/zone_loop/deploy.rs`). The loop reads no record at an open and checks none of this.

An older record restores an action that an `Abandon` has ended since and lacks each action admitted and each halt latched since. `a_presumed_gate_that_never_rebuilt_hands_on_no_record_and_its_successor_opens_unread_again` in `crates/kestrike/src/failover/zone_loop_tests/deploy.rs` shows a `Read` open over an older record standing with no halt, and `a_stale_record_behind_an_unread_open_holds_the_higher_of_its_order_and_the_floor` in `crates/kestrike/src/failover/rollout_tests/order.rs` shows what an `Unread` open keeps over it.

### 5. A successor takes a halt, and a `Resume` reads no cause

A successor takes a halt with the record. For `progress-unverified` the record carries the length each row stood (`Admitted::stood`, `Gate::parted`), so the successor halts again where its own observation window of the row opens: no `Resume` ends this halt while the action stands unverified, and the way on is the action's evidence or its `Abandon`, then a `Resume` under a new order. The one exception is a restart that the same gate admitted and of which its phase attempted no copy, whose bound an accepted `Resume` starts anew (`Gate::renew`); a successor takes the row without that mark. `a_length_past_the_bound_stays_past_it_whatever_halt_the_earlier_gate_held` in `crates/kestrike/src/failover/rollout_tests/stood.rs` and `a_resume_renews_the_bound_of_an_unsent_restart_on_its_own_gate_and_not_on_a_successor_s` in `crates/kestrike/src/failover/rollout_tests/gate.rs` show both.

A gate that an open named `Predecessor::Unread` holds the presumed halt `halted`, which names no cause. Ahead of its `Resume`, and of a `Rollback` that would install, the controller's record holds the two reads of RB-wave step 5: each shard's owner against the log of the lost gate's transfers and its last `ZoneLoop::handover` reading, and the lost process's last report of its store client's alarm. A person gives that `Resume`, by RB-wave step 6, a two-person step. A gate shows no mark of a presumed halt once a record's own halt stands over it, so which gates owe the reads rests on the controller's record of its opens. `a_presumed_halt_refuses_each_admission_until_a_resume_or_a_rollback_that_installs` in `crates/kestrike/src/failover/rollout_tests/presumed.rs` holds the gate's half; no case holds the two reads, whose access RB-wave marks `TBD - BLOCKS EXECUTION`.

### 6. The checks ahead of a `Start` and a `Rollback`

Ahead of each `Start` and each `Rollback` the controller checks the release and the authorization against what it can read, because the gate accepts faults that a person can make. A review listed 27 such faults. Read against the gate's code and its cases, with nothing run for this list, the gate refuses 17 of them, accepts eight, answers one both ways, and one reading has no case.

- It refuses the five faults of the format list with the digest, its host, the family and the direction beside the reason (`a_refused_format_list_names_the_digest_its_host_the_family_and_the_build_that_reads_less` in `crates/kestrike/src/failover/rollout_tests/release.rs`), and twelve others with a bare `authorization`, `order` or `halted` (`Gate::start_head`, `Gate::start`). Two of the twelve, an end far above its clock, it refuses only where the phase was opened under a finite longest life (`Bounds::new`), and one, an empty color order, is read from the code with no case.
- It accepts a missing set for a host whose report is stale at the `Start`, a host whose report names no build, an order that lacks a color of the zone, a color that no host of the zone holds, which is a fault except as the planned empty wave of RB-wave step 2's Target proof, a target that every host already runs, a host that returns on its present build, another release id for a target whose color is done, and a forward release sent as a `Rollback` under a halt. The fifth and the sixth are read from the code with no case.
- It answers another configuration digest or policy number both ways: `authorization` as a renewal of the installed id, and `Accepted` at a first `Start`, since no rule of the gate reads either field.
- A swap of two rows in every listed set is refused by the comparison with the gate's own build only where a swapped row falls outside that build's ranges (`own_build`); no case holds that reading.

The checks that refuse the accepted faults read the host reports the loop holds, fresh and stale; `zone`, `observed_us` and `gate.release` of a status document of the run that will decide the command; the directory file, for the colors of the zone's hosts; each artifact's declared format set, which `kestrike-inspect format-set` prints; and the controller's own record of the installed release's descriptor and of the file each host's unit starts. `an_order_without_a_zone_color_reads_done_and_reaches_that_color_under_another_id_alone` in `crates/kestrike/src/failover/rollout_tests/release.rs` and `a_digest_the_list_lacks_passes_the_start_under_a_stale_report_and_halts_the_wave_once_fresh` in `crates/kestrike/src/failover/rollout_tests/ways_on.rs` show what two of the accepted faults cost: a color left on its build behind `Done`, and a wave that halts at the first fresh report.

This tree holds no file form of a release: `Release` in `crates/kestrike/src/failover/rollout/gate.rs` is a value that its caller builds in memory, no built part writes one to a file or reads one from it, and the form that a person hands the controller, with a reader that refuses the faults above, is the contract's to define.

### 7. The preconditions of a host's move that the gate does not hold

A move of a host outside the gate has thirteen preconditions in RB-wave step 3. At a first `HostMove` the gate holds three whole and three in part (`Gate::host_move`, `Gate::open`, `Gate::joins`), and the controller alone holds the other seven.

- Whole: the host owns no shard, no transfer goes onto it while the move stands, and each owner it stands by for can lose it.
- In part: a set for each fresh host's build under an installed release, the view that still lists the host, and the stored format of the shards the host stands by for against the installed target's write range.
- The controller's alone: a fresh report of the moved host, the two lists of builds read again, the record of the format comparison, the check of the deployment, that no other writer gives the host a shard before its restart ends, the hold of RB-wave step 2's action standing from before the read of the two lists until the move has ended, and the evidence that the `directory_version` and the shard list of that read stay in force until the move has ended.

`a_first_host_move_reads_each_fresh_host_s_build_against_the_installed_release_and_no_stale_report` in `crates/kestrike/src/failover/rollout_tests/moves.rs` shows a move accepted on a stale report. The gate accepts a first move only on a view that holds a verified inventory of the zone's shard records, which the zone loop's survey does not build, so through the loop each first `HostMove` reads `inventory` (`a_host_move_is_refused_on_the_loop_s_view_which_reads_the_directory_s_shards_alone` in `crates/kestrike/src/failover/zone_loop_tests/deploy.rs`).

### 8. Orders rise over the controller's own restarts

The controller gives each `Start`, `Rollback` and `Resume` an order that rises over its own restarts, and it passes the record of the gate it replaces. An order is the `started_s` of the phase the command is sent to and a counter from 1 (`Order` in `crates/kestrike/src/failover/rollout/gate.rs`). The gate decides each order once: it answers a copy of its highest command with that command's first answer and every other command at or below that order `overtaken` (`Gate::ordered`), so a refused command goes out again under a new order.

The loop refuses a reopen at or below its open phase's `started_s` and a command above it, and it compares nothing across processes. A controller that opens a new loop at or below an earlier loop's number reads `overtaken` for each new command where the record came along; where it did not, a late copy of an old command under the new loop's number is decided as a new one. The highest order travels in the record alone, so the gate of a successor that takes no record holds a floor at the number of its loop's first open, which refuses every order of a phase below that number: the loop's first open sets it where it names `Predecessor::Unread`, and a gate's first rebuild that takes no record sets it behind an open that named `Predecessor::Read` too (`ZoneLoop::rebuild_deploy`; condition 16 names the case that shows it). No case opens a second loop at or below an earlier loop's number.

An authorization's expiry orders nothing. `a_late_copy_of_a_start_a_rollback_or_a_resume_installs_nothing_and_clears_no_halt` in `crates/kestrike/src/failover/rollout_tests/order.rs` and `a_successor_whose_clock_stands_three_days_below_takes_a_new_rollback_at_once` in `crates/kestrike/src/failover/rollout_tests/release.rs` show a late copy refused and a new command taken under two clocks.

### 9. A successor takes the record, and a log that goes alone holds one tenure a shard

A gate rebuilt from the log alone records the admitted owner and tenure of each row it restores as that shard's owner (`Gate::rebuild`). A logged restart whose shard a released handoff has since moved then reads as an owner change that no transfer of the gate explains: the first tick latches `takeover`, and a `Start` that would renew the wave reads `halted`. That reading is of the code; no case drives exactly this history from a log alone.

With the record the successor holds the restart verified and the owner its predecessor read, and the color reads `Done`: `a_successor_takes_a_logged_restart_whose_shard_a_released_handoff_moved_as_its_record_holds_it` in `crates/kestrike/src/failover/rollout_tests/handover.rs`. The log's rule keeps the case out of a log that goes alone: a restart leaves the log at the admission of a later action of its shard, and a log that keeps it beside that action is refused `Predecessor` while both stand unreleased (`a_log_that_lets_a_restart_go_at_a_later_admission_of_its_shard_rebuilds_alone_behind_a_transfer_in_flight` in the same file).

### 10. The record and the tick's admissions go in one write

The controller reads `ZoneLoop::handover` and the same tick's admissions together and writes both in one write, ahead of the next `ZoneLoop::actuate`. A new gate's first rebuild takes the record as the state and checks the log against it in one direction: each logged row repeats a row that the record holds, under the admission time the gate returned it with, and a logged row that the record does not hold refuses the rebuild `Conflict` with that row and changes nothing (`Gate::staged`). A row of the record that the log leaves out is not refused: it stands as the record holds it, and at the first rebuild behind a reopen over a latched halt it ends as an `Abandon` ends it.

So a rebuild that succeeds does not show that the record and the log are of one tick: the controller's one write is what holds that. The rebuild refuses a log that is a tick ahead of its record, and a log a tick behind it that still names a handoff the record has since released: `a_log_one_tick_ahead_of_its_record_refuses_the_rebuild_and_each_alone_is_taken` and `a_log_one_tick_behind_its_record_refuses_the_rebuild_and_each_alone_is_taken` in `crates/kestrike/src/failover/rollout_tests/handover.rs`. Each alone restores a state that the lost gate was not in: the record alone lacks the action admitted since, and the log alone lacks every halt, every verified and abandoned row and the order. Nothing in the loop reads whether the caller wrote.

### 11. An authorization's end is minted on the clock of the gate that decides it

The controller mints an authorization's `until_us` on the clock of the gate that decides the command, which is `observed_us` of a status document of that run of the loop. The gate compares one difference, `until_us` less its own clock, with 1 and with the longest life of its bounds (`Gate::start_head` in `crates/kestrike/src/failover/rollout/gate.rs`), and reads no clock's name; the reconciler's loop counts its clock from its own start. The longest life is the controller's to bound at the open: `Bounds::new` takes any nonzero life.

An end minted on another run's clock is refused `authorization` where it lies at or below the deciding clock or more than the longest life above it, and is taken for whatever life is left where it falls between: the wave then admits for a time that nobody chose, up to that bound. No case shows such an end taken; that half is read from `Gate::start_head`. `an_authorization_is_taken_up_to_the_longest_life_above_the_clock_and_refused_beyond_it` and `a_successor_whose_clock_stands_three_days_below_takes_a_new_rollback_at_once` in `crates/kestrike/src/failover/rollout_tests/release.rs` show the bound and the two clocks. A wave that a successor took with the record stands lapsed until a command under a new order renews it, so no end of an earlier clock admits there.

### 12. The log beside a record names only rows that the record holds

The log that a new gate takes beside a record names only rows that the record holds, each under the admission time the gate returned it with. A record that a successor takes holds no verified handoff (`Gate::parted`), no restart whose evidence an install of another release id ended outside its spacing (`Gate::forget`), and no abandoned action whose last reader has gone (`Gate::shed`). The controller lets each of these go from its log, and a log that still names one refuses the rebuild `Conflict` with each later record. The rows that `ZoneLoop::unreleased` gives at the place of the record's reading always pass.

An empty log stands for them, except beside the record of a gate in a reopen's rebuild wait, whose first rebuild ends each unreleased action that the log leaves out, as an `Abandon` does. The cases are `a_log_one_tick_behind_its_record_refuses_the_rebuild_and_each_alone_is_taken`, `a_gate_hands_on_no_abandoned_action_whose_tenure_a_tick_read_over_and_its_heir_refuses_a_log_that_names_it` and `a_new_gate_that_takes_the_record_of_a_reopen_s_rebuild_wait_ends_each_row_its_log_leaves_out` in `crates/kestrike/src/failover/rollout_tests/handover.rs`. No case pairs a record with the logged restart that another install ended; that refusal is read from `Gate::staged`.

### 13. A gate takes a record once

A gate takes a record once, at its first successful rebuild. A rebuild of a gate that stands seeded reads no record and adds each logged row that it does not hold, unreleased and, for a transfer, counted as sent (`Gate::rebuild`, `Gate::staged`). So the controller never gives a record with an empty log and then, in a second call, a log of another tick: the second call restores what the refused pair of condition 10 would have, a handoff that the record held verified or an action whose tenure is over.

`a_rebuilt_gate_keeps_its_own_record_through_a_failed_and_a_repeated_rebuild` in `crates/kestrike/src/failover/rollout_tests/complete.rs` shows that a seeded gate reads no handed record, and `a_later_rebuild_whose_log_names_a_row_that_left_restores_it_and_no_copy_of_it_leaves` in `crates/kestrike/src/failover/rollout_tests/left.rs` shows a row that such a call restored. No single case makes the two calls in a row.

### 14. A `Resume` and the `Start` of a repair release are queued together, or neither

One operation of the controller queues a `Resume` and, behind it, the `Start` of a repair release under the higher of two new orders, between two actuations of the loop; or it queues neither. The gate clears the halt at the `Resume` whatever a later command of the tick answers (`Gate::command`), and a `Start` under a halt reads `halted`, so the two share one tick in that order. `ZoneLoop::command` takes one command a call and can refuse the second `Full`, `Oversized` or `Ahead` with the first already queued, and the loop has no call that withdraws a queued command.

Where the `Start` is refused or missing, the tick latches the halt again only where its cause stands on that tick's view. `a_resume_beside_a_refused_start_of_another_id_leaves_the_build_halt_latched` in `crates/kestrike/src/failover/rollout_tests/ways_on.rs` shows the refusals that leave it latched on a fresh report, and `a_resume_beside_a_refused_start_holds_stale_where_the_offending_host_holds_no_restart` in `crates/kestrike/src/failover/rollout_tests/release.rs` shows the gate under the installed release with no halt while the offending report is stale. `a_rollback_refused_oversized_and_a_resume_refused_full_or_closed_reach_no_phase_and_keep_the_halt` in `crates/kestrike/src/failover/zone_loop_tests/deploy.rs` shows that a command refused at the queue reaches no phase. No case queues a `Resume` and then has the `Start` refused at the queue.

### 15. A released restart does not prove a warm load of the admitted set

The gate releases a renewed tenure whose record named a checkpoint at admission only on an entry that holds the retention account of a warm load, and grades a cold open there `load-damage` (`unhealthy` and `graded` in `crates/kestrike/src/failover/rollout/grade.rs`). The account names no checkpoint. A tenure that opened cold where no tick read it, saved a checkpoint of its own and then restarted warm over that checkpoint reports the same account as a tenure that loaded the set it was admitted over, and no field of the host report tells the two apart.

`a_renewed_tenure_that_opened_cold_halts_the_load_where_the_admitted_record_named_a_checkpoint` in `crates/kestrike/src/failover/rollout_tests/rules.rs` holds the cold open that a tick reads; no case holds the one that no tick read. A controller that counts a wave's restarts as warm takes that from the host's own record of its recovery, which this tree does not carry across a process end.

### 16. Behind an open that named its predecessor read, the log goes alone only over a record with no halt

Behind an open that passed `Predecessor::Read` the controller gives the log alone only where the record it holds shows no halt. A rebuild that takes no record takes no halt, and that open presumed none (`Gate::rebuild`, `ZoneLoop::open_deploy`): the gate restores each logged row unreleased and sends its copy again where the delivery checks pass. The log alone also names each action that the lost gate can still have in flight and none that an `Abandon` ended. Where the controller's record shows neither that condition nor the condition of the record's way on, it sends no further rebuild, leaves the phase in its rebuild wait and escalates.

`a_first_rebuild_that_takes_no_record_holds_the_number_of_the_loop_s_first_open_as_its_floor` in `crates/kestrike/src/failover/zone_loop_tests/deploy.rs` shows the gate of a `Read` open and no record standing with no halt, and `a_loop_ended_in_order_hands_its_successor_the_gate_s_last_state_with_its_halt_or_with_none` in the same file shows the halt that the record brings. No case runs the fault whole: a `Read` open, a record that holds a halt, a rebuild from the log alone and a copy that leaves.

## The controller's rules by step

Each heading below names a step of a runbook, and each item under it names a field of that step. The sentences of an item stood in that field of that step and stand here word for word, in the runbook's order. A paragraph of an item holds the sentences of one paragraph or one list item of the field. In a sentence, "this step", a bare step number, "the Action" and "above" name the runbook's step, its fields and its order, and a link leads where it led from the runbook. A sentence that opens with a lower-case letter opened its field.

The actor of each sentence is the controller, its record, its log or its queue. No program of this tree follows one of these rules: each is a statement of the runbook that the controller's contract has to take up or replace.

### Step 2 of RB-wave: Start the wave

- **Action:** The hold's two parts on formats 5 to 7 read the target's declared shard record write range alone: the part on runs stands only where that range ends below 7, and the part on writes stops no write of a format inside that range.

### Step 3 of RB-wave: Watch the wave

- **Action:** That record and that log are one reading, which the controller writes in one write ahead of the next `ZoneLoop::actuate`.
  The controller keeps a wave's restart in its log until the release's last color reads `Done`; the restart leaves earlier at the admission of a later action of its shard, at the install of another release, unless unreleased or inside `{wave_spacing_us}`, and with its host or its shard.
  A handoff leaves at its release, and an abandoned action once a record that holds it abandoned is written.
  The entry is one write with the `ZoneLoop::handover` reading taken at the same place, as the start order above states for a record and its log.
  A read taken behind a later `ZoneLoop::actuate` can lack an action of the displaced phase, since the deploy phase of that actuation grades the gate's actions and an action it verifies leaves the set; such an action is released, and the log owes it no row.
  The read gives each action under its logged admission time, so the entry repeats the row as the gate holds it (`Gate::logged`).
  Where a survey displaced the outcome, the controller makes the entry ahead of the loop's next `ZoneLoop::actuate`, whose deploy phase is the first that can send the action.
  Where the deploy phase of the next `ZoneLoop::actuate` displaced it, that phase can already have sent the first copy of an action that the displaced phase admitted: the controller makes the entry at once, and a loop lost between that phase and the entry can leave a request in transit that neither the log nor the last `ZoneLoop::handover` reading shows, which the controller records at the successor's open.

### Step 6 of RB-wave: Resume

- **Deviation:** The controller's last read of `ZoneLoop::handover` names the target for the shard where that read stands behind the tick that recorded the target, a tick of the gate's rebuild wait included, which `ZoneLoop::handover` reads too; where that read stands ahead of that tick, the controller's record names the earlier owner and the read below shows a changed owner.
  A halt behind such a rebuild can stand for the ended handoff alone or for a noted change of another shard as well, and the gate names neither: the controller's record of the rebuild names each sent handoff that its log left out.

### Step 2 of RB-rollback: Submit the rollback

- **Action:** The hold's two parts on formats 5 to 7 read the earlier artifact's declared shard record write range alone: the part on runs stands only where that range ends below 7, and the part on writes stops no write of a format inside that range.

### Step 1 of RB-emergency-stop: Stop the wave's dispatch at the controller

- **Action:** The controller is outside this repository, and the path its commands take into the gate, `ZoneLoop::command`, has no production caller on this tree (`failover/zone_loop/deploy.rs`).
