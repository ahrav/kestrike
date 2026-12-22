# What a copy of a wave's request does at its owner

Base: `main` at `c8ab5054a947`. The gate admits an action, the deploy phase seals one request for the action's
owner host and hands it to the transport, and the owner's ledger classes the copy that arrives
(`Ledger::admit` in `crates/kestrike/src/failover/planned/request.rs`). This file follows each of the owner's
answers to what the gate then counts, admits and publishes, for an action the gate still holds unreleased and for
one it has abandoned. Lists, order and the sentences judged were fixed ahead of the first case.

Kinds: every row below is read for a restart. Rows 1, 3 and 5 are also read for a transfer at the owner's
driver. Rows 6 and 7 have no driver case of a transfer, and the gate's readings of an abandoned action are read
for both kinds where the section says so. Everything else of the transfer is unread.

## The owner's ten answers

"Mark" is the owner's report entry for the shard, `entries.exit`. "Spends the copy" means the answer raises the
tenure's sequence mark, so the same copy and every copy below it read `LowSequence` from then on. A ground
"case" is a case of the owner's driver, with the kind it runs. A ground "ledger" is a case of `Ledger::admit`
alone, which reads no kind, so it holds for both kinds and says nothing of the driver.

| Row | Answer | When | What the owner starts | Mark | Spends the copy | Ground |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | `Accept` | a serving tenure that the request binds, with no operation and no roll running, at a sequence above every one it has seen | a drain. A restart ends in the withdrawal and one restart at `E + 1`, or resumes in place: no standby named, a capture that cannot publish, the deadline. A transfer ends in the withdrawal and the transfer write, or resumes in place, or restarts once on a refused write | `received`, `draining`, `withdrawn`, then `restarting-*`; or `resumed-*` | yes | case, both kinds; ledger |
| 2 | `Repeat` | the request names the tenure's latest accepted operation, running or ended | nothing | the standing mark of that operation | yes | case, restart; ledger |
| 3 | `Stale` | the request binds an earlier tenure of this owner | nothing | none | no | case, transfer; ledger |
| 4 | `NotOwner` | another owner, another shard or a later tenure | nothing | none | no | ledger |
| 5 | `Busy` | another requested operation or a roll runs | nothing | none for this operation | yes | case, transfer under a roll; ledger |
| 6 | `NotServing` | the tenure is ahead of its boundary, recovering, withdrawn or closed | nothing | none | yes | ledger |
| 7 | `LowSequence` | a sequence at or below the mark | nothing | none | no | case, restart; ledger |
| 8 | `Consumed` | the request names an earlier accepted operation of the tenure | nothing | none for this operation: the entry holds the latest request | yes | ledger |
| 9 | `Full` | the tenure holds 64 accepted operations | nothing | none | yes | ledger |
| 10 | refused by `decode` | a wrong length, tag, schema, kind, field or addressee | nothing | none | no | case |

The cases behind this table are existing ones, run at the base (33 names, in the last section). Only an accepted
request reaches the owner's exit tracker (`Duties::admit_request` in `crates/kestrike/src/host/duties_roll.rs`),
so nine of the ten answers leave nothing a report can show for the operation.

## Behind each answer, for an action the gate holds unreleased

The deploy phase sends a copy again only after a delivery the transport did not accept, once the resend
interval has passed, while the record stands at the admitted tenure and no entry of the owner's report names the
operation. A delivery the transport accepted is final (`Deploy::resend` in
`crates/kestrike/src/failover/zone_loop/deploy.rs`).

| Rows | The gate behind it | Sent again | Cost to the system | The text's next act |
| --- | --- | --- | --- | --- |
| 1, restart runs | verified on the owner's fresh report at `E + 1` on the target build; the wave goes on | no need | one restart, the one admitted | RB-wave step 3 |
| 1, resumes in place | `Held` with `resumed`, then one retry under a new id and a new copy; a second resume halts `resumed-twice` | the retry is a new action | none | RB-wave step 4, then step 7's proof 4 |
| 2 | as the operation's own state | no | none | as row 1 |
| 3, 4 | the record left the admitted tenure: the delivery reads `moved`. A restart of the owner onto the target build verifies the action, whatever started it. Any other move leaves it unverified to the halt | no: the record moved | none from the copy | RB-wave step 4 on `moved`, step 5 past the bound |
| 5 to 10 | no mark and no evidence: `Verifying`, then `Halted` with `progress-unverified` at the bound. A `Resume` is accepted and the same tick latches the halt again. The delivery reads `halted` | after an accepted delivery: never. After a failed one: each interval until the halt | the wave stops. A `Rollback` of another release id is refused `busy` while the action stands, so the way back is closed as well | RB-wave step 5 gives reads for a withheld delivery. Step 6's precondition fails. Step 7 has no proof for a live owner at the action's tenure with no mark, and sends the reader to `{escalation_owner}` |

