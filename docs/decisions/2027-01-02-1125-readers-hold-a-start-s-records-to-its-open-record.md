# 2027-01-02. Three readers of the measurement cell hold a start's records to the open record of that start, and the first owner of a planned handoff takes an ask only behind its published open record

This file replaces in part two entries of [Decisions](../DECISIONS.md) and two
files of this directory. Where this file and one of them differ, this file
holds. Paths are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`.

- The entry of 2026-12-27 that opens "A record that only an entered owner
  writes joins every reader of such records in the change that adds it" says:
  "`stop` holds no endings record to an open record of its start, as it holds a
  ready record."
- The entry of 2026-12-30 that opens "The lookup of the start that a gated
  start stands behind counts seven kinds of record beside the open records"
  says of the loop of `stop_exit_with`: "The endings record stays out of that
  loop, as the entry of 2026-12-27 above on a record that only an entered owner
  writes states."
- The file of 2026-12-31 that opens "The lookup of the start that a gated
  start stands behind counts the ready record" counts the lookup's kinds by a
  number.
- The file of 2027-01-02 that opens "The two records that the first owner of
  a planned handoff writes join the list of an owner's records" leaves open
  whether the lookup counts those two.

What replaces the two quoted sentences: `stop` holds an endings record to the
open record of its start, as it holds a ready record, a hold record and the
recording disk's five, and it holds the two records of a planned handoff so.
The section on `stop` below gives the reason.

The rule of the changes: a start whose open record is gone is never answered
for by an older start or by none, where a record stands that only a start with
an open record could have left.

**The lookup counts the two records of a planned handoff.** `earlier` of
`gated/instants.rs` takes its kinds from `witnesses`, which lists
`handoff` and `handoff-fault` behind the recording disk's kinds and ahead of
the ready record. An entry of either kind with no open record of its start
refuses the lookup by its name, `cell-handoff.<n> stands with no open record
of its start`, by the rule that it holds the other kinds of the list to: for
the latest start below the asked one that holds a counted entry and no open
record, where that start is later than the start the lookup would answer, or
where it would answer none. The ready record stays the last of the list, so
of two entries at one start the ready entry is named only where no other
stands, and of the handoff's two the owner's own record is named.

Reason: neither record stands ahead of the publication of its start's
accepted open record. The first owner of a planned handoff publishes
`cell-handoff.<ordinal>` only for an ask that names its own start and session
(`look` and `sealed` of `gated/handoff/tenure.rs`), and it takes an ask only
behind its published open record, as the next section states. The command
`handoff` writes its ask behind its read of the last start's open record,
which has to read accepted, and of the ready record behind it (`asked` of
`gated/handoff/commands.rs`, through `last_open_line` of `cell/commands.rs`);
it publishes the record a second time only over the owner's own. The hook of
that owner's lane publishes `cell-handoff-fault.<ordinal>` only for a fault
that the owner handed it behind its handoff record (`transferred` of
`gated/handoff/faults.rs`). So a listed entry of either kind had its open
record published ahead of that listing, the order of the lookup's listings
holds for both, and a directory that lost no record is refused nowhere. With
the open record of such a start gone and one of the two standing, the lookup
answered an older start or none, and the stream check passed a `start` that
was given a stream behind a start that was armed with none. The check of a
takeover's form does not refuse there: `same` of `gated/takeover/form.rs`
reads the starts that left a tenure record, and a start of no form agrees
with a cycle of no form.

**The first owner of a planned handoff takes an ask only once it read the
publication of its open record as made.** The serving turn of `gated/owner.rs`
shows the handoff the session of the accepted open only behind the answer of
the open record's writer, and `look` of `gated/handoff/tenure.rs` takes no ask
without a session. Ahead of this change the turn showed the session from the
moment the open was accepted in memory, ahead of the send to the open record's
writer. An ask that names the start and that session can stand ahead of the
open record only where another writer than the command `handoff` left it; the
owner then answered it, with its handoff record, while the open record's
writer still ran: the record stood ahead of the open record, and where that
writer failed it stood with none that reads accepted, on a directory that
lost no record. The lookup and `stop` read a handoff
record as what a published open record left, so the owner now keeps that
order for every ask. An ask of the command is taken as before and waits no
longer: the command writes it behind its read of the start's ready record
(`last_open_line` of `cell/commands.rs`), and the owner starts that record's
writer on the turn that reads the open record's publication as made, the turn
behind which its session is shown. An ask that stands ahead of the open
record is answered behind it; where its end passed meanwhile, with the
refusal that stands for an ended ask. One ask is answered no more: an ask
that stands ahead of the open record of an owner whose open record never
publishes, which no command writes. Cost: one read of the writer's state at each
serving turn of an owner whose handoff is armed, and no listing.

**`stop` holds an endings record and the two records of a planned handoff to
the open record of their start.** `stop_exit_with` of `cell/units.rs` refuses
an entry `cell-endings.<n>`, `cell-handoff.<n>` or `cell-handoff-fault.<n>`
that stands with no open record of its start, as it refuses a ready record, a
hold record and the recording disk's five. The loop names these ten kinds and
takes no list of an entered owner's records: an owner can leave its tenure,
took, instant, loaded, successor, gated, status, end, returned and cut-went
records ahead of its accepted open or behind a refused one, and a loop that
held one of them to an open record would refuse the stop of a start that lost
nothing.

The refusal of each kind of that loop says what is lost and what is left. It
names the entry, the start whose open record is gone and what the entry is
left of, as in `cell-handoff.1 stands with no open record of its start: the
open record of start 1 is gone, and the entry is left of a planned handoff
that its first owner stated`. It asks no act of its reader. The gated `kill`
reads the scan as a cut of its stop: it signals the unit and releases the
device as before, prints the same lines, tells the refusal's line and exits
1, where it told nothing and exited 0. The `kill` of the binding's gated
kind hands that 1 on as its own exit where none of its exits 2, 3 and 4
stands ahead of it. No later command of a cycle reads the exit: a gated
`start` is refused on that directory by the lookup, and `fill`, `reuse` and
`check` refuse a last start that left no open record. The guide's two
sentences on the exits of `kill` say so.

Why the endings record now counts: a gated owner creates its endings record at
the first fill or invalidation that it ends, and it takes a request only
behind its channel's bind, which stands behind the read of its accepted open
record's publication as made (`listen` of `gated/owner.rs`). An owner whose
accepted open does not publish leaves the refused spare and serves nothing,
and no command writes an endings record. So an endings record with no open
record is what a lost open left, which is the reason the two entries quoted
above give for the ready and the hold record, and so is either record of a
planned handoff, by the two sections above. The entries gave no reason for
leaving the endings record out, and the doc of the case that pinned the
answer 0 said that a loop which took the kind would refuse the stop of a
start that was killed ahead of its open record, which is false for this
kind. Ahead of this change `stop` answered 0 there beside a
failed end record, the answer of a cycle in which no start opened: an owner
that served and then failed leaves such an end record, and so does the first
owner of a planned handoff whose transfer took a scripted fault. Those states
now end in a refusal.

**The successor's judgment holds an open record to the start that its name
states.** `followed` and `recorded_as` of `gated/successor.rs` read
`cell-open.<n>` through one function, `opened`, which refuses a record that
states another ordinal than its name with `the open record states another
start than its name`. The judgment then exits 1. Reason: the two reads took
the record's run, cycle, open and session and dropped its ordinal, so the open
record of another start at the name passed wherever its other members agreed.
An owner writes no such record, and the session comparison refuses an accepted
open of another tenure, so the read changes no answer on a directory that an
owner wrote.

**What this does not give.**

- Where the open record and every counted record of a start are gone, an
  older start or none answers the lookup, and `stop` reads the history as it
  stands, as before.
- A refused open record that stands beside a record of a kind written only
  behind an accepted open is passed over by the lookup, by the search for a
  clean stop and by the check of a return, as before. An owner leaves no such
  pair, and the repair is a change of its own.
- The owner does not hold its stream to the start below its own ordinal ahead
  of its custody; the launch alone does.
- The tenure, took, instant, loaded, successor, gated, status, end, returned
  and cut-went records stay out of the lookup and out of the loop of `stop`:
  an owner can leave each ahead of its accepted open or behind a refused one.
- A handoff record that another writer than the owner and the command
  `handoff` lays is read as the owner's.

Cost: a lookup lists the state directory twice more. The lookups of a launch
and of an owner's entry run ahead of the judged owner's open, and `stop` lists
the endings records and the two kinds of handoff record once more each; no
listing was added to a serving turn.

The cases: `COUNTED` of `gated/instants_tests.rs` gains the two kinds, so the
cases that hold each counted kind hold them, and
`a_start_is_refused_ahead_of_its_launch_where_an_entry_of_a_planned_handoff_stands_with_no_open_record_of_its_start`
of `gated/commands_tests.rs` holds a `start` to the refusal under each of its
four words, a stream among them, with the entry as the one record that its
start left beside its start record.
`an_ask_that_stands_ahead_of_the_open_record_is_answered_only_behind_that_record`
of `gated/handoff/pair_tests.rs` lays an ask of the start's session ahead of
the owner's first turn and holds the owner's record of it to stand behind the
open record.
`stop_refuses_a_record_written_behind_an_open_that_its_start_does_not_hold` of
`cell/units_tests.rs` holds the endings kind, the two kinds of a planned
handoff and a row beside a failed end record, each with the refusal's whole
sentence;
`stop_refuses_each_record_of_a_planned_handoff_that_stands_beside_a_failed_end_with_no_open_record`
holds each of the two by itself beside a failed end record, where no clean end
refuses in its place; and
`kill_exits_1_and_tells_the_scan_s_refusal_where_a_record_of_a_planned_handoff_stands_with_no_open_record`
of `gated/crash_tests.rs` holds the `kill`. Two cases of
`gated/successor_tests.rs` hold the judgment to exit 1 over an open record
that states start 3 at the name of the takeover's start and of the judged
start. No cycle on hardware ran.
