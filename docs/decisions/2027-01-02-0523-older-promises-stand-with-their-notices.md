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
changes no line of the product and replaces no later decision. Where a later
decision states what the build does and an older sentence promises
otherwise, the two stand so: the later entry says what the build does today,
and its cases hold that; the older promise is still owed; the later entry
does not take it back. Four such pairs stand. Each line names the later
entry by its title and the one requirement of the older sentence that is
outstanding.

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

The entries on the boot mark and on standby recovery stay as they are as
well, and so do the contract-change rows of the nine changes under
`verification/intake/`.

## The form of a notice

The older sentence stands whole, from its first word to its full stop, as it
stood. Directly behind it stands the notice: `NOT KEPT`, the inputs for which
the promise is not kept, what happens there in one sentence and the case of
this tree that shows it, or the words that no case holds it; then `kept`,
the inputs for which it is kept and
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

1. The word `put` of the hosted program ends at its first `Published` or
   at its limit, passes by the last of its attempts, and states the count
   of its attempts in its reply. Places: the record `b-program-words`; the
   bullet on `Busy` and `Unknown` of `docs/client-host.md`; the paragraph
   on the program's words of `docs/agents/hosted-client.md`; the entry of
   `put` in the head text of `crates/kestrike/src/bin/kestrike-client.rs`;
   the head text of `crates/kestrike/src/native/hosted/words.rs`. Three
   things are told apart: where the word ends, which attempt answers, and
   the count in the reply. The word's loop keeps its latest attempt that
   ended `Published`.

   NOT KEPT for the end of a put of which an attempt was started behind its
   first `Published` one: that attempt's session was not read and time was
   left for the rest and a further attempt, so the word put again. Shown by
   `a_put_that_published_unread_and_was_then_left_unanswered_replies_with_its_published_attempt`
   of `crates/kestrike/src/native/hosted/words_tests.rs`. NOT KEPT for the
   end at a submit that the table refused for another cause than `Busy`:
   no wait follows such a refusal and the word ends at once, at neither
   the first `Published` nor the limit. No case holds that end. NOT
   KEPT for the answer of a put of which some attempt ended `Published`
   and the final one did not: the answer is the ending of the latest
   attempt that ended `Published`, so the reply of a service that is not
   contained reads `ok`. Shown by the first case. NOT KEPT for the count of
   attempts in two replies: that of a service that reads contained behind
   the step, `failed code=check:contained` with no other pair, shown by
   `every_step_of_a_contained_runtime_replies_the_one_contained_error`
   of that file; and that of a put behind kept puts that fill
   a frame, `failed code=check:frame` with no submit, shown by
   `a_put_behind_a_history_that_fills_the_frame_is_refused_ahead_of_its_submit`
   of that file.

   Kept for the end of every other put: of one whose
   first `Published` attempt had its session read, shown by
   `a_put_whose_attempt_began_with_no_session_states_the_session_it_published_under`
   of that file; of one whose first `Published` attempt left no time
   for the rest and a further attempt, which ends at the limit, shown by
   `a_put_whose_owner_was_replaced_ahead_of_the_second_read_of_its_row_states_no_session`
   of that file; and of one of which an attempt ended
   `Stopped` or `Contained`, behind which the older
   sentence submits nothing, by the ending alone, shown by
   `the_put_word_submits_again_behind_each_ending_but_published_stopped_and_contained`
   of that file. Kept for the answer of a put whose final attempt
   ended `Published`, as the two cases of the kept end show,
   and of a put of which no attempt did, whose answer is its
   last attempt's ending beside the status of its latest refusal:
   `a_put_the_owner_refuses_is_put_again_and_its_reply_names_the_last_status`
   and
   `a_put_refused_and_then_left_unanswered_names_the_status_of_its_latest_refusal`
   of that file hold that such a reply reads `failed` with two attempts or
   more and the status of the latest refusal, the second that its put fact
   is no `Failed`, and no case holds that the fact names the last attempt's
   ending. Kept for the count of attempts in the reply of a put that made
   an attempt and whose service does not read contained behind it.

   A place names the parts that its older sentence holds: the record
   the answer, the head text of `words.rs` the end, the bullet of
   `docs/client-host.md` the end and the count, and the two others all three.
2. Under `check requests` each get is complete with the expected digest,
   for every arm. Places: the record `b-program-words`; the head text of
   `crates/kestrike/src/bin/kestrike-client.rs`. NOT KEPT under the arms
   `restart` and `takeover` for a status in which a get of another object
   than the last put's read `Missing`: `ok` still reads true. `open` then
   reads `cold` where a get of the fill set missed, shown by the first row of
   `check_requests_under_an_arm_holds_the_owners_of_the_last_two_puts_and_their_tenures`
   of `crates/kestrike/tests/client_cli.rs`, and `warm` where each get of
   the fill set read exact and an earlier put's object missed, for which
   that case holds no row. Kept under each arm for a status with no missing
   read, shown by that case's row of a restart over a warm owner, and for
   the gets of the last put's object, shown by its row of a restart whose
   last put read `Missing`. Kept under the arm `control`, shown by its row
   of a control over a missed fill set.