Case for rows 5 to 10: `an_unreleased_restart_whose_owner_shows_no_exit_halts_at_the_bound_and_a_resume_latches_again`
in `crates/kestrike/src/failover/rollout_tests/copies.rs`. The gate cannot tell these six answers from a copy
still in transit, and neither can a reader of the reports. RB-emergency-stop says so for its own wait
(`RB-emergency-stop.md:261-264`).

### The three answers that strand an unreleased action, from the on-call person's side

The transport accepted the copy and the owner refused it. Cases:
`a_copy_its_owner_refused_under_a_roll_verifies_by_the_roll_s_restart_or_strands_its_action` and
`an_owner_that_reads_recovering_holds_the_delivery_and_shows_the_wave_as_waiting`.

| | `Busy`, a roll ran | `NotServing` | `LowSequence` |
| --- | --- | --- | --- |
| How it comes about | the owner's roll started between its last report and the copy's arrival. A report that shows the roll withholds the copy (`busy`) | the tenure left `Serving` between its last report and the arrival. A report that shows it withholds the copy (`owner-not-serving`) | the tenure has seen a higher sequence: a loop opened at or below an earlier loop's start second, or a request sealed later arrived first |
| What the owner's report shows | `roll_active` while the roll runs; no exit for the operation | the entry's serving state; no exit for the operation | nothing |
| What ends it without a person | the roll's restart onto the target build releases the action. Onto another build the record has moved and the action stays unverified | the tenure ends and its successor's report on the target build releases the action; a tenure that serves again does not | nothing |
| `status.json` ahead of the bound | `Verifying` with `host-cap`, as a wave that waits for evidence | the same | the same |
| The gate's own verdict on a new copy | deliverable, once the roll has resumed in place | deliverable, once the entry reads serving | deliverable |
| Sent again | no: the first delivery was accepted | no | no |

From the tick the copy left to the progress bound, nothing pages and the hold alarm does not run: the gate reads
`Verifying`. At the bound it reads `Halted` with `progress-unverified`, and `wave-halted` pages. The person then
reads, in the text's order:

- the alarm's row in RB-route-deploy, 265 words into that file and 233 words long;
- RB-wave step 5, 667 words to the end of its clause on `progress-unverified`. The clause gives reads for a
  delivery the gate withheld: the reports and the attachment listings, and the standing moves. None of them
  shows a refused copy;
- step 6, 282 words to the end of its precondition, which asks that the action reads verified or was
  abandoned. The gate accepts a `Resume` all the same and latches the halt again on that tick;
- step 7, 863 words to "Where no proof holds, do not abandon: escalate". None of its four proofs fits a live
  owner at the action's tenure whose entry shows no exit.

So 1,812 words of RB-wave lead to the escalation, and no reading on the way tells a refused copy from a copy
in transit or one that never left. Meanwhile a `Rollback` of another release id is refused `busy`. The action is
one copy away from running: a copy under a later sequence would be accepted
(`a_busy_refusal_raises_the_mark_and_the_mark_never_lowers`, `a_sequence_at_or_below_the_high_water_mark_refuses`).
The module text of the deploy phase names the act the runbook has no proof for: "`Abandon` ends an action whose
copy reached no owner" (`deploy.rs:14-16`).

## Behind each answer, for an action the gate has abandoned

The gate accepts an `Abandon` of an unreleased action on any tick, under a current authorization as well, and
frees the action's slot on that tick. The cases are in `crates/kestrike/src/failover/rollout_tests/copies.rs`.
They run release 1 over a color of three hosts with both caps at one and abandon the restart of shard 2 on
host 2, which holds no verified action of the release.

