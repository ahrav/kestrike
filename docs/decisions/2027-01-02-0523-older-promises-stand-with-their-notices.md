# 2027-01-02. The older promises of nine landed changes stand beside the sentences that replaced them, each with one notice at the most

The ruling was made in place of the repository's owner.

## Reason

Nine changes that landed between 21 December 2026 and 1 January 2027 each
replaced a sentence that promised more by one that promises less. A record's
`invariant`, a guide's sentence and a head text are what a caller and a later
change are held to, and no run showed that the older words cannot be kept.
So each older promise is still owed, and it is written where it was given.
No line of the product changes with this entry.

## The rule

1. Each sentence that the nine changes wrote stands as it is, in its place.
   It says what the build does today.
2. Each older promise stands beside it as a sentence of its own, in its
   first wording, from its first word to its full stop, opened by the words
   "An older promise of this place, still owed:". It binds, and this entry
   takes none back. The catalog `verification/obligations.json` is the one
   exception: a record credits by the names of its cases and reads no
   sentence, so a case that shows a promise broken could earn credit for
   that promise there. An older promise that a record gave stands word for
   word in an open row of kind `disagreement` under `verification/intake/`.
3. Behind an older promise stands one notice at the most: `NOT KEPT`, one
   case of this tree by its full name, and what that case observes, in one
   sentence. The notices stand in this entry and in the open rows. Where no
   case of the tree shows a promise broken, no notice stands.
4. A copy in a guide, a head text or a doc comment carries the promise and
   the name of this file, and retells nothing.
5. An account of a check says what the check asserts, read from its lines.

## Later decisions beside an older promise

Where a later decision states what the build does and an older sentence
promises otherwise, the two stand so: the later entry says what the build
does today, and its cases hold that; the older promise is still owed; the
later entry does not take it back. Four such pairs stand. Each line names
the later entry by its title and the one requirement of the older sentence
that is outstanding.

- "The program's word `put` puts its object again behind an attempt that
  ended `Published` under a session it did not read, and returns its last
  attempt that ended `Published`" (`docs/DECISIONS.md`, 2026-12-30).
  Outstanding: the word ends at its first `Published` and answers by the
  last of its attempts.
- "The program's word `put` submits the same object again by its caller's
  decision, the served start and not the check keeps the owner of its last
  two puts, and the arm of `check requests` can be left out"
  (`docs/DECISIONS.md`, 2026-12-30), which under `restart` and `takeover`
  lets each object other than the last put's read whole or `Missing`.
  Outstanding: each get reads complete with the expected digest, under
  every arm.
- "The hosted configuration takes one slot that lists each endpoint that may
  serve its shard, the owner and each standby, with one client and one peer
  for each" (`docs/DECISIONS.md`, 2026-12-27), which names the clients where
  the slot list stands over the peers. Outstanding: each refusal of the
  driver's rule of a slot list over the clients names the slots.
- "The C program's step `put` puts its object again behind an attempt that
  ended published under a session it did not read, and answers with its last
  attempt that ended published"
  (`docs/decisions/2027-01-01-0214-c-program-put-again-behind-an-unread-session.md`).
  Outstanding: the step ends at its first published attempt, and its fact
  names the last attempt's ending.

## The nine

Each place is named with the commit whose first parent holds the older
words. A record's older words stand in the open row named beside it.

1. The word `put` of the hosted program ends at its first `Published` or at
   its limit and answers by the last of its attempts, and its reply states
   the count of its attempts.
   - Record `b-program-words`: "the word put by the last of its attempts"
     (`f1be54fa14e5`), row
     `disagreement-b-program-words-put-answers-by-its-last-attempt`.
   - `docs/client-host.md`, the bullet on `Busy` and `Unknown`: "until one
     attempt ends `Published` or `--limit-ms` leaves no time for a further
     one, and its reply states the count of its attempts" (`f1be54fa14e5`).
   - `docs/agents/hosted-client.md`, the paragraph on the program's words:
     "it ends at the first `Published` or at that limit with the last
     attempt's ending" (`29390261b35a`).
   - The head text of `crates/kestrike/src/bin/kestrike-client.rs`, the
     entry of `put`: "It ends at the first `Published` or at that limit,
     with the last attempt's ending as its answer" (`200f90300c63`).
   - The head text of `crates/kestrike/src/native/hosted/words.rs`: "until
     one attempt ends `Published` or the step's limit leaves no time for a
     further one" (`200f90300c63`).

   NOT KEPT:
   `native::hosted::words::tests::a_put_that_published_unread_and_was_then_left_unanswered_replies_with_its_published_attempt`
   observes a reply that opens `ok put=101.10:Published` and counts two
   attempts or more, the later one sent to a successor that answers nothing.

   Of a put of which no attempt published, the cases
   `a_put_the_owner_refuses_is_put_again_and_its_reply_names_the_last_status`
   and
   `a_put_refused_and_then_left_unanswered_names_the_status_of_its_latest_refusal`
   of `crates/kestrike/src/native/hosted/words_tests.rs` assert that the
   reply opens `failed code=check:put put=100.10:`, counts two attempts or
   more and holds `refused=30`, the second also that the put fact does not
   read `Failed`; neither asserts which attempt the fact names, nor that
   attempt's time.