3. A lay that failed behind its link removes the mark it
   linked. Places: `docs/client-host.md`, the row of the mark
   that was not lifted; the doc of `OwnerLock::lay_boot_mark`
   of `crates/kestrike/src/bind/boot_mark.rs`. Four things
   are told apart. No removal is tried: NOT KEPT behind a look
   that found the entry at the mark's name on another mount,
   where the mark that the lay linked can stand underneath. Shown by
   `a_lay_answers_only_where_its_file_stands_at_the_name_behind_the_directory_s_sync`
   of `crates/kestrike/src/bind/boot_mark_tests.rs`. A removal is tried:
   kept behind every other failure of a lay behind its link. Shown by that
   case's rows of a look that the mount's read fails or for which the kernel
   reports no mount ID, behind each of which the steps of the removal run. A
   removal that is tried can fail, and the mark can then stay: the older
   sentence of `docs/client-host.md` says so itself behind its semicolon,
   and that half stands with no notice. What the lay returns is its own
   refusal and not the removal's answer: the doc of the lay is NOT KEPT
   for that answer where the entry that the look pinned is the file the lay
   laid and that file has no link left, which the lay answers as `Unlinked`
   and neither as `Displaced` nor as `Step`. Shown by that case's row of
   a mark unlinked behind the pin.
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
   which names the slots. The notice speaks throughout of a configuration
   that passed the load's earlier checks, since the load answers with its
   first failing check and judges the slot list behind them: the record's
   notice says so where it calls every other slot refusal kept, and the
   guide's row and the variant's doc do not repeat it. Those refusals are a
   list that stands over neither, and a declared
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
5. When the policy record of an endpoint that holds no fault leaves
   up, each other endpoint of its slot starts anew, and the standby
   serves within twice the opening time of the former owner's
   leaving. Places: the record `b-sessions-with-every-owner`;
   the head texts of `crates/kestrike/src/net/driver/mod.rs`
   and of `crates/kestrike/src/net/driver/router.rs`, with the
   rest of that module's older bullet; BOUNDED of the head text of
   `crates/kestrike/src/net/driver/policy.rs`. Three clocks are kept apart:
   when a record that the leaving reset is due; when the first opening that
   the driver starts behind the leaving begins; and when a route that the
   slot can use admits a request or completes it. The leaving writes the
   record of the endpoint that left in every case. The question is what it
   writes of the others.

   The other endpoints' records. NOT KEPT at a leaving that begins no
   standby recovery, which is one beside another endpoint of the slot
   that reads up and holds the route, or one of a generation that was
   not seen holding the slot's route and does not hold it: such a leaving
   changes no other endpoint's record. There the promise is not kept for
   a dark endpoint, which keeps its failed openings and its backoff, and
   for an endpoint that reads up over a session that does not hold the
   route, which is not shown the refusal. Shown beside an endpoint that
   holds the route by
   `a_deposed_endpoints_leavings_leave_a_dark_mate_its_backoff_while_another_endpoint_serves`
   and
   `a_deposed_endpoints_leavings_open_no_session_with_an_up_mate_while_another_endpoint_serves`
   of `crates/kestrike/src/net/driver_tests/owners.rs`. The case
   `a_holder_whose_session_is_spent_is_opened_in_the_turn_of_its_refusal_beside_a_deposed_mate`
   of that file is named for the order alone, at the leaving of a generation
   that never held the route: its mate is not shown at the leaving and is
   opened at its own refusal, inside the bound. It shows no missed bound, and
   no case holds an endpoint that such a leaving leaves past the bound. Kept
   at such a leaving for the endpoint that holds the route, which keeps its
   record; for an endpoint whose record holds an opening in flight, or reads
   down and is due within one opening time already, which is opened inside
   the bound by its own record, its count of failed openings standing;
   and in a slot of one endpoint, which has no other. So a leaving that
   begins no recovery is not by itself a promise that is not kept: each
   notice names the endpoint and the one thing that is not done for it.

   A committed rekey. NOT KEPT at a rekey's commit, which
   ends every session: every endpoint's record starts anew,
   those of the other slots among them, and none is shown the
   refusal first. Shown for a slot of an owner and its standby by
   `behind_a_commit_a_slot_of_an_owner_and_its_standby_recovers_its_standby_with_no_request`
   of `crates/kestrike/src/net/driver_tests/owners/rekeys.rs`. No case
   reads another slot's record behind a commit.

   The first opening. Kept at a leaving that begins a recovery for the
   reset, the showing and the due time of a record that reads down. Shown by
   `a_peer_that_leaves_up_hastens_its_slots_other_peers_and_the_slot_serves_within_the_bound`
   and
   `a_standby_that_reads_up_over_a_deposed_session_is_opened_within_one_opening_time_of_the_serving_owners_leaving`
   of `owners.rs`. NOT KEPT there for the first opening that the driver
   starts behind the leaving, where the standby takes a READY that the
   slot cannot use to an earlier exchange behind the leaving, ahead of
   that opening or in the poll of its turn: `counted` of `router.rs`
   shows it the refusal, which sets the record's due time one opening
   time behind that READY. Shown for an opening in flight at the leaving by
   `a_ready_to_an_opening_in_flight_at_the_serving_owners_leaving_is_classified`
   of that file. NOT KEPT there as well where a CHALLENGE to the
   last HELLO of a spent train resumes the earlier exchange: the
   policy takes it as the opening in flight and starts none beside
   it. `an_opening_the_engine_reopens_is_taken_as_the_one_in_flight`
   of `crates/kestrike/src/net/driver_tests/sessions.rs` holds
   that taking with no leaving, and no case holds it behind one. The case
   `a_standby_that_answers_at_a_deposed_tenure_behind_the_leaving_is_opened_again_one_opening_time_later`
   of `owners.rs` is another order and is named for that order alone: the
   driver's opening starts on time, and the standby answers that opening
   with a READY that the slot cannot use. The next opening is then due one
   opening time behind that READY.

   The service, which the record alone promises. Whether an opening gives
   the slot a route that it can use is a third question. NOT KEPT for
   the service where the standby is dark, where it answers an opening
   with a READY that the slot cannot use, once or again, where it takes a
   CHALLENGE to the last HELLO of an earlier opening, or where a turn or a
   reply is late: no upper bound of the service is stated there. Shown for
   one unusable READY by the case of the deposed tenure, whose standby
   serves within twice the opening time of that READY and not of the
   leaving, and for a dark endpoint and a standby that answers so again by
   `a_standby_shown_at_each_unusable_ready_inside_a_recovery_resets_no_mate`
   of `owners.rs`. No case holds a late turn or a late reply inside a
   recovery. Kept for the service of a standby that takes no unusable READY,
   and no CHALLENGE to the last HELLO of an earlier opening, behind the
   leaving. Shown by the first case of the kept reset.

   BOUNDED of the policy's head text speaks of a down record alone. NOT
   KEPT for a down record that is due later than one opening time behind
   a leaving at which the driver hastens no one: the two leavings above
   and the leaving of a peer under its slot's fault, the last shown by
   `a_faulted_endpoints_openings_leave_its_slots_standby_to_its_backoff`
   of `owners.rs`. Kept for a down record that is due within one opening
   time already, and for the leaving that begins a recovery.

   Of the rest of the router's older bullet. NOT KEPT for an endpoint
   under its slot's fault while its slot recovers a standby: the
   leaving that begins the recovery shows it the refusal, and so
   does each READY of its that names another shard meanwhile, so
   the due tick opens its session with no offer. Shown for the leaving by
   `a_standby_under_its_slots_fault_is_opened_within_one_opening_time_of_the_serving_owners_leaving`
   of `owners.rs`; no case of that file holds such a READY inside
   a recovery. The fault's own bullet of `router.rs`, and the guide
   `docs/agents/hosted-client.md` where it says what an idle client
   opens, state those openings with no offer as the build makes them,
   and no older sentence stands in either. NOT KEPT as well for
   an invalidate that the serving endpoint's client refused for its
   spent request numbers, which the walk offers to the standby. Shown by
   `an_invalidate_whose_first_endpoint_spent_its_request_numbers_is_sent_by_the_next`
   of `owners.rs`.