| Rows | What the gate counts, admits and publishes | Cost to the system |
| --- | --- | --- |
| 1, restart runs | The abandon's tick admits the color's next host, host 5, and the flight is host 5 alone. On the tick ahead of host 2's next report the flight is still host 5 alone. On each tick that reads host 2's exit, `draining` and then `withdrawn`, the flight is hosts 2 and 5 under a host cap of one, and the gate publishes `Verifying` with no reason, no hold alarm and no halt. Behind host 2's return on the target build the wave admits the restart of shard 2 again, at `E + 1` under a new id | the cap counts one host short from the abandon's tick to the tick that reads the exit; two hosts of the color drain at once; shard 2 restarts twice toward one build |
| 1, restart runs, beside a handoff | A `Handoff` of shard 4, whose standby is host 2, is admitted on the abandon's tick. On the tick that reads host 2's exit, shard 2 (owner 2, standby 4) and shard 4 (owner 4, standby 2) each have owner and standby in the flight | two shards with no standby able to take over while their owner drains; the transfer's target is a host that is restarting |
| 1, an abandoned handoff runs | A second `Handoff` is admitted on the abandon's tick. On the tick that reads the first owner's exit the flight holds two hosts and two transfers under caps of one, and the gate publishes `Verifying` with no hold alarm and no halt | both caps count one short |
| 1, the abandoned host holds a verified action of the release | The host keeps its slot: the flight is that host on the abandon's tick, on the tick ahead of the report and on the tick that reads the exit, and the wave admits nothing (`Verifying` with `host-cap`). Behind the return the wave admits the shard again at `E + 1` | the cap holds; the shard restarts twice |
| 1, resumes in place | The host counts while its entry reads `received` or `draining` and leaves the flight at `resumed-*` (`active` in `crates/kestrike/src/failover/rollout/grade.rs`) | the cap counts one short while the drain runs and no report shows it; no restart |
| 2, 8 | nothing new at the owner | none |
| 3, 4 | nothing at the owner; the record already left the tenure | none |
| 5, 6, 7, 9, 10 | nothing at the owner, no mark | none to the shard. The reader of RB-emergency-stop step 4 gets no proof: its three proofs need a `resumed-*` mark, a later tenure or a stopped instance |

The first four rows have a case each. The fifth rests on the code place it names and on the existing case
`an_abandoned_first_action_takes_its_host_out_of_flight_until_its_report_shows_an_exit`.

## Behind each answer, for an abandoned action with a rollback admitted at its tenure

An `Abandon` and a `Rollback` of another release id on one tick are both accepted, and that tick admits the
rollback's canary for the abandoned action's host and shard at the same `(g, E)`, under another id. Both requests
then bind one tenure. Case: `a_rollback_behind_an_abandon_binds_the_abandoned_tenure_and_the_abandoned_copy_decides_its_canary`.

| Order at the owner | The owner | The gate | Cost to the system |
| --- | --- | --- | --- |
| the abandoned copy first, the restart lands on the rollback's build | `Accept`, then `Busy` or `Stale` for the rollback's copy | the restart releases the rollback's canary, whose own request started nothing; the wave goes on | one restart. The gate holds evidence for an action whose request never ran |
| the abandoned copy first, the restart lands on the abandoned release's build | the same | the canary's delivery reads `moved`; `Verifying` with `canary`, then `Halted` with `progress-unverified` at the bound; a `Resume` latches again | the rollback stops with the owner on the build it was sent to leave. The shard needs a second restart under a third release id |
| the abandoned copy first, it resumes in place while the rollback's copy arrives | `Accept`, then `Busy` for the rollback's copy, which spends it | the canary's delivery reads deliverable, and an accepted delivery is never sent again; `Halted` with `progress-unverified` at the bound | the rollback stops with nothing restarted |
| the rollback's copy first | `Accept`, then `LowSequence` for the abandoned copy, which was sealed earlier | the canary verifies on its own restart | one restart, the one admitted |

The first three rows of the gate are asserted by the case, and its side of the fourth row is the existing case
of an admitted restart. The owner's answers are asserted at its driver by
`of_two_operations_bound_to_one_tenure_the_first_to_arrive_runs_and_the_other_starts_nothing`: a restart ahead
of a later restart (`Busy`), a later restart ahead of an earlier one (`LowSequence`), and a transfer ahead of a
restart (`Busy`), with one machine started in each. No history ran the owner's driver and the gate together.

## The four questions on the abandoned copy that arrives first

1. **Does one shard restart twice?** Yes, in two ways. With the abandoned release still installed, the owner's
   restart by the abandoned copy is evidence for no action, and the wave admits the shard again at the new
   tenure although its owner already serves on the target build. With a rollback admitted at the abandoned
   tenure, a restart that lands on the abandoned release's build strands the rollback's canary, and the shard
   restarts again under a third release id. A restart that lands on the rollback's build is the only one, and
   the gate credits it to the rollback's canary.