2. Under `check requests` each get is complete with the expected digest,
   under every arm.
   - Record `b-program-words`: "each get complete with the expected digest",
     with no arm named (`56b6ef5fa27d`), row
     `disagreement-b-program-words-each-get-complete-under-every-arm`.
   - The head text of `crates/kestrike/src/bin/kestrike-client.rs`: "the
     gets of all of them read `Complete` with the digest of the bytes the
     seed gives" (`56b6ef5fa27d`).

   NOT KEPT:
   `words::check_requests_under_an_arm_holds_the_owners_of_the_last_two_puts_and_their_tenures`
   of the test target `client_cli` observes, in its first row, a status
   under `restart` with the gets of the fill set and of the first put at
   `Missing` and `ok` true.
3. A lay that failed behind its link removes the mark it linked.
   - `docs/client-host.md`, the row of the mark that was not lifted: "A lay
     that failed behind its link removes the mark it linked; where that
     removal failed too, the mark can stand, and it then refuses the next
     start over that directory." (`3cd9b10c85b4`).
   - The doc of `OwnerLock::lay_boot_mark` of
     `crates/kestrike/src/bind/boot_mark.rs`: "`Step` where it links nothing
     or the look fails, behind which the lay removes its own mark where that
     still stands" (`22f2af9ec285`).

   NOT KEPT:
   `bind::boot_mark_tests::a_lay_answers_only_where_its_file_stands_at_the_name_behind_the_directory_s_sync`
   observes, behind a look that found the entry at the mark's name on
   another mount, no step of a removal and the laid entry at the name.
4. The refusals of the request driver's own rule of a slot list over the
   clients name the slots.
   - Record `b-configuration-refuses-invalid-sizes`: "the refusals of the
     request driver's own rule of a slot list over the clients, and of a
     declared number that is no shard number, name the slots"
     (`4d9147f8049b`), row
     `disagreement-b-configuration-refuses-invalid-sizes-slot-refusals-name-the-slots`.
   - `docs/agents/hosted-client.md`, the refusal column of the row `slots`:
     "each list that the request driver's own rule of a slot list refuses
     over the one client, which is every list but one slot that holds
     endpoint 0 alone" (`167e14e6120e`).
   - The doc of `ConfigError::Slots` of
     `crates/kestrike/src/native/hosted/config.rs`: "The slot list is not
     one the request driver's own rule, [`slots_stand`], takes over the
     clients, or a slot declares zero, which is no shard number."
     (`46d1b1e46229`).

   NOT KEPT:
   `native::hosted::config_tests::every_bound_of_the_configuration_is_refused_by_its_field_s_name`
   observes that a slot of an owner and its standby with no client for the
   standby is refused under the field `clients`.

   That this runtime takes one slot that holds endpoint 0 alone is a rule,
   which the decision "The hosted configuration takes one slot that lists
   each endpoint that may serve its shard, the owner and each standby, with
   one client and one peer for each" (`docs/DECISIONS.md`, 2026-12-27)
   replaced.
