# 2027-01-02. The older promises of nine landed changes stand beside the sentences that replaced them, each with one notice at the most

The ruling was made in place of the repository's owner.

## Reason

Nine changes that landed between 21 December 2026 and 1 January 2027 each
replaced a sentence that promised more by one that promises less. A record's
`invariant`, a guide's sentence and a head text are what a caller and a later
change are held to, and no run showed that the older words cannot be kept.
So each older promise is still owed, and it is written down: beside the
sentence that replaced it where a guide or a document gave it, in an open
row where a record gave it, and whole in this entry where a source file
gave it.
No line of the product changes with this entry.

## The rule

1. Each sentence that the nine changes wrote stands as it is, in its place.
   It says what the build does today, and it binds as it did: each
   requirement that `main` states, and each case that holds one, stands
   with the force that it had ahead of this entry, and nothing in this
   entry makes one of them optional. No older promise gives leave for an
   act that a sentence or a case of `main` forbids, or for leaving out one
   that it asks.
2. Each older promise that a guide or a document gave stands beside that
   sentence as a sentence of its own, in its first wording, from its first
   word to its full stop, opened by the words
   "An older promise of this place, still owed:". It binds, and this entry
   takes none back. The catalog `verification/obligations.json` is one
   exception: a record credits by the names of its cases and reads no
   sentence, so a case that shows a promise broken could earn credit for
   that promise there. An older promise that a record gave stands word for
   word in an open row of kind `disagreement` under `verification/intake/`.
   A source file is the other: a comment describes the code it stands at
   and carries neither history nor status (`docs/agents/comments.md`). An
   older promise that a head text, a doc comment or a case's comment gave
   stands whole under "The nine" below, from its first word to its full
   stop, with the file and the place that gave it.
3. Behind an older promise stands one notice at the most: `NOT KEPT`, one
   case of this tree by its full name, and what that case observes, in one
   sentence. The notices stand in this entry and in the open rows. Where no
   case of the tree shows a promise broken, no notice stands.
4. A copy stands in a guide and in a document, where it carries the promise
   and the name of this file and retells nothing. A source file holds no
   copy.
5. An account of a check says what the check asserts, read from its lines.

## Where the two sentences pull apart

Both sentences of a pair bind, so the nine sort by whether one program can
keep both.

- ASKS FOR MORE: the older sentence can be kept together with everything
  that `main` asks. Promises 6 (no other member of a snapshot), 8 (no call
  of the driver allocates) and 9 (the last generation).
- ASKS FOR THE OTHER: to keep the older sentence as it is worded, the
  program would have to leave out something that `main` asks. Promises 1
  (the word `put` of the hosted program), 2 (each get complete under every
  arm), 3 (the removal behind a failed look at the mark), 4 (the field
  `slots`), 5 (the slot's other endpoints at a leaving) and 7 (the step
  `put` of the C program).

Each promise of the second kind is an open conflict. It stands here in
three sentences: the two requirements, each in its own words; what the
program and its cases follow; and how the conflict ends.

- 1: The older promise asks that the word submits again "until one attempt
  ends `Published` or the step's limit leaves no time for a further one"
  and answers "by the last of its attempts", and `main` asks: "Behind an
  attempt that ended `Published` and whose two reads differ, the word
  (`put_again` in `crates/kestrike/src/native/hosted/words.rs`) rests 5 ms
  and puts the same key, version and bytes again, inside the step's one
  deadline, until one attempt holds the same session at both reads", and
  that the word returns "the ending of its last attempt that ended
  `Published`, where one did" (`docs/DECISIONS.md`, 2026-12-30).
  The program and its cases follow `main`'s, which
  `native::hosted::words::tests::a_put_whose_session_was_activated_between_the_read_of_its_row_and_its_submit_is_put_again_and_the_restart_arm_holds_the_status`,
  `native::hosted::words::tests::a_put_whose_owner_was_replaced_ahead_of_the_second_read_of_its_row_is_put_again_and_states_the_successor_that_published_it`
  and
  `native::hosted::words::tests::a_put_that_published_unread_and_was_then_left_unanswered_replies_with_its_published_attempt`
  hold.
  The conflict is open, nobody who works on the code settles it, and it
  ends only by a decision that names both sentences.
- 2: The older promise asks that `ok` is true only where "the gets of all
  of them read `Complete` with the digest of the bytes the seed gives",
  with no arm named, and `main` asks of `restart` and `takeover`: "Of the
  gets they ask what a cold owner gives: the last put's object `Complete`
  with its digest at each place it stands in the get fact, and each other
  object so or `Missing`." (the head text of
  `crates/kestrike/src/bin/kestrike-client.rs`).
  The program and its cases follow `main`'s, which
  `words::check_requests_under_an_arm_holds_the_owners_of_the_last_two_puts_and_their_tenures`
  of the test target `client_cli` holds: its first row asks `ok` true of a
  status under `restart` whose gets of the fill set and of the first put
  read `Missing`.
  The conflict is open, nobody who works on the code settles it, and it
  ends only by a decision that names both sentences.