6. The snapshots of a failing link and of a silent owner differ in the count
   of failed polls and the last failure and in no other member. Places:
   the record `hosted-counters-tell-a-failed-poll-and-a-port-recovery`,
   its invariant and its `reference`; the head text of
   `crates/kestrike/src/native/hosted/runtime_tests/further_counts.rs`
   and the property comment of that file's case. NOT KEPT for the count
   of turns where the two runs took other numbers of turns ahead of
   the stepped ones, which run free: the two totals then differ. No
   case holds such a pair of totals: the case compares each snapshot's
   rise over the nine stepped turns in the total's place. Kept for that
   count where the two runs took as many free turns, for its rise over
   the stepped turns, and for every other member of the snapshot. Shown by
   `a_link_that_fails_the_client_s_calls_reads_otherwise_than_an_owner_that_stays_silent`
   of that file. The snapshots of a port that recovered and of one that
   stood are compared as taken.
7. The step `put` of the C program ends at its first published attempt
   or at its limit, and its fact names the last attempt's ending. Places:
   the head text of `crates/kestrike-c/native/c_client.c`; the paragraph
   on that program of `docs/agents/c-interface.md`. The step's loop, as
   the hosted word's, keeps its latest attempt that ended published. NOT
   KEPT for the end of a put of which an attempt was started behind
   its first published one: that attempt's session was not read and
   time was left for a further attempt, so the step put again. Shown by
   `a_put_published_under_a_session_it_did_not_read_is_put_again_and_its_published_attempt_stands`
   of `crates/kestrike-c/tests/c_client.rs`. NOT KEPT for
   the end at a submit with no completion, as one that the
   table refused for another cause than a full table: the step
   ends at once, with no attempt published and time left. Shown by
   `a_put_puts_again_to_its_limit_and_ends_at_once_where_it_is_refused_stopped_or_contained`
   of that file. NOT KEPT for the fact of a put of which some attempt ended
   published and the final one did not: the fact names the latest attempt
   that ended published and not the final one, and the reply holds no
   `refused`. Shown by the first case. Kept for the end of a put whose first
   published attempt stood at the step's limit, where the step ends. Shown by
   `a_put_states_no_session_it_did_not_read_twice_and_a_get_passes_no_miss_from_the_change_on`
   of that file, whose put under a limit that leaves no rest counts one
   attempt. Kept for the end of every other put, and for the fact of a
   put whose final attempt ended published and of one of which no attempt
   did. Shown by the case of the refused submit, which holds each reply
   whole: its put of four attempts reads the final attempt's ending beside
   the status of the second. No record of `verification/obligations.json`
   holds this promise, so no contract-change row stands for it.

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
   the filed gets, and the accessor of the engine's client. The rows are
   read once, inside the count, into room made outside it, and that one
   answer is the one compared. What the
   simulated link allocates stays out of the count. No notice stands beside
   this promise: no run shows a call that allocates, and Limits says what
   the cases measured. The account of the check is another matter. The
   older words of the reference, the thread's allocation count around every
   call of the driver, are NOT KEPT for the calls that a case makes on the
   driver by itself, which no count brackets: Limits names them, and no case
   holds them. They are kept for each call of the driver that a method of
   the scene makes. Three reads of the cases stand under the count by the
   scene's own method: the client's state in `relaunch` of
   `crates/kestrike/src/net/driver_tests/sessions.rs`, the counters around
   the third get of that file's distinguishing history, and the count of
   late results in the case of the two invalidates of
   `crates/kestrike/src/net/driver_tests.rs`.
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
   refusal `Busy` of the second submit. At the last generation it returns
   at that refusal, ahead of the first ticket's take: it observes there
   neither what the first ticket reads nor that ticket's retirement of its
   entry but through the refusal, and it reads no count behind the refusal.
   The record's reference says so, and that this proof is the one harness
   of the record that reaches the full table. Its result under Kani reads not
   known until the Kani lane has run the proof as it stands. That the
   retired entry stays retired over later calls is held by the enumeration
   of six calls (the record
   `b-table-holds-over-every-sequence-of-six-calls`).

