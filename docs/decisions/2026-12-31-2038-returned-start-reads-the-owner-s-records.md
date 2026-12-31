# 2026-12-31. A returned start that left no record exits 1 only where no record of an owner stands for it

This file replaces in part the entry of 2026-12-27 in [Decisions](../DECISIONS.md)
that opens "A record that only an entered owner writes joins every reader of
such records in the change that adds it". That entry names `behind` among the
gated module's readers that take a start's tenure from its tenure record or
from its open record alone, and says that they stand as they were. For `behind`
of `gated/returned.rs` this file holds; for the other readers that entry and
the entries behind it stand. Paths are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`.

**The read.** `behind` gives `returned_start` its exit behind a launch. Where
the start it launched left no `cell-returned.<ordinal>`, it asks `unentered` of
`cell/commands.rs`, the cell's admission of an owner, for that start. It exits
1 only where no owner ran by that answer: no entry stands at the name of the
start's tenure record or of a record of `OWNED` of `cell/exercise.rs`. An entry
at one of those names, whatever it holds, exits 3, and so does a lookup of one
of them that fails for another cause than that no entry stands. The line it
tells keeps its form, `start <n> left no cell-returned.<n>; its tenure entered:
<true or false>`, and reads `true` wherever the exit is 3. Exit 2 behind a
refused launch stays, and a record that stands is judged as before.

Reason: the rule of that entry. An entry at the name of a record that only an
entered owner writes shows by its presence alone that an owner entered the
start's tenure, also where the tenure record is gone. A returned owner
publishes its end record behind every return of its tenure (`owned` of
`cell/commands.rs`). On a directory that lost the tenure record and held no
returned record, the start read the tenure record's name alone, told that no
tenure entered and exited 1, the exit of a case that failed with no served
write. An owner that entered may have sent its one write, so the write's end is
unknown there, and exit 3 is the exit for a served or an unsettled write.

**What this does not give.**

- A directory that lost every record of the start's owner shows nothing of
  that owner, and the start exits 1 there, as before.
- Where the start history does not list, or lists another last start than the
  one behind the launch, `behind` exits 1 ahead of this read, as before. This
  file decides nothing for that branch.
- The read looks names up and opens no entry. It is one more read of the
  admission's list, so a kind that joins `OWNED` joins it.

The case `a_start_that_left_no_record_exits_1_only_where_no_record_of_an_owner_stands_for_it`
of `gated/returned_tests.rs` holds the exit and the line for an end record with
no tenure record, the exit for an entry of each kind of `OWNED`, and exit 1 for
a start record alone. No case reaches the failed lookup: a directory that
refuses a lookup refuses the reads ahead of it. No cycle on hardware ran.