- 3: The older promise asks "`Step` where it links nothing or the look
  fails, behind which the lay removes its own mark where that still
  stands", and `main` asks: "Behind a look that found the entry on another
  mount the lay makes no removal, and the name stays as it stands, with the
  mounted file and the entry under it." (the doc of
  `OwnerLock::lay_boot_mark`).
  The program and its cases follow `main`'s, which
  `bind::boot_mark_tests::a_lay_answers_only_where_its_file_stands_at_the_name_behind_the_directory_s_sync`
  holds.
  The conflict is open, nobody who works on the code settles it, and it
  ends only by a decision that names both sentences.
- 4: The older promise asks that "the refusals of the request driver's own
  rule of a slot list over the clients, and of a declared number that is no
  shard number, name the slots", and `main` asks: "Where the rule refuses
  the list over the clients, the load asks it over the peers and names the
  list at fault: `ConfigError::Clients`, whose field reads `clients`, where
  the slot list stands over the peers, and `ConfigError::Slots`, whose
  field reads `slots`, where it stands over neither." (`docs/DECISIONS.md`,
  2026-12-27).
  The program and its cases follow `main`'s, which
  `native::hosted::config_tests::every_bound_of_the_configuration_is_refused_by_its_field_s_name`
  holds for a slot of an owner and its standby with no client for the
  standby.
  The conflict is open, nobody who works on the code settles it, and it
  ends only by a decision that names both sentences.
- 5: The older promise asks that "when the record of an endpoint that holds
  no fault leaves up, each other endpoint of its slot, and no endpoint of
  another slot, has its record hastened" and that "one under its slot's
  fault is left to the offers that pass it over", and `main` asks: "A
  leaving begins nothing where another endpoint of the slot reads up and
  holds the route, or where the generation that left was not seen holding
  it and does not hold it at the leaving", where "the slot's other
  endpoints keep their records and their backoff", and of a leaving that
  begins a recovery: "Each other endpoint that reads up is first shown what
  an unrouted refusal shows, which takes its record down for one opening
  time, one under the slot's fault and one with no active session among
  them." (the head text of `crates/kestrike/src/net/driver/router.rs`).
  The program and its cases follow `main`'s:
  `net::driver_tests::owners::a_standby_under_its_slots_fault_is_opened_within_one_opening_time_of_the_serving_owners_leaving`,
  which runs the history `the_faulted_standby_behind_the_leaving`, and its
  control
  `net::driver_tests::owners::negative_control_a_showing_that_skips_a_faulted_standby_leaves_it_up_at_the_leaving`
  hold the showing of the faulted standby, and
  `net::driver_tests::owners::a_deposed_endpoints_leavings_leave_a_dark_mate_its_backoff_while_another_endpoint_serves`
  holds the backoff that is kept.
  The conflict is open, nobody who works on the code settles it, and it
  ends only by a decision that names both sentences.
- 7: The older promise asks that the step submits again "while that leaves
  time ahead of the step's deadline, until one attempt ends published" and
  that "The put's fact names the last attempt's ending", and `main` asks:
  "Behind an attempt that ended otherwise than published, stopped or
  contained, and behind an attempt that ended published under a session it
  did not read, the step `put` of `crates/kestrike-c/native/c_client.c`
  (`put_again`) rests 5 ms and submits the same key, version and bytes as a
  new write, until one attempt ends published with one session at both of
  its reads.", and that "The reply's put fact and its `us` are of the last
  attempt that ended published and, where none did, of the last attempt"
  (`docs/decisions/2027-01-01-0214-c-program-put-again-behind-an-unread-session.md`).
  The program and its cases follow `main`'s, which
  `program::a_put_published_under_a_session_it_did_not_read_is_put_again_and_its_published_attempt_stands`
  of the test target `c_client` holds.
  The conflict is open, nobody who works on the code settles it, and it
  ends only by a decision that names both sentences.

## Later decisions beside an older promise