2. **Who counts the first restart against the caps and the spacing?** Nobody, until the owner's report shows
   the exit. From the abandon's tick to that tick the flight leaves the host out, and the abandon's own tick
   admits another host. From that tick on the gate counts the host, and counts an abandoned transfer as a
   transfer. The exception is a host that holds a verified action of the installed release, which keeps its
   slot. The spacing reads the admission times of the host's rows (`Gate::check_in_place`), the abandoned row's
   among them, and holds no time for the restart that the abandoned copy started. Under a spacing of 200 the
   second restart of a host is admitted 20 after the first ended
   (`the_spacing_counts_from_the_abandoned_row_s_admission_and_holds_no_time_of_the_copy_s_restart`).
3. **What does the gate read of it, and what does it publish?** It reads the exit and puts the host in the
   flight. It publishes the pair it would publish without it: `Verifying` with no reason in a wave, `Verifying`
   with `canary` behind an abandoned canary, `Idle` with `no-wave` for an abandoned handoff with no wave
   installed. It raises no hold alarm and latches no halt, also on the ticks whose flight stands above a cap.
   It holds the abandoned row with its id, host and shard, and no document prints that an abandoned operation
   runs.
4. **What does the text tell the person to wait for ahead of the rollback?** A proof. RB-wave step 7 asks for one
   of four ahead of the `Abandon`. RB-emergency-stop abandons first and holds the zone's dispatch stopped in
   step 4 until each abandoned action shows one of three, and RB-rollback step 2 keeps its hold until then.
   The wait has no bound: the text marks the bound on a copy that never arrives `TBD - BLOCKS EXECUTION`
   (`RB-emergency-stop.md:255-260`). Words from the top of each document to the end of its proofs: 3,766 in
   RB-emergency-stop, 33,981 in RB-wave.

By the text's own order none of the costs above can occur: under each proof the abandoned request can no longer
start at its owner. They occur where an `Abandon` is decided with no proof ahead of it and a command follows
before step 4's wait ends: a controller that abandons by itself, which RB-emergency-stop step 1 names, or a
person who sends the rollback with the abandon. The gate accepts both.

## Behind a rebuild

Case `a_successor_takes_no_word_of_an_abandoned_restart_and_admits_it_again_under_its_id`. A successor gate
takes the action log, the kept owners and the members. The log holds the unverified actions, so it holds no row
of an abandoned restart. The members list the abandoned shard as one that owes its restart, as they list a shard
the wave has yet to reach. An abandoned canary is handed on as abandoned. No input says whether a copy of any
request was sent, and the live gate holds that for a transfer alone (`Gate::sent`). The successor counts the
restored rows. When the abandoned operation's exit shows in a report it counts the host and, with no row to
name the kind, one transfer. Behind the release's `Start` its wave admits the abandoned restart again, at the
same tenure and under the same id.

## A later request of the tenure spends the abandoned copy

Case `a_later_request_that_resumes_before_any_drain_spends_an_earlier_sealed_copy`, at the owner's driver. A
transfer toward a host the record does not name standby, sealed at a later sequence, is accepted, fails its
start check on the first view and resumes `standby` with no drain stage. A restart sealed earlier then reads
`LowSequence` on two of two deliveries and starts nothing, where the same restart alone restarts the tenure.
The owner's entry reads `resumed-standby` for the later request. No command of the gate sends such a request.

## Two requests of the present schema that are meant to start nothing

Both bind the abandoned tenure under an operation of their own and a deadline of 1 microsecond. S is a restart.
T is a transfer whose target is the owner itself. The cases are at the owner's driver, in
`crates/kestrike/src/host/duties_transfer_tests.rs`.

