# 2027-01-02. The record that a gated owner under a cut's hold leaves ahead of its Register joins the list of an owner's records

This file applies the entry of 2026-12-27 in [Decisions](../DECISIONS.md)
that opens "A record that only an entered owner writes joins every reader of
such records in the change that adds it" to one more kind that came to the
tree with no reader. It extends the list of the file of 2027-01-02 that opens
"The two records that the first owner of a planned handoff writes join the
list of an owner's records". Paths are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`.

**The list.** `OWNED` of `cell/exercise.rs` gains one kind, `cut-went`, the
record `cell-cut-went.<ordinal>`. A gated owner whose cycle's `cell-cut`
gives it a hold creates the record new where its driver's wrapper meets the
Register of its tenure, ahead of that command's submit (`Hold::park` of
`gated/cut/mod.rs`, called from `submit_reservation` of `gated/relay.rs`),
and writes its one line behind the hold's end. The Register is a device step
of a tenure. So the record stands behind its start's tenure record, which the
owner's entry publishes ahead of the owner's first device step, and ahead of
its open record. No command writes the record. The case `cut_check` reads it
by the path that its caller names.

**The readers.** The five loops over the list count the kind as they count
the loaded record. What each then refuses, on a directory in which the
start's tenure record is gone and the entry stands:

- the cell's admission of an owner (`unentered` of `cell/commands.rs`)
  refuses a second owner of the start at its locked entry, with the code
  `entered`; the check of a return does not pass the start over, the walk of
  a replace's check refuses it, and `returned_start` exits 3 with
  `its tenure entered: true`;
- the refusal of a record above the last start (`none_above` of
  `cell/units.rs`) names an entry of the kind above the last start, for each
  command that reads it: `start`, the readers of the last open, `stop` and
  the gated `kill`, the gated `replace` step, the zone loop and the owner's
  entry;
- the search for the tenure ahead of a start (`named_below` of
  `cell/exercise.rs`, for `preceding` and `clean`) visits the start that the
  entry names and refuses it by the entry's name;
- `tenures` and `left` of `gated/hold.rs` count the start as one that entered
  a tenure: the first-tenure rule of the writes record begins no record behind
  it, the form of a takeover counts it, and a successor's restart refuses it
  by the entry's name.

Each of the loops that lists a kind's names refuses a name under
`cell-cut-went.` that holds no ordinal and is no staging name.

Reason: the rule of that entry. The owner creates the record inside its
tenure, so an entry at the name shows by its presence that an owner entered
the start, also where the tenure record is gone. A reader that omits the kind
takes such a start as one that no owner entered, and the device may hold that
owner's Register and its writes. The case that sorts each kind of record that
the sources name found the kind: it stands in no list of that case, since a
list that named it as left out would hold the omission open.

**What changes for a caller.**

- On a state directory that lost no record, no reader answers otherwise: the
  record stands beside its start's tenure record, and at no ordinal above the
  last start.
- Each reader that lists a kind's names lists the state directory once more,
  and each that looks the names up looks up one more.

**What this does not give.**

- The lookup of the start that a gated start stands behind (`earlier` of
  `gated/instants.rs`) does not count the kind: the record stands ahead of
  its start's open record, so an entry with no open record is what an owner
  that was cut ahead of its open leaves.
- `cell-cut-ring.<ordinal>` stays out. The owner's command maps the ring
  ahead of its entry, also where that entry is refused later (`armed_in` and
  `ring_of` of `gated/cut/mod.rs`, ahead of `owner_held` in
  `gated/commands.rs`), so an entry shows no entered tenure. The case that
  sorts the kinds names it with its writer, beside the tenure record, the
  armed record, the record of a takeover's form and the process record of
  the binding's gated owner. The two entries of a cut are the positive and
  the negative control of the list:
  `clean_counts_an_earlier_start_s_owner_records_and_refuses_each_with_no_tenure_record`
  of `cell/exercise_tests.rs` and
  `a_second_owner_is_refused_where_one_owner_record_of_the_start_stands` of
  `cell/commands_tests.rs` refuse the cut-went record alone and pass the ring
  alone.

The cases: `ENTERED` of `cell/exercise_tests.rs` gains the kind, so the cases
of the admission, of `clean`, of the check of a return and of `none_above`
hold it; `a_start_that_left_no_record_exits_1_only_where_no_record_of_an_owner_stands_for_it`
of `gated/returned_tests.rs` and
`an_owner_s_record_that_stands_with_no_tenure_record_is_an_entered_tenure` of
`gated/reading_tests.rs` hold a row for it; and
`each_kind_of_record_that_the_sources_name_stands_in_the_owner_s_list_or_is_sorted_here_with_its_writer`
of `cell/exercise_tests.rs` fails for a kind that no list holds. No cycle on
hardware ran.
