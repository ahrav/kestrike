# 2027-01-02. `check requests` reads a status only as a start states it: an endpoint, the entries of `session`, a first hit and the keys

Four rules join the reader of a `status` in
`crates/kestrike/src/native/hosted/words.rs`. Each turns down a status
that no right run gives and that the check read as good.

1. **An endpoint.** `Publisher::read` gives `None` for an endpoint at or
   above `PEERS` of that file, which is 2, with a session beside it or
   with none. `parse` of `crates/kestrike/src/native/hosted.rs`, the
   reader of a start's words,
   refuses a third `--endpoint` by the same constant, and a start
   numbers its endpoints from 0, one for each `--endpoint`. The C program's
   reader holds `PEERS` of `crates/kestrike-c/native/c_words.h`, and the
   table `STATED` of `crates/kestrike-c/tests/c_client.rs` holds that
   line to the Rust one. `MAX_PEERS` of
   `crates/kestrike/src/net/datagram.rs` is unchanged and stays the
   driver's bound.
2. **The entries of `session`.** Under every arm, `owners` holds the
   entries of the pair to the puts of the put fact: they number the
   puts, and two at the most, and name the last puts in their order.
   Before, an event arm alone read the names, and only of two entries.
3. **A first hit.** `owners` holds no pair beside a `first_hit_us`
   unless the pair has two entries whose owners show a change, by
   `Publisher::changed`. A control so passes no status that states a
   first hit.
4. **The keys.** `facts` reads no status that holds a key outside
   `KEYS`: the eight facts that `Service` states and `peers`, which the
   C program's start states behind them. A program that states a new
   key has the check changed with it, in that list.

The first three answer `check:session`, the code of a pair of another
form, once the status, the fill and the put facts hold. The fourth
answers `check:status`, the code of a status that was not read. No
reason code, no word and no fact of a `status` is added or changed.

This replaces three sentences of the decision of 2027-01-01,
[`check requests` reads an owner only as a start states one](2027-01-01-1519-check-reads-an-owner-only-as-a-start-states-one.md),
each of which stands there with its mark: that the endpoint's bound is
a bound of the form and no more, that the reader holds the endpoint to
what a driver can hold, and the rejected alternative "The endpoint held
to two".

The invariant: the check credits a run only on a status that a start
of one of the two programs can have stated.

Reason: results are judged by this command, and a check that passes a
status no run can have produced shows nothing about the run. A reading
of the decision of 2027-01-01 found that its reader took an endpoint
that no start numbers, and that a control took any name, or none, in
an entry.

Why no right run is turned down. Each rule is read from the two
writers, `Service` in `words.rs` and `keep` with the step `get` in
`crates/kestrike-c/native/c_client.c`:

- A start numbers the clients of its driver from 0 and has two at the
  most, so the endpoint that decided a put is 0 or 1.
- `Service::kept` runs for each put that ended `Published` and for no
  other, joins the object to the pair and keeps the last two. The put
  fact holds each put word's ending, and the check asks each
  `Published`. So behind one put the pair holds that put, and behind
  two or more it holds the last two in their order.
- A start states `first_hit_us` at a `get` only where the `put` word
  ahead of it met a change, which `Service::kept` reads by
  `Publisher::changed` between the two owners that the pair then
  holds, and every `put` word takes the fact away at its start.
- The keys are the eight that `Service` inserts and, in the C program,
  the eight of its table `FACT` and `peers`.

The opposite does not hold and is not asked: an event arm passes a
status that states no first hit, since a first `get` that read no
object takes the put's instant, and a second `get` then passes with
no first hit stated.

The one constant: the decision of 2027-01-01 rejected a bound of two
because the check would hold a second copy of a bound that the words'
readers own. It holds none: the start's reader and the check read the
one constant, and the day a start's words take a third endpoint the
check takes it with them.

What the check still cannot know: whether a start with one endpoint
was asked about two. A `status` states no count of its endpoints, and
the check reads no `peers`, so endpoint 1 in the status of a start
that was given one `--endpoint` reads as an owner's.

What stays open, each with its loss:

- A status that states no `session` over a published put passes as a
  control, as it did before that pair was, and so does one whose
  entries state `-:-:-`, an owner of which nothing was read. A control
  that passes on either says that the status shows no owner change; it
  does not say that one owner published both puts, or that the check
  read an owner at all.
- A takeover whose later owner bears the earlier owner's boot nonce
  passes: the arm asks another endpoint and a higher tenure, and shows
  no second boot.
- A put of another seed and cycle with the same sum reads as one of
  the checked cycle's, as the doc of `check` states.
- A `fill_exact` of a form that no start states fails nothing where
  every get is whole, and a control does not read it. That is the rule
  of the decision of 2027-01-02 that opens
  ["A served start keeps where each object of a fill set was put"](2027-01-02-0900-start-keeps-where-each-fill-object-was-put.md).
- The C program's writer of `session` prints its epoch through a path
  that no case holds to an odd epoch: an owner states none, and the
  scripted owner of the C program's cases states no tenure that a
  READY cannot name. The writer of `peers` is held to one.

What it costs. What passed before and fails now, each status by its
name in the case
`the_check_holds_each_entry_of_a_session_to_a_put_and_an_endpoint_to_a_start_s_two_and_passes_nothing_it_refused_before`
of `crates/kestrike/src/native/hosted/words_tests.rs`, which runs the
rule as it stood and the rule as it is over one table:

- under `control`, by the entries: the last put alone over two puts;
  one owner twice in the other order, with a first entry that bears no
  name, and over one put; one entry with no name, one of a put the
  status does not hold, and one of the put before the last; one
  endpoint twice with no session read, in the other order;
- by the endpoint: under `takeover`, a takeover by endpoint 2 or by
  endpoint 65,534 and one from endpoint 2; under `restart`, a restart
  at endpoint 2; under `control`, one owner twice at endpoint 2 with
  its session or with none, one put at endpoint 65,534, and one put at
  endpoint 2 with no session read;
- under `control`, by a first hit: beside one owner twice, beside one
  endpoint twice with no session read, beside one put, and beside no
  owner stated;
- by a key that no program states: under `control` beside one owner
  twice, and under `restart` beside a restart.

What failed before and fails now under another code: a restart at an
endpoint that is not read, to a lower tenure, answered `check:tenure`
and answers `check:session`; and a status with a key that no program
states answers `check:status` ahead of each code it answered.

Two stand-ins of the tree change with the rules. The scripted owner of
the C program's cases,
`crates/kestrike-c/tests/c_client/scripted.c`, ends its process at an
act that would activate a session at a tenure that no READY names, as
the act `reopened` behind the act `spent` did at generation 0, and at
one that does not stand above the last tenure the owner activated, as
the act `takeover` behind `spent` did. And the
hosted check of the C program's exercise is a child that a word of its
own starts, so that no variable of the environment turns the
exercise's case into the check.

Not shown: no owner and no client ran on a device for this decision.
That no right run is turned down rests on the reading of the two
writers above, on the cases of `words_tests.rs` that run a served
start over the simulated link and ask the check its verdict, and on
the C program's cases over the scripted owner. The tree holds no
saved status of a run on a device.

Rejected:

- The check reads `peers` and holds an endpoint to the count of its
  rows. The hosted program's start states no such fact, so the rule
  would hold for the C program alone.
- A status with a first hit and no change answers `check:status`. The
  fault is between the pair and the fact beside it, and the code of a
  pair that does not hold says so.
- An unknown key is passed over. A status is then read as good with a
  pair that no start wrote, and the check cannot say what it skipped.