5. When the policy record of an endpoint that holds no fault leaves up,
   each other endpoint of its slot starts anew, and the standby serves
   within twice the opening time of the former owner's leaving.
   - Record `b-sessions-with-every-owner`: "the record of each other
     endpoint of its slot, and of no endpoint of another slot, holds no
     failed opening", and "the standby serves within twice the opening time
     of the former owner's leaving" (`deaa11fc509c`), row
     `disagreement-b-sessions-with-every-owner-standby-behind-a-leaving`.
   - The head text of `crates/kestrike/src/net/driver/mod.rs`: "the records
     of its slot's other endpoints start their backoff anew", and "a standby
     is opened within one opening time of the owner's leaving"
     (`deaa11fc509c`).
   - The head text of `crates/kestrike/src/net/driver/router.rs`: the
     bullet's part RESET BY THE SLOT, to the bullet's end (`deaa11fc509c`).
   - BOUNDED of the head text of `crates/kestrike/src/net/driver/policy.rs`:
     "no later than one opening time behind the turn in which another peer
     of its slot left up" (`deaa11fc509c`).

   NOT KEPT, a failed opening that stays:
   `net::driver_tests::owners::a_deposed_endpoints_leavings_leave_a_dark_mate_its_backoff_while_another_endpoint_serves`
   observes waits of one, two and four opening times behind a dark
   endpoint's first three failed openings while another endpoint's record
   leaves up once an opening time.

   NOT KEPT, a service behind twice the opening time:
   `net::driver_tests::owners::a_standby_that_answers_at_a_deposed_tenure_behind_the_leaving_is_opened_again_one_opening_time_later`
   observes a standby's READY at a deposed tenure one opening time or more
   behind the leaving and its next opening due one opening time behind that
   READY, and holds the slot's put to twice the opening time behind that
   READY.
6. The snapshots of a failing link and of a silent owner differ in the count
   of failed polls and the last failure and in no other member.
   - Record `hosted-counters-tell-a-failed-poll-and-a-port-recovery`: "in
     the count of failed polls and the last failure and in no other member,
     and nine turns that each fail their receive count nine failed polls"
     (`aa1032da0a8a`), row
     `disagreement-hosted-counters-tell-a-failed-poll-and-a-port-recovery-no-other-member`.
   - The property comment of the case in
     `crates/kestrike/src/native/hosted/runtime_tests/further_counts.rs`:
     "They differ in the count of failed polls and in the last failure, and
     in no other member." (`aa1032da0a8a`).

   No notice. The case
   `native::hosted::runtime_tests::further_counts::a_link_that_fails_the_client_s_calls_reads_otherwise_than_an_owner_that_stays_silent`
   takes each snapshot's rise over the nine stepped turns in the total's
   place on every run, for both sides.
7. The step `put` of the C program ends at its first published attempt or
   at its limit, and its fact names the last attempt's ending.
   - The head text of `crates/kestrike-c/native/c_client.c`: "while that
     leaves time ahead of the step's deadline, until one attempt ends
     published", and "The put's fact names the last attempt's ending"
     (`98b352529ddd`).
   - `docs/agents/c-interface.md`, the paragraph on that program: "until
     one attempt ends published or the step's limit leaves no time"
     (`98b352529ddd`).

   NOT KEPT:
   `program::a_put_published_under_a_session_it_did_not_read_is_put_again_and_its_published_attempt_stands`
   of the test target `c_client` observes the reply
   `ok put=102.9:Published us=1000 attempts=3` to a put whose three attempts
   end published, failed and unknown.

   No record of `verification/obligations.json` gave this promise, so no
   row stands for it.
