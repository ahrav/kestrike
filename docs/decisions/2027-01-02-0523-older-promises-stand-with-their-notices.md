# 2027-01-02. The older promises of nine landed changes stand again: seven with a notice that says where they are kept and where not, and two held again by their checks

The ruling was made in place of the repository's owner. Nine changes that
landed between 21 December 2026 and 1 January 2027 each replaced a sentence
that promised more by one that promises less. A reader held each pair and
found that the newer words allow a state that the older ones forbade. No run
showed that the older words cannot be kept. So the older words stand again,
byte for byte as they stood at the first parent of the change that replaced
them, in every place that gave them. No line of the product changes with
this entry.

This entry replaces the clauses as the nine changes left them, in the
records of `verification/obligations.json` and in the files named below. It
replaces no decision on what the product does: the entries on the word `put`
of the hosted program, on the step `put` of the C program, on the arms of
`check requests`, on the boot mark, on the slot list and on standby recovery
stay as they are, and so do the contract-change rows of those changes under
`verification/intake/`.

## The form of a notice

The older sentence stands whole, from its first word to its full stop, as it
stood. Directly behind it stands the notice: `NOT KEPT`, the inputs for which
the promise is not kept, what happens there in one sentence and the case of
this tree that shows it; then `kept`, the inputs for which it is kept and
the case that shows that, or the words that no case holds it. A notice names the inputs on which the
older sentence is not kept, and no more: an input on which the build still
does what the sentence says stands in no notice, and the notice says that
the promise is kept there. In a record's
one long sentence the notice stands in parentheses behind its clause. In a
guide and in a head text it is a sentence of its own behind the older
sentence. What the newer
sentence added beside the weakening, a further arm, rule or field, stays as it
is, behind the notice. A notice takes nothing back: it does not withdraw,
limit or explain the older words. It tells a reader where a run shows
otherwise.

## The seven promises that are not kept, and where

1. The word `put` of the hosted program ends at its first `Published` or at
   its limit, and passes by the last of its attempts. Places: the record
   `b-program-words`; the bullet on `Busy` and `Unknown` of
   `docs/client-host.md`; the paragraph on the program's words of
   `docs/agents/hosted-client.md`; the entry of `put` in the head text of
   `crates/kestrike/src/bin/kestrike-client.rs`; the head text of
   `crates/kestrike/src/native/hosted/words.rs`. NOT KEPT for an attempt that
   ended `Published` under a session that the word did not read, with time
   left for the rest and a further attempt: the word puts again, and only
   where no later attempt publishes is its answer that attempt's and not
   the last one's, so that the reply of a service that is not contained
   reads `ok`. Shown by
   `a_put_that_published_unread_and_was_then_left_unanswered_replies_with_its_published_attempt`
   of `crates/kestrike/src/native/hosted/words_tests.rs`. Kept for such an
   attempt at the limit, where the word ends with it as its answer. Shown by
   `a_put_whose_owner_was_replaced_ahead_of_the_second_read_of_its_row_states_no_session`
   of that file. Kept for a put whose first `Published` attempt had its
   session read. Shown by
   `a_put_whose_attempt_began_with_no_session_states_the_session_it_published_under`
   of that file. Kept for a put of which no attempt published: its answer is
   its last attempt's ending, beside the status of its latest refusal. Shown
   by `a_put_the_owner_refuses_is_put_again_and_its_reply_names_the_last_status`
   and `a_put_refused_and_then_left_unanswered_names_the_status_of_its_latest_refusal`
   of that file. A place whose older sentence holds the stop alone, or the
   answer alone, names that half alone.
2. Under `check requests` each get is complete with the expected digest, for
   every arm. Places: the record `b-program-words`; the head text of
   `crates/kestrike/src/bin/kestrike-client.rs`. NOT KEPT under the arms
   `restart` and `takeover`: a get of another object than the last put's may
   read `Missing` while `ok` reads true, with `open` at `cold`. Shown by the
   first row of
   `check_requests_under_an_arm_holds_the_owners_of_the_last_two_puts_and_their_tenures`
   of `crates/kestrike/tests/client_cli.rs`. Kept under the arm `control`
   and, under each arm, for the gets of the last put's object. Shown by that
   case's rows of a control over a missed fill set and of a restart whose
   last put read `Missing`.
3. A lay that failed behind its link removes the mark it linked. Places:
   `docs/client-host.md`, the row of the mark that was not lifted; the doc of
   `OwnerLock::lay_boot_mark` of `crates/kestrike/src/bind/boot_mark.rs`. NOT KEPT
   behind a look that found the entry at the mark's name on another mount:
   the lay removes nothing, and the mark that it linked can stand
   underneath. Shown by
   `a_lay_answers_only_where_its_file_stands_at_the_name_behind_the_directory_s_sync`
   of `crates/kestrike/src/bind/boot_mark_tests.rs`. Kept behind every other
   failure of a lay behind its link. Shown by that case's rows of a look
   that the mount's read fails or for which the kernel reports no mount ID,
   behind each of which the steps of the removal run.