Where a later decision states what the build does and an older sentence
promises otherwise, the two stand so: the later entry says what the build
does today, and it binds as it did, each requirement that it states and
each case that holds one with the force that it had, and nothing in this
entry makes one of them optional; the older promise is still owed; the
later entry does not take it back, and the older promise takes nothing of
the later entry back. Four such pairs stand. Each later entry is a rule of
the program and of its judge, and each pair is of the second kind, as
"Where the two sentences pull apart" sorts it. Each line names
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
words. A record's older words stand in the open row named beside it. The
older words of a source file stand here whole, since the file holds no
copy.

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
     with the last attempt's ending as its answer, and its reply states the
     count of its attempts as `attempts` and, for a put that did not
     publish, the owner's status of its latest attempt that ended `Failed`
     as `refused`, whatever the last attempt's ending: an attempt the limit
     cut says nothing of the owner." (`200f90300c63`).
   - The head text of `crates/kestrike/src/native/hosted/words.rs`, the
     bullet THE WORDS HOLD NO REQUEST LOGIC: "The word `put` is beside that
     a caller that puts again by its own decision, as a service does behind
     an owner change: behind an attempt that ended otherwise than
     `Published`, `Stopped` or `Contained` it rests [`REST`] and submits
     the same key, version and bytes as a new write, until one attempt ends
     `Published` or the step's limit leaves no time for a further one
     ([`again`])." (`200f90300c63`).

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
   - The head text of `crates/kestrike/src/bin/kestrike-client.rs`, the
     paragraph on `check requests`: "`ok` is true only where the fill set's
     four puts read `Published`, the start's put fact holds one put or more
     and each of its puts is of the generation that seed and cycle give,
     their sum, and reads `Published`, the gets of all of them read
     `Complete` with the digest of the bytes the seed gives, the miss names
     the seed's absent key and reads `Missing`, and `--gets` gets from
     `--threads` threads read `Complete` with their objects' digests."
     (`56b6ef5fa27d`).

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
     `crates/kestrike/src/bind/boot_mark.rs`: "Behind the directory's sync
     the lay looks at the name once more and answers with the mark only
     where the name links the file it laid: [`BootMarkRefusal::Displaced`]
     where it links another file, which stays, and `Step` where it links
     nothing or the look fails, behind which the lay removes its own mark
     where that still stands." (`22f2af9ec285`).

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
   - The head text of `crates/kestrike/src/net/driver/mod.rs`, the bullet
     on a takeover inside a slot: "When the policy record of an endpoint
     that holds no fault leaves up, the records of its slot's other
     endpoints start their backoff anew, and one of them that reads up,
     holds no fault and does not hold the slot's route is first shown an
     unrouted refusal, which takes it down for one opening time. So a
     standby is opened within one opening time of the owner's leaving,
     whether its openings had failed or its record read up over a session
     the route has left." (`deaa11fc509c`).
   - The head text of `crates/kestrike/src/net/driver/router.rs`, the
     part RESET BY THE SLOT of the bullet ONE RECORD A PEER, to the
     bullet's end: "RESET BY THE SLOT: when the record
     of an endpoint that holds no fault leaves up, each other endpoint of
     its slot, and no endpoint of another slot, has its record hastened, as
     [`Record::hastened`] states, so a standby whose openings failed while
     the owner served is opened within one opening time of the owner's
     leaving. One of them that reads up, holds no fault and does not hold
     its slot's route is first shown what an unrouted refusal shows, which
     takes its record down for one opening time. The walk stops at an
     endpoint that admits, so a standby listed behind the serving owner is
     offered nothing: its record reads up over a session the route has
     left, or one the engine ended, and holds no opening time, and the
     owner's leaving is the one event that shows its slot needs it. An
     endpoint that holds the route keeps its record as it stands, and one
     under its slot's fault is left to the offers that pass it over. A
     faulted endpoint served nothing, so its record's leaving up at a
     passed-over offer hastens no one and the slot's other endpoints keep
     their backoff." (`deaa11fc509c`).
   - BOUNDED of the head text of `crates/kestrike/src/net/driver/policy.rs`:
     "An activating READY resets `k`, and so does [`Record::hastened`],
     which also brings a down record's next opening to no later than one
     opening time behind the turn in which another peer of its slot left
     up." (`deaa11fc509c`).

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
   - The head text of `crates/kestrike-c/native/c_client.c`, the paragraph
     on the step `put`: "The step `put` is a caller that puts again, as the
     hosted program's is: behind an attempt that ended otherwise than
     published, stopped or contained it rests REST_US and submits the same
     key, version and bytes as a new write, by this program's decision and
     never by the library's, while that leaves time ahead of the step's
     deadline, until one attempt ends published.", and "The put's fact
     names the last attempt's ending and `refused` the status of that
     attempt or of an earlier one, so a failed reply of more than one
     attempt does not say that the object is unpublished: an attempt that
     ended unknown may have published." (`98b352529ddd`).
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

## READ IN THE SOURCE, BEHIND NO NOTICE

Each line is a road on which the source does otherwise than an older
promise says and behind which no notice stands. The number is the
promise's. Each line says whether a case of the tree takes the road and
what that case tells apart on it: a case that takes a road and asserts
nothing of its outcome shows nothing of the promise there.