| Row | S | T | Case |
| --- | --- | --- | --- |
| alone on a serving tenure, the clock running | accepted; no machine, no drain stage; the entry reads `received` for the turn of the receipt, then `resumed-deadline`; each copy sealed ahead of it reads `LowSequence` | the same | `a_restart_with_a_one_microsecond_deadline_ends_before_any_drain_and_spends_each_earlier_copy`; T in the clock case |
| beside a running requested exit, or a roll | `Busy`; no exit of its own in the entry; the running exit ends as it does alone | the ledger reads no kind | `a_short_restart_beside_a_running_exit_or_roll_binds_busy_and_leaves_no_mark` |
| its first view on the clock sample of its receipt | its machine starts and a drain stage is entered; it resumes `deadline` on the next higher sample | its machine starts, fails the standby check and resumes `standby` with no drain stage | `a_short_restart_drains_when_its_first_view_reads_the_receipt_s_instant_and_a_transfer_to_the_owner_does_not` |
| a request of the tenure sealed ahead of it, delivered behind it | that request reads `LowSequence`, wanted or not | the ledger reads no kind | `a_short_restart_spends_a_request_sealed_ahead_of_it_and_none_sealed_behind` |
| a request sealed behind it | accepted behind it, and its `received` replaces the mark; delivered ahead of it, it runs and the short request reads `LowSequence` | the ledger reads no kind | the same case |
| a tenure ahead of its boundary, or with 64 accepted operations | `NotServing` or `Full`: no mark. A later copy is accepted once the tenure serves. At 64 none is | the same | ledger: `a_request_outside_serving_refuses_not_serving`, `a_tenure_refuses_operations_past_its_limit` |

Each use takes one of the tenure's 64 operations. The entry keeps the mark until the tenure accepts another
request or ends. No command of the gate and no step of the deploy phase sends either request.

## The sentences judged

25 sentences, listed with their places in the bet's research notes: 13 of RB-emergency-stop ("What the code
does" and step 4), 7 of RB-wave step 7's Expected invariant, 2 of RB-rollback step 2, and 3 of the module text of
`zone_loop/deploy.rs`. No case and no reading of the code contradicts one of them. Three notes:

- RB-emergency-stop and RB-rollback list the ledger's answers as repeat, consumed, busy and accept. The ledger
  has five more, and four of the nine spend the copy without starting anything (`Busy`, `NotServing`, `Consumed`
  and `Full`). For an unreleased action whose delivery the transport accepted, such an answer ends the action's
  road: nothing sends it again.
- The module text of the deploy phase says that an `Abandon` ends an action whose copy reached no owner
  (`deploy.rs:14-16`). RB-wave step 7 has no proof that fits such an action while its owner lives at the
  action's tenure.
- RB-emergency-stop says that the gate itself would accept a command after the abandons and that the
  controller's stop is the hold. The cases show how early: on the abandon's own tick.

## Limits

- The gate's cases run on the fixture zone, with reports and records written by hand to match what the owner's
  cases show. No history ran the owner's driver, the deploy phase and the gate together.
- How long a shard has no owner while its owner restarts was not measured: the owner's harness counts turns and
  reads the store's record, and gives no time from the withdrawal to the next tenure's service.
- The ticks ahead of the owner's report number two in the cases. In a zone their number is the copy's time in
  transit plus the owner's report period, and the first has no stated bound.
- The transfer was read at the owner's driver for rows 1, 3 and 5 and at the gate for an abandoned handoff
  whose owner runs it. A transfer to a lost target, a successor gate that runs an abandoned handoff and two
  gates of one zone are other work and were left alone.
- Rows 4, 6, 8 and 9 rest on the ledger's cases alone.

## The cases behind the grounds

New, in `crates/kestrike/src/failover/rollout_tests/copies.rs`, run with
`cargo test -p kestrike --test failover_unit -- rollout::tests::copies::`:

- `an_abandoned_restart_that_its_owner_then_runs_leaves_the_flight_one_host_short_and_restarts_the_shard_twice`
- `a_handoff_admitted_on_the_abandon_s_tick_leaves_two_shards_with_owner_and_standby_in_flight`
- `an_abandoned_restart_on_a_host_that_holds_a_verified_action_keeps_the_host_in_flight`
- `a_rollback_behind_an_abandon_binds_the_abandoned_tenure_and_the_abandoned_copy_decides_its_canary`
- `an_unreleased_restart_whose_owner_shows_no_exit_halts_at_the_bound_and_a_resume_latches_again`
- `an_abandoned_handoff_that_its_owner_then_runs_counts_from_the_tick_that_reads_its_exit`
- `the_spacing_counts_from_the_abandoned_row_s_admission_and_holds_no_time_of_the_copy_s_restart`
- `an_exit_no_action_stands_behind_counts_a_host_and_a_transfer_while_it_reads_received`
- `a_copy_its_owner_refused_under_a_roll_verifies_by_the_roll_s_restart_or_strands_its_action`
- `an_owner_that_reads_recovering_holds_the_delivery_and_shows_the_wave_as_waiting`
- `a_successor_takes_no_word_of_an_abandoned_restart_and_admits_it_again_under_its_id`