## What can change an older promise

This part is for the nine promises of this entry alone. The rules on landing
and on guidance stay on the page `docs/DECISIONS.md`. What can change one of
the nine is a proof that can be played again, and nothing else: a case or a
proof of this
tree, started by a command that a reader can run, that fails on the older
words for a cause the product cannot remove. A comparison of two texts, a
reviewer's answer and the behaviour of newer code are no such proof. Until
one stands, the older promise stands, and a notice beside it names the
inputs on which it is not kept.

## Reason

A record's `invariant` and a guide's sentence are what a caller and a later
change are held to. Each of the nine changes made its text true of the code
by promising less, and the loss was visible only to a reader who held the two
texts side by side. With the older words back, the gap between the promise
and the code is stated where the promise stands, by the name of a case that
anyone can run, or by the words that no case holds it.

## Limits

A notice is text: no check reads it, and no check holds a notice to the case
it names. Where a notice names a case, the case shows the state that the
notice names; none of them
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
relaunches; in that file as well, the reads of the record, of the session
generation, of the client's state and of the counters in the case of the
invalidates alone behind a relaunch and in
`a_sent_get_is_cancelled_behind_a_relaunch_in_place`, which the case of the
get cancelled short of the floor runs; and each call of the driver of the
hosted case of the record `b-every-request-ends-once`, which runs on the
polling thread under no count. A zero count at the drain says nothing of a call behind it. A
function's own comment that says what the function returns stays as the
newer change wrote it: the promise stands in the records, the guides and
the head texts.