- 1: `put_again` of `crates/kestrike/src/native/hosted/words.rs` returns at
  a submit that the table refuses for another cause than `Busy`, which is
  `Invalid`, `Stopped` or `Contained`. One case takes the road, at
  `Contained`:
  `native::hosted::words::tests::every_step_of_a_contained_runtime_replies_the_one_contained_error`
  runs a `put` over a contained shell and asserts the outer reply alone,
  `failed code=check:contained`, which the service writes in the place of
  the step's own reply. It reads neither the put's ending nor the count of
  its attempts, so it does not tell a word that returned at the refusal
  from one that submitted again. No case of
  `crates/kestrike/src/native/hosted/words_tests.rs` runs the word at a
  table that refuses `Stopped` or `Invalid`.
- 2: `check` of `crates/kestrike/src/native/hosted/words.rs`, through
  `spared`, passes under `restart` and `takeover` a get of an earlier
  put's object that read `Missing` beside a fill set read exact. No case
  hands `check` such a status. Each row of
  `words::check_requests_under_an_arm_holds_the_owners_of_the_last_two_puts_and_their_tenures`
  of the test target `client_cli` that passes under an event arm reads
  every object whole, or the fill set and the earlier put `Missing`
  together. The cases of `crates/kestrike/src/native/hosted/words_tests.rs`
  that run `check` under `restart` take the status of a start behind a
  relaunched owner and assert of its get fact the last reading alone.
  `native::hosted::words::tests::an_object_put_again_behind_an_owner_change_may_miss_at_no_place_of_the_walk`
  asserts which puts `spared` names and runs no check.
- 5: `Router::qualifies` of `crates/kestrike/src/net/driver/router.rs`
  gives no recovery to the leaving of a generation that was not seen
  holding the slot's route and does not hold it, so `Router::recover`
  writes no other endpoint's record there. Two cases take the road with no
  endpoint of the slot up and holding the route, and each tells the two
  outcomes apart.
  `net::driver_tests::owners::a_holder_whose_session_is_spent_is_opened_in_the_turn_of_its_refusal_beside_a_deposed_mate`
  asserts that the other endpoint's record reads an opening begun in the
  turn of its own refusal, where a record shown the refusal at the leaving
  reads down for one opening time; its control
  `net::driver_tests::owners::negative_control_a_latch_of_the_endpoints_lifetime_qualifies_a_deposed_generations_leaving`
  plants that recovery.
  `net::driver_tests::owners::a_slot_that_never_had_a_serving_endpoint_begins_no_recovery_and_opens_nothing_while_idle`
  asserts that no session is opened behind the READYs that follow the two
  refusals; its control
  `net::driver_tests::owners::negative_control_a_leaving_that_qualifies_without_the_route_begins_a_recovery`
  plants a recovery there. In that case both records go down by their own
  refusals of one put in one turn, each behind an answered opening, so it
  does not tell a hastened record from one left as it stood.
- 5: `Router::rekeyed` of that file starts every endpoint's record anew
  behind a rekey's commit, those of each other slot among them. Two cases
  take a commit:
  `net::driver_tests::owners::rekeys::behind_a_commit_no_frame_leaves_at_the_old_epoch_and_each_session_serves_under_the_new_key`,
  over three slots of one endpoint each, and
  `net::driver_tests::owners::rekeys::behind_a_commit_a_slot_of_an_owner_and_its_standby_recovers_its_standby_with_no_request`,
  over one slot. In both, each endpoint's record reads up ahead of the
  commit and its own session ends there. Neither holds, at a commit, an endpoint of
  another slot whose record reads down or counts a failed opening, so
  neither tells a record started anew from one left as it stood.
- 5: `Router::counted` of that file, inside a recovery, takes the record of
  an endpoint that reads up and whose READY names another shard than its
  slot declares down as an unrouted refusal does. No case of
  `crates/kestrike/src/net/driver_tests/owners.rs` brings a READY of
  another shard to an endpoint whose slot recovers. The cases that hold a
  faulted endpoint at a recovery's beginning show it the refusal in
  `Router::recover`, which the conflict of promise 5 names; the history
  `the_faulted_standby_behind_the_leaving` then ends the fault at that
  endpoint's next READY.
- 6: `quiet_link` of
  `crates/kestrike/src/native/hosted/runtime_tests/further_counts.rs` reads
  `poll_turns` behind turns that ran free ahead of the nine stepped ones,
  so two runs' totals can differ. The case
  `native::hosted::runtime_tests::further_counts::a_link_that_fails_the_client_s_calls_reads_otherwise_than_an_owner_that_stays_silent`
  takes the road at both of its runs: `quiet_link` puts each total's rise
  over the nine stepped turns in the total's place ahead of the comparison.
  So the case compares no two totals, and it does not tell two totals that
  are equal from two that differ.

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
proof. Until one stands, the older promise stands. A repair that would keep
an older promise of the second kind, as "Where the two sentences pull
apart" sorts it, goes ahead of no decision that names both sentences, and
it takes out no case of `main`.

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
