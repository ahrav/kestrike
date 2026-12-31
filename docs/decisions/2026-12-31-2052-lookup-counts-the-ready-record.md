# 2026-12-31. The lookup of the start that a gated start stands behind counts the ready record

This file replaces in part two entries of [Decisions](../DECISIONS.md): the
entry of 2026-12-27 that opens "On a state directory that lost records, three
readers of the measurement cell refuse ahead of their act where they admitted
it", which leaves the ready record as its open point and says that `earlier`
passes a ready entry with no open record over, and the entry of 2026-12-30
that opens "The lookup of the start that a gated start stands behind counts
seven kinds of record beside the open records", which says that the ready
record stays out. Where this file and one of them differ, this file holds.
Paths are under `crates/kestrike/src/storage/device/spdk/hardware_tests/`.

**The lookup.** `earlier` of `gated/instants.rs` counts eight kinds beside the
open records: the seven of the entry of 2026-12-30 and the ready record, which
it lists last. It refuses `cell-ready.<n> stands with no open record of its
start` by that entry's rule: for the latest start below the asked one that
holds a counted entry and no open record, where that start is later than the
start the lookup would answer, or where it would answer none. Of two counted
entries at that start it names the one it lists first, so the ready entry is
named only where none of the seven stands for the start. An entry beside an
open record of its start, and one of a start below the answered one, refuse
nothing, as before. Each reader of the lookup takes the refusal: the stream
check of a gated `start` ahead of its launch (`same_stream`), an owner's watch,
the gated `fill`, and the crash commands' reads of the start that the judged
one stands behind.

Reason: the rule of the entry of 2026-12-27 on a record that only an entered
owner writes. No owner leaves a ready record ahead of its start's open record.
A gated owner starts the record's writer on the turn that reads the
publication of its accepted open record as made (`Readying::start` of
`gated/commands.rs`), and the cell's own owner publishes the open record of
its announcement and then the ready record (`announced_row` of
`cell/commands.rs`). So a listed ready entry had its open record published
ahead of that listing, the order of the lookup's listings holds for it, and a
directory that lost no record is refused nowhere. With the open record of a
gated start gone and its ready entry standing, the lookup answered an older
start or none: `same_stream` passed a `start` given another stream than that
start's, and the start launched.

**The fixture.** The one recorded reason to pass the entry over was the crash
cases' fixture, which laid a ready record ahead of any open. `Cycle::started`
of `gated/crash_tests.rs` now lays the start and tenure records, the armed
record and the record of a takeover's form, and `ready_behind_open` lays the
ready record where the start's open record stands and reads warm or cold. The
three cases that the entry of 2026-12-27 names keep each assertion: a start
that entered and did not open holds no ready record in them, and the one that
takes the open record of a start away takes that start's ready record with it.

**What this does not give.**

- The cell's own owner publishes its ready record behind a refused open of its
  announcement as well, which no gated owner does. A ready entry with no open
  record shows that the start's open record is gone, and not what it read.
  Where the lost record read refused, the lookup now refuses a start that the
  standing record would have been passed over for. The names do not tell the
  two apart, `stop` already refuses a ready record with no open record of its
  start, and the lookup opens no surviving entry.
- Where the open record and every counted record of a start are gone, an older
  start or none answers, as before.
- The tenure, took, instant, loaded, successor, gated, status, end and returned
  records stay out, by the reasons of the entry of 2026-12-30.

Cost: a lookup lists the state directory nine times where it listed it eight
times. The lookups of a launch and of an owner's entry run ahead of the judged
owner's open, and no listing was added to a serving turn.

The cases: `a_start_is_refused_ahead_of_its_launch_where_a_ready_entry_stands_with_no_open_record_of_its_start`
of `gated/commands_tests.rs` holds a `start` to the refusal under each of its
four words, on a directory that kept the ready and armed records of a start
and lost its open, tenure, endings and end records. The cases of
`gated/instants_tests.rs` that hold each counted kind take the ready record
into their list, and one of them holds the ready entry to the last place of
the listing. No cycle on hardware ran.
