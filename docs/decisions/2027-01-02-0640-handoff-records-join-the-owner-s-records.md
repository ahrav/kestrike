# 2027-01-02. The two records that the first owner of a planned handoff writes join the list of an owner's records

This file applies the entry of 2026-12-27 in [Decisions](../DECISIONS.md)
that opens "A record that only an entered owner writes joins every reader of
such records in the change that adds it" to two kinds that came with the
planned handoff and joined no reader. It goes with the file of 2026-12-31 that
opens "A returned start that left no record exits 1 only where no record of an
owner stands for it", whose read takes its kinds from the same list. Paths are
under `crates/kestrike/src/storage/device/spdk/hardware_tests/`.

**The list.** `OWNED` of `cell/exercise.rs` gains two kinds, `handoff` and
`handoff-fault`, the records
`cell-handoff.<ordinal>` and `cell-handoff-fault.<ordinal>`. The gated owner
of a planned handoff's first host publishes the first on a serving turn, ahead
of the request that it delivers to its own inbox (`publish` of
`gated/handoff/tenure.rs`). The hook of that owner's lane thread publishes the
second behind the return of a transfer whose store write took a scripted fault
(`transferred` of `gated/handoff/faults.rs`). Each stands behind its start's
tenure record, at that start's ordinal.

The command `handoff` publishes `cell-handoff.<ordinal>` a second time, behind
the owner's end, and only over that owner's record of its ask: where no such
record stands it publishes nothing (`asked` of `gated/handoff/commands.rs`).
So an entry at the name shows the owner's write. It is the one kind of the
list that a command writes as well.

**The readers.** The five loops over the list count the two kinds as they
count the loaded record: the cell's admission of an owner (`unentered` of
`cell/commands.rs`), which the owner's entry, the check of a return, a walk
of `cell/replace.rs` and `returned_start` read; the refusal of a record above
the last start (`none_above` of `cell/units.rs`); the search for the tenure
ahead of a start (`named_below` of `cell/exercise.rs`, for `preceding` and
`clean`); and `tenures` and `left` of `gated/hold.rs`, which the first-tenure
rule of the writes record, the form of a takeover and a successor's restart
read.

Reason: the rule of that entry. A reader that omits such a kind takes a start
whose other owner records are gone as one that no owner entered, and the
device may hold that owner's writes. Ahead of this change a returned start
whose launched start left a handoff record, no returned record and no other
record of its owner exited 1, the exit of a case that failed with no served
write.

**What changes for a caller.**

- On a state directory that lost no record, no reader answers otherwise: each
  of the two records stands beside its start's tenure record, and at no
  ordinal above the last start.
- Where a start's tenure record is gone and one of the two records stands,
  the start counts as one that an owner entered. The admission refuses a
  second owner of it, `clean` refuses the entry by its name, the first-tenure
  rule and a successor's restart count it, and `returned_start` exits 3 with
  `its tenure entered: true`.
- An entry of either kind above the last start is refused by its name, as an
  entry of the other kinds is there.
- A name under `cell-handoff.` or `cell-handoff-fault.` that holds no ordinal
  and is no staging name is refused by the readers that list a kind's names.
  The records `cell-handoff-ask.<ordinal>` and
  `cell-handoff-resolved.<ordinal>` stand under other prefixes.
- Each reader that lists a kind's names lists the state directory twice more,
  and each that looks the names up looks up two more.

**What this does not give.**

- The commands' records of the two exercises stay out: `cell-handoff-ask` and
  `cell-handoff-resolved` of the planned handoff, and `cell-damage` and
  `cell-struck` of the damage step. A command writes each and no owner does,
  the last three under the ordinal of the start that follows.
- The lookup of the start that a gated start stands behind (`earlier` of
  `gated/instants.rs`) counts its eight kinds and neither of these two. Whether
  their writer stands behind the publication of its start's open record was
  not decided here.

The cases: `a_start_that_left_no_record_exits_1_only_where_no_record_of_an_owner_stands_for_it`
of `gated/returned_tests.rs` holds a row for each kind of `OWNED` and fails
where the list holds a kind with no row. `ENTERED` of `cell/exercise_tests.rs`
gains the two kinds, so the cases of the admission, of `clean`, of the check
of a return and of `none_above` hold them, and
`an_owner_s_record_that_stands_with_no_tenure_record_is_an_entered_tenure` of
`gated/reading_tests.rs` holds a row for each. No cycle on hardware ran.
