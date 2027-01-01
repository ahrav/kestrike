# 2027-01-01. `check requests` reads an owner only as a start states one

`Publisher::read` of `crates/kestrike/src/native/hosted/words.rs`, the
reader of an owner in the fact `session` of a `status`, gives `None` for
an owner that no start can state:

- an endpoint that is no index a driver can hold, which is one at or
  above `MAX_PEERS` of `crates/kestrike/src/net/datagram.rs`, with a
  session beside it or with none;
- a tenure that `ShardGeneration::new` or `ActivatedEpoch::new` of
  `crates/kestrike/src/net/ownership.rs` refuses: a generation of zero
  or of 2^32 and above, an odd epoch, and an epoch above
  `ActivatedEpoch::MAX`;
- an epoch of zero, the tenure whose attempt has not activated
  (`ActivatedEpoch::is_activated`);
- an owner boot nonce of zero;
- a session with no endpoint.

`check requests` then answers `check:session`, the code it gives every
`session` that holds an entry the reader does not read, under
`control`, `restart` and `takeover` alike. This adds to the entry of
2026-12-30 in [Decisions](../DECISIONS.md) that opens "The program's
word `put` submits the same object again by its caller's decision": its
part (3) says what an arm asks of two owners, and this decision says
which owners the check reads.

The invariant: the check credits a change of owner only between two
sessions that an owner can have announced.

Reason: the reader took the tenure as two numbers, the nonce as any 32
hexadecimal digits and the endpoint as any number, and both event arms
hold the later tenure above the earlier one by those numbers. A status
whose later tenure read `1.3` above `1.2` so passed, though the epoch of
an activated attempt is even. A check that passes a status no run can
have produced shows nothing about the run.

No start states a refused owner. The fact has two writers,
`Publisher::of` in that file and `published_by` of
`crates/kestrike-c/native/c_client.c`, and both state what a put's
completion and its endpoint's row hold. The endpoint is the index of the
endpoint whose reply decided the put, among the driver's clients, of
which a driver takes `MAX_PEERS` at the most. A session is stated only
of an endpoint that was read and has a row, and it is that row's active
session, which a READY activated: `ReadyBody` refuses a tenure outside
the two types and one that is not activated, and a frame bears an owner
nonce of zero only as a HELLO, which a client sends ahead of the
owner's CHALLENGE and which names no owner. So the check of an honest
run reads as it did.

Why no reason code of its own: a refused owner makes its `session` one
of another form, and the check has a code for that. This decision adds
and changes no reason code and no word or fact of a `status`.

Each bound keeps its one owner. The reader calls the two constructors,
`is_activated` and the constant, and holds no number of its own. It
holds the endpoint to what a driver can hold and not to the two
endpoints that the words of `kestrike-client serve` and of the C program
take: a `status` does not state its driver's count, and that narrower
bound stands with the readers of those words.

What it costs: a status that a stand-in or a hand wrote with such an
owner fails the check where it passed before. Under an event arm that
is a pair whose tenures stood in order as numbers. Under `control` it
is a pair of two such owners that showed no change, one put with such
an owner, and a pair in which one owner stated a session and no
endpoint. One stand-in of the tree wrote such owners: the scripted
owner of the C program's cases,
`crates/kestrike-c/tests/c_client/scripted.c`, raised a tenure's epoch
by one at each act and opened a takeover's generation at epoch 1, and
the case that asks the hosted check a verdict over its statuses failed
behind this decision. Since this decision it raises an epoch by two and
opens a generation at epoch 2, and the expected texts of its cases in
`crates/kestrike-c/tests/c_client.rs` follow; the C program is
unchanged.

Not shown: no owner and no client ran on a device for this decision.
The cases hold the reader over written texts and the program over
scripted statuses. That no start states a refused owner rests on the
reading of the two writers and of the types above, and on one case that
reads back each owner at the ends of the ranges; no case drives a
driver to its last endpoint or a shard to its last generation.

Rejected:

- A reason code that names the owner, as `check:owner`. Each reader of
  the `RESULT` line would have to learn it, the fault is the form of
  the pair, and the code of a pair of another form already says so.
- The endpoint held to two, the most that a start's words give. The
  check would hold a second copy of a bound that the words' readers
  own, and it would refuse the status of a start with more endpoints
  the day those words take more.
- The generation and the epoch kept in `Publisher` as their types. The
  writer's side reads them from those types already, and the reader is
  the one place that takes them from text; the change would reach the
  writer, the comparison and the text with no refusal gained.