4. The refusals of the request driver's own rule of a slot list over the
   clients name the slots. Places: the record
   `b-configuration-refuses-invalid-sizes`; the refusal column of the row
   `slots` of `docs/agents/hosted-client.md`; the doc of the variant
   `ConfigError::Slots` of `crates/kestrike/src/native/hosted/config.rs`.
   NOT KEPT for a slot refusal where exactly one slot stands over the peers
   and not over the clients: that refusal names the clients. Shown by two
   rows of the table that
   `every_bound_of_the_configuration_is_refused_by_its_field_s_name` of
   `crates/kestrike/src/native/hosted/config_tests.rs` runs: a slot of an
   owner and its standby with no client for the standby, and a third client
   that the slot of two does not list. Kept for every other slot refusal,
   which names the slots: a list that stands over neither, and a declared
   number that is no shard number, shown by that table's rows of one client
   and no peer under two slots and of a declared shard number of zero; and
   two slots or more that stand over the peers and not over the clients,
   held by the one-slot predicate `one_slot_over` of that `config.rs`, for
   which the table holds no row. The guide's older sentence names the one
   client of the program of its day, so its notice says as well that the
   rule is asked over every client of a configuration of several. The
   guide's older sentence that this runtime takes one slot that holds
   endpoint 0 alone does not come back: it stated a limit of a program that
   is no more, and no promise.
5. When the policy record of an endpoint that holds no fault leaves up, each
   other endpoint of its slot starts anew, and the standby serves within
   twice the opening time of the former owner's leaving. Places: the record
   `b-sessions-with-every-owner`; the head texts of
   `crates/kestrike/src/net/driver/mod.rs` and of
   `crates/kestrike/src/net/driver/router.rs`, with the rest of that
   module's older bullet; BOUNDED of the head text of
   `crates/kestrike/src/net/driver/policy.rs`. Three things are told apart:
   the record's reset, the first opening, and the opening that the slot can
   use. NOT KEPT for a third endpoint of the slot where another endpoint
   reads up and holds the route: the leaving changes no record, so a dark
   third keeps its failed openings. Shown by
   `a_deposed_endpoints_leavings_leave_a_dark_mate_its_backoff_while_another_endpoint_serves`
   of `crates/kestrike/src/net/driver_tests/owners.rs`. NOT KEPT where the
   generation that leaves was not seen holding the slot's route and does not
   hold it: that leaving changes no record either. Shown by
   `a_holder_whose_session_is_spent_is_opened_in_the_turn_of_its_refusal_beside_a_deposed_mate`
   of that file, whose mate is opened at its own refusal. Kept for a leaving
   beside the sole holder of the route in a slot of two: the holder keeps
   its record, as the older sentence says. Kept in a slot of several
   endpoints where the generation that leaves was seen holding the slot's
   route, or still holds it, and no other endpoint of the slot reads up and
   holds it. Shown by
   `a_peer_that_leaves_up_hastens_its_slots_other_peers_and_the_slot_serves_within_the_bound`
   of that file. Kept there as well for the reset and the first opening of a
   standby that answers that opening with a READY the slot cannot use: the
   first opening is on time, and only the opening that the slot can use
   comes later, one opening time behind that READY. Shown by
   `a_standby_that_answers_at_a_deposed_tenure_behind_the_leaving_is_opened_again_one_opening_time_later`
   of that file. NOT KEPT for that standby's service, which the record alone
   promises: no service is promised from a READY that the slot cannot use.
   Kept for the service of a standby that takes no unusable READY, and no
   CHALLENGE to the last HELLO of an earlier opening, behind the leaving.
   Shown by the case of the kept half above and by
   `a_standby_that_reads_up_over_a_deposed_session_is_opened_within_one_opening_time_of_the_serving_owners_leaving`
   of that file. Of the rest of the router's older bullet: NOT KEPT for an
   endpoint under its slot's fault at a leaving that begins standby
   recovery, which the leaving shows the refusal with no offer, shown by
   `a_standby_under_its_slots_fault_is_opened_within_one_opening_time_of_the_serving_owners_leaving`
   of that file; and NOT KEPT for an invalidate that the serving endpoint's
   client refused for its spent request numbers, which the walk offers to
   the standby, shown by
   `an_invalidate_whose_first_endpoint_spent_its_request_numbers_is_sent_by_the_next`
   of that file.