8. No call of the driver allocates.
   - Records `b-driver-generic-over-datagrams` ("no call of the driver
     allocates"), `b-every-request-ends-once` ("no call of the driver
     allocated", and in its `reference` "the thread's allocation count
     around every call of the driver") and
     `b-client-serves-after-owner-relaunch` ("no call of the driver
     allocated") (`1da895a25b60`), rows
     `disagreement-b-driver-generic-over-datagrams-no-call-allocates`,
     `disagreement-b-every-request-ends-once-no-call-allocated` and
     `disagreement-b-client-serves-after-owner-relaunch-no-call-allocated`.

   No notice. Limits says which histories assert the count.
9. At the last generation, and there alone, the first ticket of a reused
   entry retires its entry and the second submit is refused.
   - Record `b-table-is-bounded-and-generations-do-not-cross`: "at the last
     generation, and there alone, the first ticket retires its entry and
     the second submit is refused" (`bce20d1402aa`), row
     `disagreement-b-table-is-bounded-and-generations-do-not-cross-last-generation`.

   No notice. At the last generation the proof
   `a_stale_ticket_of_a_reused_entry_reads_gone` of
   `crates/kestrike/src/net/driver/table_kani.rs` asserts the lend, the
   first submit with its ticket's generation, the cancellation and the
   refusal `Busy` of the second submit, and it returns at that refusal,
   ahead of the first ticket's take. The proof and its control
   `a_planted_take_that_ignores_the_generation_reads_another_request_s_terminal`
   pass through one state, a table of two entries with one entry lent and a
   first request cancelled while it is queued in the other, behind which
   the control returns with no assertion where a call is refused.

## READ IN THE SOURCE AND SHOWN BY NO CASE

Each line is a road on which the source does otherwise than an older
promise says and which no case of the tree takes. The number is the
promise's.

- 1: `put_again` of `crates/kestrike/src/native/hosted/words.rs` returns at
  a submit that the table refuses for another cause than `Busy`.
- 2: `check` of `crates/kestrike/src/native/hosted/words.rs`, through
  `spared`, passes under `restart` and `takeover` a get of an earlier
  put's object that read `Missing` beside a fill set read exact.
- 5: `Router::qualifies` of `crates/kestrike/src/net/driver/router.rs`
  gives no recovery to the leaving of a generation that was not seen
  holding the slot's route and does not hold it, so `Router::recover`
  writes no other endpoint's record there.
- 5: `Router::rekeyed` of that file starts every endpoint's record anew
  behind a rekey's commit, those of each other slot among them.
- 5: `Router::counted` of that file, inside a recovery, takes the record of
  an endpoint that reads up and whose READY names another shard than its
  slot declares down as an unrouted refusal does.
- 6: `quiet_link` of
  `crates/kestrike/src/native/hosted/runtime_tests/further_counts.rs` reads
  `poll_turns` behind turns that ran free ahead of the nine stepped ones,
  so two runs' totals can differ.

## Three lines of the proof's file

`crates/kestrike/src/net/driver/table_kani.rs` keeps its bytes with this entry, since a proof's result stands
on them. Three lines of text that `main` holds in that file read
otherwise there now. They stand below as `main` wrote them, each with its
place, and they come back into the file with its next run of the proof.

Line 9, in the head text:

```text
//! `a_polling_call_for_a_driven_request_keeps_the_bound_and_its_ticket_to_its_own_request` starts from a request the polling side holds and runs one symbolic call of `next`, `admitted`, `retired` or `publish`; `publish` reaches the table for the driven entry alone. The model counts the starts and holds each start to the next number of that count, from 1. A report carries its entry's generation and any dispatch number, and the model expects it to apply under the number of the entry's last start alone: a publication under another number comes back whole and then goes under its start's own. `a_stale_ticket_of_a_reused_entry_reads_gone` runs the table's own calls to a reused entry, and `a_planted_take_that_ignores_the_generation_reads_another_request_s_terminal` runs the same calls on [`Table::forgetting_generations`], where its cover shows the stale ticket's take returning the second request's terminal. `a_planted_take_behind_a_driven_request_s_retirement_reads_the_next_request_s_terminal` runs the planted table of one entry through the polling side's calls to the same cover.
```

Line 11, in the head text:

```text
//! Bounds: two entries, any initial generation, buffers of no byte, gets alone. Two symbolic calls in sequence and a symbolic call behind any other prefix exceed 12 GiB in the solver; `net::driver::table_sequences_tests` walks every sequence of six calls over a closed argument set. Neither piece holds two or more symbolic calls in sequence, or a symbolic call from a state other than the fresh and the driven one. The harness calls none of `Table::unlend`, `Table::release`, `Table::unstarted` and `Table::contain`, and calls `Table::closed_by` and `Table::put` only as the table's own calls run them, `closed_by` inside its lend and its put and `put` inside its submit, on the loan that submit made: no caller holds a lent buffer or a taken terminal ahead of a proof's one call, and no start of a proof goes back. No path of the two one-call proofs has a `Busy` refusal or a late result either. The walk alone holds those six: an unlend, a put through a caller's loan, a release, a start that goes back, a `Busy` refusal and a late result. Beside those, no path of the two one-call proofs reaches a cancel of a live request, a turn's notice of a cancel, a turn that finds a queued request at its deadline, a retirement that applies or a stop that ends a request, so the model's writes behind those five are checked by neither proof; the walk holds them as well. A proof starts one request at most, so the model's count holds the first start's number alone: that a later start bears a higher one is the walk's. `Table::contain` is called by neither the two proofs nor the walk, and neither calls `Table::closed_by` directly: the cases of `net::driver::table_tests` hold what a containment ends and refuses and read `closed_by` itself, and the walk holds the cause a closed table refuses with. The harness calls none of the rekey's four methods either, `Table::ask_rekey`, `Table::rekey_answer`, `Table::decide_rekey` and `Table::rekey_awaited`, so no proof asks a rekey: `net::driver::table_rekey_tests` walks every sequence of six calls with a rekey among them and holds the rekey's place among the queued requests.
```

Line 617, the doc of the proof `a_stale_ticket_of_a_reused_entry_reads_gone`:

```text
    /// On the table as it stands, the first ticket of a reused entry reads `Gone` at any initial generation, and the second ticket names a higher generation. The table refuses the calls at the last generation alone, where the first ticket retires its entry.
```

## What can change an older promise

This part is for the nine promises of this entry alone. The rules on landing
and on guidance stay on the page `docs/DECISIONS.md`. What can change one of
the nine is a proof that can be played again, and nothing else: a case or a
proof of this tree, started by a command that a reader can run, that fails
on the older words for a cause the product cannot remove. A comparison of
two texts, a reviewer's answer and the behaviour of newer code are no such
proof. Until one stands, the older promise stands.

## Limits

A notice is text: no check reads it, and no check holds a notice to the case
it names. A case that a notice names shows the state that the notice names,
and no more.

An open row of kind `disagreement` holds no `holds` and no `corrected`: the
admission refuses a `holds` beside a `corrected` that does not read true. So
the words that a promise is still owed stand in the row's `disagrees`.

Promise 3. That the file a lay pinned, with a link left, need not be the one
at the mark's name is a limit that `crates/kestrike/src/bind/boot_mark.rs`
states, with the decision "The window between a removal's look and its
unlink stays a limit of the mark of the boot"
(`docs/decisions/2026-12-31-0848-boot-mark-removal-window.md`).

Promise 8. `crates/kestrike/src/instrument.rs` counts the calling thread's
heap allocations. The scene of `crates/kestrike/src/net/driver_tests.rs`
adds that count around each call of the driver that a method of the scene
makes, and the simulated link keeps its own out. A call that a case makes
on the scene's driver by itself stands under no count. 270 histories of the
test target `net_unit` run that scene. 248 of them assert the total to be
zero, by the scene's `drain` or by the line
`assert_eq!(scene.allocated, 0, "no driver call allocated")`: each fails at
that assertion with an allocation planted by hand in `Driver::turn`. 22
count and assert nothing. One unwinds inside its scene on purpose:
`net::driver_tests::sessions::a_control_kept_past_an_unwound_relaunch_scene_holds_no_pending_command`.
The 21 others are negative controls of `net::driver_tests`, each of which
ends in its expected panic ahead of a reading of the count:

- `invalidates::negative_control_a_deferral_test_that_reads_the_table_to_its_mark_reads_past_the_invalidates_sent`
- `negative_control_a_copy_out_that_drops_the_last_fragment_fails_the_byte_comparison`
- `negative_control_a_request_without_its_deadline_never_ends`
- `negative_control_any_invalidated_acknowledging_the_oldest_invalidate`
- `purges::negative_control_a_holder_that_needs_room_in_the_reply_ring_leaves_no_holder_beside_a_full_ring`
- `purges::negative_control_a_purge_ended_at_any_holder_fails_at_a_live_owner_s_slow_page_write`
- `purges::negative_control_a_purge_kept_at_the_route_stays_pending_behind_the_later_tenure_s_holder`
- `purges::negative_control_a_route_ending_in_the_turn_s_step_loses_the_poll_s_acknowledgment`
- `purges::negative_control_a_route_ending_shown_as_silence_opens_no_session_in_its_turn`
- `purges::negative_control_a_route_ending_written_acknowledged_names_no_failed_purge`
- `purges::negative_control_a_waiting_purge_that_the_driver_sends_again_leaves_a_second_frame`
- `questions::negative_control_a_holder_counted_as_the_owner_s_voice_hides_a_dropped_session_s_silence`
- `questions::negative_control_a_holder_counted_as_the_owner_s_voice_hides_the_silence_of_a_cancelled_get`
- `questions::negative_control_with_no_question_a_get_at_an_owner_that_read_its_volume_retired_waits_on`
- `refused_sends::negative_control_a_pass_that_offers_each_invalidate_behind_a_refused_one_spends_eighteen_request_fields`
- `sessions::negative_control_a_cancel_weighed_as_a_wait_shows_silence_behind_a_cancelled_get`
- `sessions::negative_control_at_a_zero_floor_the_long_put_ends_unknown`
- `sessions::negative_control_with_an_exponent_never_reset_the_second_relaunch_backs_off_above_its_floor`
- `sessions::negative_control_with_the_silence_trigger_held_to_gets_puts_alone_open_no_session`
- `sessions::negative_control_with_the_silence_trigger_off_no_session_opens_after_a_relaunch`
- `sessions::negative_control_with_the_silence_trigger_off_no_session_opens_behind_the_owners_last_datagram`

Promise 9. No run of the Kani lane stands behind the proof as it is
written: its result under Kani reads not known.
