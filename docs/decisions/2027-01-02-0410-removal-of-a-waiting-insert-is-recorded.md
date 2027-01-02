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
an exception. The code gives way, and no sentence of the guarantees changes.

What follows from the record:

- A log that refuses it, a required log that is not open among them, leaves the
  object a hit with its INSERT still to come. A log that is not required takes
  no record, as before.
- The object's slot returns once the REMOVE's block is durable and certified,
  and no longer as soon as its page and its readers let go of it.
- A start that reads the REMOVE finds no entry that it names, counts it among
  the removals and goes on.

One way out keeps no record. Where a page fails, or the log takes no INSERT
inside the time that the guarantees give it, the volume gives the INSERT up and
takes the object out of the index by a step of its own (`Step::GivenUp`, which
`leave_index` in `crates/kestrike/src/storage/volume/tail.rs` asks for). No
INSERT waits any more then, and the log that refused the INSERT would refuse the
REMOVE and hold the object in the index.

`quint/tail.qnt` and `quint/tails.qnt` keep the step in which a waiting object
leaves with no record. `quint/README.md` says beside each such step what the
code does more. No trace ties either model to the code.

## The duty of the change that lets an owner write a shared tail page

No owner of this build has that right (`AttachShape::SHARES_TAILS` is false), so
no log of today holds a REMOVE of a waiting object. Ahead of the first owner
that has it, a log of such removals has to stay inside the replay's memory bound
(`Bound` in `crates/kestrike/src/storage/recovery/held.rs`).

The replay keeps the name of each REMOVE that meets no INSERT of the log, and
the bound charges one such name for each entry of the checkpoint. Until now each
REMOVE named a row of the checkpoint or an INSERT of the log. A REMOVE of a
waiting object names neither, and one upload over a waiting version writes one.
A log that passes the bound is refused, and the start installs nothing.

The case `a_log_of_removals_that_name_no_entry_passes_the_bound_and_installs_nothing`
of `crates/kestrike/src/storage/recovery/held_tests.rs` holds what happens
today.

For a table of 1,024 slots the bound is passed at block 1,469 of such a log. By
the same bound a table of 1,834,944 slots that holds the tables of shared pages
passes it from about 104,400 blocks on, at 16.6 million names. A region of
262,147 blocks asks its next pass when half of it is left.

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
4. Past its bound, the table drops each name of a slot but the first. It rests
   on a premise that is not shown: that the first name of a slot behind the cut
   is the only one that can name a row of the checkpoint. It fails where the
   checkpoint can hold the row of an object whose INSERT stands behind the first
   block that the replay reads. A REMOVE of a waiting object, the INSERT of the
   slot's next object and that object's own REMOVE can then stand there in this
   order, and dropping the last one brings back what an INVALIDATE took out. The
   place to settle it is `begin_capture` in
   `crates/kestrike/src/storage/capture.rs`, which reads the last step of the
   membership and seals the cut under one hold.