New, in `crates/kestrike/src/host/duties_transfer_tests.rs`, run with
`cargo test -p kestrike --test failover_unit -- host::duties::transfer_tests::`:

- `of_two_operations_bound_to_one_tenure_the_first_to_arrive_runs_and_the_other_starts_nothing`
- `a_later_request_that_resumes_before_any_drain_spends_an_earlier_sealed_copy`
- `a_restart_with_a_one_microsecond_deadline_ends_before_any_drain_and_spends_each_earlier_copy`
- `a_short_restart_beside_a_running_exit_or_roll_binds_busy_and_leaves_no_mark`
- `a_short_restart_drains_when_its_first_view_reads_the_receipt_s_instant_and_a_transfer_to_the_owner_does_not`
- `a_short_restart_spends_a_request_sealed_ahead_of_it_and_none_sealed_behind`
- `a_short_transfer_to_the_owner_spends_each_earlier_copy_and_binds_busy_beside_a_running_exit`
- `a_short_transfer_to_the_owner_meets_a_roll_a_resume_and_a_wanted_request_as_the_short_restart_does`

Existing, run at the base and cited:

- The ledger, in the library's test target (`failover::planned::request::tests`):
  `a_request_for_the_serving_tenure_is_accepted`, `a_request_for_an_earlier_tenure_of_this_owner_is_stale`,
  `a_new_tenure_of_the_host_accepts_nothing_addressed_to_the_old_one`,
  `a_request_naming_another_owner_or_a_later_tenure_is_not_owner`,
  `a_second_operation_refuses_busy_and_a_repeat_reads_the_running_one`,
  `a_request_outside_serving_refuses_not_serving`, `a_sequence_at_or_below_the_high_water_mark_refuses`,
  `a_busy_refusal_raises_the_mark_and_the_mark_never_lowers`,
  `a_repeat_raises_the_mark_and_an_ended_operation_stays_a_repeat`,
  `an_earlier_operation_of_the_tenure_is_consumed_at_any_sequence`,
  `a_tenure_refuses_operations_past_its_limit`, `a_request_while_a_roll_runs_refuses_busy_and_raises_the_mark`,
  `a_forged_or_misaddressed_request_refuses_before_any_field_is_read`.
- The owner's driver (`host::duties::transfer_tests`):
  `an_accepted_restart_request_restarts_once_with_owner_and_standby_unchanged`,
  `a_request_that_fails_before_the_withdrawal_resumes_in_place_with_e_unchanged`,
  `a_request_during_a_roll_is_refused_busy_and_starts_nothing`, `a_request_the_ledger_refuses_starts_no_exit`,
  `a_repeat_during_the_drain_starts_nothing_and_a_bad_tag_beside_it_hides_nothing`,
  `a_requested_transfer_hands_the_shard_to_its_standby_which_serves_every_acknowledged_mutation`,
  `a_refused_transfer_ends_in_one_same_host_restart`, `a_requested_restart_resumes_or_waits_by_its_first_view`,
  `linked_duties_take_each_request_the_inbox_delivered_and_a_forged_one_hides_nothing`.
- The deploy phase (`failover::zone_loop::tests::deploy`):
  `a_delivery_that_times_out_keeps_its_action_and_slot_and_resends_the_same_operation_until_a_report_names_it`,
  `a_halted_or_held_gate_resends_nothing_and_a_delivered_request_is_final`,
  `an_admitted_restart_sends_one_restart_request_to_the_owner_and_its_slot_ends_on_the_new_tenure_s_report`.
- The gate (`failover::rollout::tests::rules`):
  `an_abandoned_first_action_takes_its_host_out_of_flight_until_its_report_shows_an_exit`,
  `an_abandoned_action_s_shard_is_proposed_again_only_once_its_record_moves_to_a_new_tenure`,
  `an_abandoned_action_is_not_graded_when_its_evidence_arrives`,
  `the_transfer_count_charges_each_reported_exit_once_and_no_exit_of_an_abandoned_restart`,
  `an_abandoned_transfer_whose_exit_still_runs_charges_the_handoff_cap`,
  `an_abandoned_canary_admits_no_other_shard_of_its_release_and_another_release_has_its_own`,
  `an_action_halts_only_past_its_progress_bound`,
  `a_retry_that_resumed_in_place_refuses_a_rollback_of_another_release_until_it_is_abandoned`.
