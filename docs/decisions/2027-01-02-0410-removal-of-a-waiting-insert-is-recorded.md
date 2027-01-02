# 2027-01-02. A removal of an object whose INSERT still waits is recorded ahead of it, and the owner that first writes a shared tail page owes the replay's memory bound

On a volume that shares tail pages an upload can be answered ahead of its
page's write, and its INSERT then waits for that write. Where the tenure's
suffix is required, an INVALIDATE, an eviction, an expiry or a later version
that takes such an object out of the index now has its REMOVE accepted ahead
of any change, as for every other object: `clear_member` in
`crates/kestrike/src/storage/remove.rs` and `install` in
`crates/kestrike/src/storage/publication.rs`. The REMOVE names the object's own
incarnation, and the waiting INSERT is never appended. Both places made an
exception for a waiting object, which this entry ends.

Reason: `docs/durability-guarantees.md` says that the invalidation of a
resident object appends its record ahead of any change, and that a required
suffix must accept the removal record before the clear. Neither sentence names
an exception. "Ahead of any change" is the order against the resident, the
membership and the replacement: an attempt of the key that is still running can
be revoked ahead of the append, as for every other object. The code gives way,
and no sentence of the guarantees changes.

What follows from the record:

- A refusal, also by a required log that is not open, leaves the binding as it
  was, and an INSERT that still waits can still be recorded. A log that is not
  required takes no record, as before.
- Beside the rights of its page and of its readers, the object's slot also waits
  for the recorded position while the volume admits work: the REMOVE's block, or
  that of a later removal, has to be durable and certified past.
- A start that meets a whole REMOVE in the part of the log that it follows finds
  no entry that it names, counts it among the removals and goes on. The cases in
  `crates/kestrike/src/storage/volume/tail_tests.rs` decode the REMOVE from the
  writer's durable prefix, and show of the start what it installed.

One way out keeps no record. Where a page fails, the volume tries the exact
removal with no record, by a step of its own (`Step::GivenUp`, which
`leave_index` in `crates/kestrike/src/storage/volume/tail.rs` asks for). Where
the log has not taken the INSERT, the volume tries it once more in the turn at
or behind its deadline. Where that fails too, the volume gives the INSERT up and
tries the same removal. A busy gate can put that try off, by more than one turn.
No INSERT waits any more then, and a log that refused the REMOVE as well would
hold the object in the index.

`quint/tail.qnt` and `quint/tails.qnt` keep the step in which a waiting object
leaves with no record. `quint/README.md` says beside each such step what the
code does more. No trace ties either model to the code.

## The duty of the change that lets an owner write a shared tail page

No owner of this build has that right (`AttachShape::SHARES_TAILS` is false), so
no log of today holds a REMOVE of a waiting object. Ahead of the first owner
that has it, a log of such removals has to stay inside the replay's memory bound
(`Bound` in `crates/kestrike/src/storage/recovery/held.rs`).

The replay keeps the name of each REMOVE that meets no INSERT of the log, and
the bound charges one such name for each entry of the checkpoint. In the log of
an owner of this build each REMOVE names a row of the checkpoint or an INSERT of
the log. A REMOVE of a waiting object names neither, and one upload over a
waiting version writes one.

The case
`the_fold_reports_a_log_of_removals_that_name_no_entry_past_the_bound_and_not_installable`
of `crates/kestrike/src/storage/recovery/held_tests.rs` drives the replay's fold
over such a log and reads its report: the log passes the bound and cannot be
installed. It runs no start. That a warm start refuses such a log and installs
nothing is the rule of `stage_warm` in
`crates/kestrike/src/storage/volume/warm.rs`, which refuses a report that names a
block past the bound (`suffix.crowded`). The case
`each_refusal_the_stage_chooses_records_its_cause_and_the_reason_prints_it` of
`warm_tests.rs` beside it holds that refusal.

In that case a table of 1,024 slots, with one extent an object and no tables of
shared pages, passes the bound at LSN 1,469, in atomic blocks of short removals
that state no session. With those tables, and packed as tightly, a table of
1,834,944 slots passes it at 16.6 million names: at LSN 104,893 in atomic blocks
and at LSN 107,844 in sealed ones. A region of 262,147 blocks asks its next pass
when half of it is left.

So the sentence of 2026-12-30 on the short removals in `docs/DECISIONS.md`, that
each log that an owner can write stays below the count that the long form set,
holds for every owner of this build and ends with that right.

Four forms were weighed for that change, and none is built here:

1. A removal is refused while the INSERT waits. It holds back each INVALIDATE
   and each later version of a key that is written often.
2. The writer counts such removals behind each cut and refuses them past a cap.
   It needs a count for each cut, and past the cap it is the first form until
   the next Publish.
3. The bound charges each of them. A full region then costs a multiple of
   today's charge, which every start on that kind of device would pay.
4. Past its bound, the table drops each name of a slot but the first. Its
   premise, that the first name of a slot behind the cut is the only one that can
   name a row of the checkpoint, is not shown for each level, hole and cut that a
   replay can meet.