6. The snapshots of a failing link and of a silent owner differ in the count
   of failed polls and the last failure and in no other member. Places: the
   record `hosted-counters-tell-a-failed-poll-and-a-port-recovery`, its
   invariant and its `reference`; the head text of
   `crates/kestrike/src/native/hosted/runtime_tests/further_counts.rs`. NOT
   KEPT for the raw total of the count of turns: the turns ahead of the
   stepped ones run free, so the two totals are not held equal, and no case
   shows them unequal. Kept for that count's rise over the nine stepped
   turns, which the case compares in the total's place, and for every other
   member of the snapshot. Shown by
   `a_link_that_fails_the_client_s_calls_reads_otherwise_than_an_owner_that_stays_silent`
   of that file. The snapshots of a port that recovered and of one that
   stood are compared as taken.
7. The step `put` of the C program ends at its first published attempt or at
   its limit, and its fact names the last attempt's ending. Places: the head
   text of `crates/kestrike-c/native/c_client.c`; the paragraph on that
   program of `docs/agents/c-interface.md`. NOT KEPT for an attempt that
   ended published under a session that the step did not read, with time
   left for the rest and a further attempt: the step puts again, and only
   where no later attempt publishes does its fact name that attempt and not
   the last. Shown by
   `a_put_published_under_a_session_it_did_not_read_is_put_again_and_its_published_attempt_stands`
   of `crates/kestrike-c/tests/c_client.rs`. Kept for such an attempt at the
   step's limit, where the step ends; for a put whose last attempt ended
   published; and for a put of which no attempt did, whose fact names its
   last ending beside the status of its latest refusal. Shown by
   `a_put_puts_again_to_its_limit_and_ends_at_once_where_it_is_refused_stopped_or_contained`
   of that file. No record of `verification/obligations.json` holds this
   promise, so no contract-change row stands for it.

## The two promises that their checks hold again

8. No call of the driver allocates (records `b-driver-generic-over-datagrams`,
   `b-every-request-ends-once` and `b-client-serves-after-owner-relaunch`,
   and the `reference` of `b-every-request-ends-once`, whose older words,
   the thread's allocation count around every call of the driver, stand
   again). The clause that says how the cases count stays behind it. The scene of
   `crates/kestrike/src/net/driver_tests.rs` counts this thread's allocations
   around every call of the driver that a method of the scene makes: each
   submit, cancel, take and turn as before, and now each read of the
   counters, of the rows with their word, of the session generation and of
   the filed gets, and the accessor of the engine's client. What the
   simulated link allocates stays out of the count. No notice stands beside
   this promise: no run shows a call that allocates, and Limits says what
   the cases measured.
9. At the last generation, and there alone, the first ticket of a reused
   entry retires its entry and the second submit is refused (record
   `b-table-is-bounded-and-generations-do-not-cross`, whose older sentence
   stands whole, with "the table accepts the calls" below the last
   generation; the head of the proof
   `a_stale_ticket_of_a_reused_entry_reads_gone` of
   `crates/kestrike/src/net/driver/table_kani.rs`, whose two older sentences
   stand ahead of the account of the proof). One account of the check
   stands: the proof asserts each step, the lend, the first submit and the
   cancellation at every initial generation and, at the last one, the
   refusal `Busy` of the second submit. Its result under Kani reads not
   known until the Kani lane has run the proof as it stands. That the
   retired entry stays retired over later calls is held by the enumeration
   of six calls (the record
   `b-table-holds-over-every-sequence-of-six-calls`).

## What can change an older promise

A proof that can be played again, and nothing else: a case or a proof of this
tree, started by a command that a reader can run, that fails on the older
words for a cause the product cannot remove. A comparison of two texts, a
reviewer's answer and the behaviour of newer code are no such proof. Until
one stands, the older promise stands, and a notice beside it names the case
in which a run shows otherwise.

## Reason

A record's `invariant` and a guide's sentence are what a caller and a later
change are held to. Each of the nine changes made its text true of the code
by promising less, and the loss was visible only to a reader who held the two
texts side by side. With the older words back, the gap between the promise
and the code is stated where the promise stands, by the name of a case that
anyone can run.

## Limits

A notice is text: no check reads it, and no check holds a notice to the case
it names. The cases show the state that each notice names; none of them
shows that the older promise cannot be kept by another design. What the
three cases of promise 8 measured is no counted heap allocation of the
calling thread in the calls that the scene brackets:
`crates/kestrike/src/instrument.rs` counts the calling thread's allocations
and lets the simulated link keep its own out. The cases' own reads beside
the scene stand outside the count: the driver's construction, ahead of the
scene; in `crates/kestrike/src/net/driver_tests.rs`, the read of the record
and, behind the last drain, of the counters in `row`, which the case of the
endings runs; in `crates/kestrike/src/net/driver_tests/sessions.rs`, the
reads of the session generation and of the counters in `relaunch`, and the
read of the session generation behind the drain, in the case of the two
relaunches. A zero count at the drain says nothing of a call behind it. A
function's own comment that says what the function returns stays as the
newer change wrote it: the promise stands in the records, the guides and
the head texts.
