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
the case that shows that, or the words that no case holds it. In a record's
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
   ended `Published` under a session that the word did not read: the word
   puts again, and where no later attempt publishes its reply still reads
   `ok`. Shown by
   `a_put_that_published_unread_and_was_then_left_unanswered_replies_with_its_published_attempt`
   of `crates/kestrike/src/native/hosted/words_tests.rs`. Kept for a put of
   which no attempt ended so. Shown by
   `a_put_whose_attempt_began_with_no_session_states_the_session_it_published_under`
   and `a_put_the_owner_refuses_is_put_again_and_its_reply_names_the_last_status`
   of that file.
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
3. A lay that failed behind its link removes the mark it linked. Place:
   `docs/client-host.md`, the row of the mark that was not lifted. NOT KEPT
   behind a look that found the entry at the mark's name on another mount:
   the lay removes nothing, and the mark that it linked can stand
   underneath. Shown by
   `a_lay_answers_only_where_its_file_stands_at_the_name_behind_the_directory_s_sync`
   of `crates/kestrike/src/bind/boot_mark_tests.rs`. Kept behind every other
   failure of a lay behind its link. Shown by that case's rows of a look
   that the mount's read fails or for which the kernel reports no mount ID,
   behind each of which the steps of the removal run.
4. The refusals of the request driver's own rule of a slot list over the
   clients name the slots. Place: the record
   `b-configuration-refuses-invalid-sizes`. NOT KEPT where the rule refuses
   the list over the clients and takes it over the peers: that refusal names
   the clients. Shown by two rows of the table that
   `every_bound_of_the_configuration_is_refused_by_its_field_s_name` of
   `crates/kestrike/src/native/hosted/config_tests.rs` runs: a slot of an
   owner and its standby with no client for the standby, and a third client
   that the slot of two does not list. Kept where the list stands over
   neither, and for a declared number that is no shard number. Shown by that
   table's rows of one client and no peer under two slots and of a declared
   shard number of zero. The guides'
   older sentences that one slot holds endpoint 0 alone do not come back:
   they stated a limit of a program that is no more, and no promise.
5. When the policy record of an endpoint that holds no fault leaves up, each
   other endpoint of its slot starts anew, and the standby serves within
   twice the opening time of the former owner's leaving. Places: the record
   `b-sessions-with-every-owner`; the head texts of
   `crates/kestrike/src/net/driver/mod.rs` and of
   `crates/kestrike/src/net/driver/router.rs`. NOT KEPT where another
   endpoint of the slot reads up and holds the route: the leaving changes no
   other endpoint's record, so a dark neighbour keeps its failed openings.
   Shown by
   `a_deposed_endpoints_leavings_leave_a_dark_mate_its_backoff_while_another_endpoint_serves`
   of `crates/kestrike/src/net/driver_tests/owners.rs`. Kept in a slot of
   several endpoints where the generation that leaves was seen holding the
   slot's route, or still holds it, and no other endpoint of the slot reads
   up and holds it. Shown by
   `a_peer_that_leaves_up_hastens_its_slots_other_peers_and_the_slot_serves_within_the_bound`
   of that file. NOT KEPT for a standby that answers with
   an unusable READY: the two opening times run from that READY and not from
   the loss. Shown by
   `a_standby_that_answers_at_a_deposed_tenure_behind_the_leaving_is_opened_again_one_opening_time_later`
   of that file. Kept for a standby that takes no unusable READY, and no
   CHALLENGE to the last HELLO of an earlier opening, behind the leaving.
   Shown by the case of the kept half above and by
   `a_standby_that_reads_up_over_a_deposed_session_is_opened_within_one_opening_time_of_the_serving_owners_leaving`
   of that file.
6. The snapshots of a failing link and of a silent owner differ in the count
   of failed polls and the last failure and in no other member. Place: the
   record `hosted-counters-tell-a-failed-poll-and-a-port-recovery`. NOT KEPT
   for the count of turns: the turns ahead of the stepped ones run free and
   their number can differ between two runs, so the case compares that
   count's rise over the nine stepped turns. Kept for every other member of
   the snapshot. Both shown by
   `a_link_that_fails_the_client_s_calls_reads_otherwise_than_an_owner_that_stays_silent`
   of `crates/kestrike/src/native/hosted/runtime_tests/further_counts.rs`:
   its reading of the turns, and its last comparison of the two snapshots
   whole.
7. The step `put` of the C program ends at its first published attempt or at
   its limit, and its fact names the last attempt's ending. Places: the head
   text of `crates/kestrike-c/native/c_client.c`; the paragraph on that
   program of `docs/agents/c-interface.md`. NOT KEPT for an attempt that
   ended published under a session that the step did not read: the step puts
   again, and where no later attempt publishes its reply still reads `ok`
   and its fact names the published attempt. Shown by
   `a_put_published_under_a_session_it_did_not_read_is_put_again_and_its_published_attempt_stands`
   of `crates/kestrike-c/tests/c_client.rs`. Kept for a put of which no
   attempt ended so. Shown by
   `a_put_puts_again_to_its_limit_and_ends_at_once_where_it_is_refused_stopped_or_contained`
   of that file. No record of `verification/obligations.json` holds this
   promise, so no contract-change row stands for it.

## The two promises that their checks hold again

8. No call of the driver allocates (records `b-driver-generic-over-datagrams`,
   `b-every-request-ends-once` and `b-client-serves-after-owner-relaunch`).
   The clause that says how the cases count stays behind it. The scene of
   `crates/kestrike/src/net/driver_tests.rs` counts this thread's allocations
   around every call of the driver that a method of the scene makes: each
   submit, cancel, take and turn as before, and now each read of the
   counters, of the rows with their word, of the session generation and of
   the filed gets, and the accessor of the engine's client. What the
   simulated link allocates stays out of the count.
9. At the last generation, and there alone, the first ticket of a reused
   entry retires its entry and the second submit is refused (record
   `b-table-is-bounded-and-generations-do-not-cross`). The sentence that gives
   the matter to the enumeration of six calls stays behind it. The proof
   `a_stale_ticket_of_a_reused_entry_reads_gone` of
   `crates/kestrike/src/net/driver/table_kani.rs` asserts each step: the lend,
   the first submit and the cancellation succeed at every initial generation,
   and at the last one the second submit is refused. It passed before
   wherever a call was refused at the last generation, whichever call that
   was.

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
it names. The seven cases show the state that each notice names; none of them
shows that the older promise cannot be kept by another design. The scene's
count sees this thread alone, and it reads nothing of a call that a case
makes on the scene's driver by itself, outside the scene's methods. A
function's own comment that says what the function returns stays as the
newer change wrote it: the promise stands in the records, the guides and
the head texts.
