# 2027-01-01. A gated start that holds at its open exits 0 behind `HELD`, the gated `fill` prints `INSTANT`, and `INSTANT` is printed by the rules that the cycle's check and its next start admit the cycle by

Paths here stand under `crates/kestrike/src/storage/device/spdk/hardware_tests/`.

A cell reads two lines of the exercise `power-interruption`: the `HELD` of
a gated `start` whose owner holds at a state of its open, and the `INSTANT`
of the gated `fill`. Behind `INSTANT`, and behind that line alone, the cell
interrupts the host. Both lines are written by `gated/instant.rs`, by one
function, `lined_behind`, and only behind its last look.

**`HELD` is the start's own line of progress.** A gated `start` whose unit
is handed `activation-write` or `root-slot-write` beside no `cell-writes` is
a held start (`held_at`). Its owner holds ahead of its open record, so the
cell's wait for that record would run to its limit. The held start prints
`HELD <state>` and exits 0 with its unit left at the hold, no device handed
back and no open record. The line says that the start's wait ended at the
hold. It gives no leave to interrupt: a cell starts the `fill` behind the
start's exit with 0, and interrupts behind `INSTANT` alone. The cell's usage
text says that `start` exits 1 for a unit that ended with no open record;
that line stands for a unit that ended, and a held unit has not ended.

**The held launch restates the cell's steps, and is chosen behind the road
both disk kinds share.** The cell's launch hands its steps ahead of the
unit's submit to no caller, and no file of `cell/` changes under a sealed
workload, so `held_launched` states those steps again and submits the unit
through the cell's own `submitted`. The case
`the_held_launch_states_the_cell_s_steps_ahead_of_the_unit_s_submit` of
`gated/instant_tests.rs` holds the two texts equal. The network-disk and the
local-disk start keep the one `start_with` of `gated/commands.rs`. The
choice of the held launch stands in the launch closure of `hosted_over`,
which every gated start passes (`dispatched` of `gated/instant.rs`): a held
start goes to `held_launched`, and every other start to the launch it was
handed.

**One exercise.** A state of the write path arms the exercise of a held
write and no other. A `start` whose word names such a state exits 2 ahead
of its launch beside a form of a takeover (`one_exercise` of
`gated/commands.rs`) and beside a point (`arms`). The `fill` under a state
exits 2 ahead of any record and of any act over a cycle that the gated
check refuses: one with a start that was given a form, and one that holds a
record of a crash exercise, a start's `cell-armed` among them.

**One rule for the line.** `lined_behind` holds no rule of its own on a
record. It asks the records of the state directory the fill holds what the
cycle's check and its next start will ask of them, by the functions in the
third column, through `credited` and `filled` of `gated/point.rs`.

| record | the check and the next start read it by | the line calls |
|---|---|---|
| a takeover's form records, up to the last start | `takeover::judges(base, last, None)` in `Witness::unarmed` of `gated/check.rs` | the same, through `unarmed_cycle` of `gated/check.rs`, the reading part of `Witness::unarmed`, which that method now calls |
| the crash exercise's records (`armed`, `instant`, `reuse`, `ask`) | `crashless` in `Held::admitted` and `Witness::unarmed` | the same, in `unarmed_cycle` |
| the start history | `last_start`, `none_above` (`last_open_line` of the cell, which the check and the cell's fill run) | `last_start`, `none_above` |
| `cell-start.<last>` | `started` (`last_open_line`; `written` of `gated/commands.rs`) and, by digest, `Header::created` (`reading::record`) | `started`; `reading::record` |
| `cell-tenure.<last>` | `written` (`arms` of the next start; `read` of `gated/check.rs`) | `written(Armed::Later(state, writer), base)` |
| `cell-writes` | `reading::record`, then the header's state, not pointed, `written` (`read` of `gated/check.rs`) | `replayed` of `gated/check.rs`, that part of `read`, which `read` now calls |
| `cell-trip`, `cell-trip-pending` | `reading::tripped` (`Report::verdict`; the next start's reading) | `reading::tripped` over that replay: the record's last line is the held write, and a landed hold's digests are the write's |
| `cell-pattern` | `patterned` of the cell (`checked`, `filled_by`) | `patterned(exercise, workload)`, which answers that the fill's own text stands |
| `ledger` | `ledger::streamed` under `Book::open` | `ledger::streamed` over a read-only descriptor with no lock, which drops a tail cut short behind a good header |
| `cell-open.<last>`, `cell-ready.<last>`, `cell-gated.<last>` at a state of a fill | `last_open_line` | `last_open`, in each look of a fill of a state of a fill |

Not asked by the line, each with its reason:

- `cell-reading` and `cell-check.<n>`: they exist only behind the cut.
- The peer's and the boundary's records: the cell's fill refuses them at
  its entry, ahead of its acts, and an exercise of a state takes neither.
- The mappings, identity and authority records: the owner's own admission
  held them when its tenure began, and the live unit the line asks for is
  that owner.
- The clock mark and the capture records: the check reads them against the
  second start's open record, which stands only behind the cut.
- `cell-gated.<last>` at a state of the open: the check reads it through an
  open record. The fill reads its `seed` and `keys` (next paragraph).

**What stands beside the records.** Each is taken in `lined_behind` behind
the records, in this order, and is no rule on a record.

- A live owner, for a fill's line: the service manager lists the unit of
  the line's start as `active` under its own name, in a row of the unit
  listing, and the cell's read of the unit's environment holds it for this
  start. A held start's wait asks the same of its own unit, by the cell's
  `shows` with its state directory, its ordinal and its launch, and leaves
  out of the cell's listing that one row alone. A fill of a state of a fill
  asks `shows` with the launch that the open record states. A held start
  leaves no record of its launch, so a fill at a state of the open asks the
  cell's `launched_over` with the device and inode of the directory it
  holds.
- The state directory is synced. The owner takes `cell-trip-pending` away
  and syncs the directory only then, so a line ahead of that sync could
  stand over a mark that a power loss returns.
- The clock, read behind the sync, gives a reading, and that reading
  stands inside the end of the fill's wait, once that wait began.
- The fill's word is open. A failed act that the hold does not explain
  closes it under the lock that a line in flight holds, so that failure
  stands ahead of the line, which is then not written, or behind a line
  that is whole.

**A fill at a held open lays the cycle's pattern record.** It sends no act,
since no owner opened. It takes the end of its wait at its entry, then the
steps of the cell's `fill` that read no open record, holds its seed and its
key count to `cell-gated.<last>` of the held start, and lays `cell-pattern`
under the lifecycle lock and the reserve of the cell's `fill`, which it
keeps to its line. The cycle's second start opens cold, and the cell's
`check` refuses an open that it accepts beside no pattern record, with exit
2 and no `RESULT`. No rule of the check changes. A second fill over the
record exits 2.

**The fill's wait has one end.** A fill of a state of a fill waits one
limit behind the end of its acts. Behind the last acknowledgment it waits
to that end for the line. Behind a call that ended with no reply or at its
limit, as `unanswered` of `gated/crash.rs` reads the cell's channel's
words, which is the one failure of an act that a hold explains, it looks
once more, at once, with its word open, and ends with that look. An act
that the owner refused, a reply under another session and an acknowledged
act whose row the ledger did not take fail the fill. A fill that prints no
line says that no confirmed record was seen.

**The fill's line goes through the writer of the cell's fill.** `Lined` of
`cell/holds.rs` waits at most the exercise's limit for standard output to
take a write. A standard output that takes no byte fails the fill and does
not hold it under the ledger's lock.

**A start refuses a state of a fill that its workload cannot reach.**
`reached` of `gated/commands.rs` stands ahead of the bind, in both starts
of a cycle. Under `segment-write` and `segment-landed` every class of the
workload gives a record, header included, longer than the shape's buffer;
under `header-write` and `header-landed` the record of one fill of the
pattern is. The rule decides on what the start's sizing forms for the
owner, from bytes of the digest of the start's first read: `formed`
states the head of `carried` again, up to the tenure's shape, since cases
hold the text of `carried` as it stands, and a case holds the two texts
equal. The start exits 2.

Reason: `INSTANT` is the cell's only sign that the state is reached, and an
interruption behind a line whose cycle the check or the next start then
refuses spends the cycle and tells nothing of the device. Rules of the
line's own, beside theirs, let such a line through.

Limits. No run on a cell stands behind this entry. A look is a look:
nothing read ahead of an interruption promises that the next start, the
disk or the network will answer. At a state of the open a unit of the same
name over the same directory from another launch is not told apart by the
fill's look; the start record's digest, which the writes record states,
binds the records, and not the unit. No record of a held start states its
workload's digest, so a fill at a state of the open holds its workload to
nothing of that start: the pattern record states the workload the fill
took, the check holds the second start's ready record to it, and a cycle of
two workloads gives no pass and costs one interruption. The write of a
line polls and then writes, as the cell's writer of every command does,
and can wait behind that poll only where another process takes the room of
the same pipe between the two. The start's rule on a workload reads the
record's length as the sizing's storage lays it out and the shape's
buffer; it does not read what a volume that joins its writes makes of two
records. For that rule the workload is opened once more, under the digest
of the first read: what `carried` forms cannot leave it, since cases hold
its text and its answer. The crash exercise's
relay of a point's trip record (`watched` of `gated/crash.rs`) reads `held`
of `gated/point.rs` and is not held to these rules by this entry. The held
launch's restated steps run in no case; a case holds their text. The three
registry rows of `gated::commands::fill` stand in the class
`cell-privileged` with no profile.
