# 2027-01-01. A gated start that holds at its open exits 0 behind `HELD`, the gated `fill` prints `INSTANT`, and each line stands only where the cycle behind it can still be judged

Paths here stand under `crates/kestrike/src/storage/device/spdk/hardware_tests/`.

A cell acts on two lines of the exercise `power-interruption`: the `HELD` of
a gated `start` whose owner holds at a state of its open, and the `INSTANT`
of the gated `fill`. Behind `INSTANT` the cell interrupts the host. Both
lines are written by `gated/instant.rs`, by one function, `lined_behind`,
and only behind its last look.

**A held start exits 0 with no open record.** A gated `start` whose unit is
handed `activation-write` or `root-slot-write` beside no `cell-writes` is a
held start (`held_at`). Its owner holds ahead of its open record, so the
cell's wait for that record would run to its limit. The held start prints
`HELD <state>` and exits 0 with its unit left at the hold, no device handed
back and no open record. The cell's usage text says that `start` exits 1
for a unit that ended with no open record; that line stands for a unit that
ended, and a held unit has not ended. `HELD` is said of a live unit alone:
the start takes each listing of the units behind a read of its records, and
prints the line only where a listing names its own unit behind the trip
record. An owner that published its trip record and ended is a unit that
ended with no open record, and its start is unwound as every failed start.

**The held launch restates the cell's steps.** The cell's launch hands its
steps ahead of the unit's submit to no caller, and no file of `cell/`
changes under a sealed workload, so `held_launched` states those steps
again and submits the unit through the cell's own `submitted`. The case
`the_held_launch_states_the_cell_s_steps_ahead_of_the_unit_s_submit` of
`gated/instant_tests.rs` holds the two texts equal.

**The network-disk start's command no longer runs through `start_with`.**
In the entry of 2026-12-27 in `docs/DECISIONS.md` that opens "The gated
starts take their one reading of the ten `PASSED` variables in
`hosted_over`", this replaces, for the network-disk kind, the clause "the
`start_with` that the network-disk and the local-disk start share": the
network-disk `start_command` of `gated/commands.rs` composes `start_kinded`
over `hosted_over` itself, with the launch `instant::launched`, which is the
cell's launch for every start but a held one. `start_with` stays as it is
and is the local-disk start's alone. The rest of that entry stands: the one
reading of the ten variables is `hosted_over`'s, which both compositions
run through.

**The last look.** A line is written only where each of these holds, in
this order:

- The records stand and fit: the confirmed `cell-trip` of the line's own
  start and state, beside the `cell-writes` whose header states that tenure
  and the start's tenure record (`credited` of `gated/point.rs`). The
  cycle's next start refuses a trip record beside neither. For a fill's
  line the cycle's `cell-pattern` stands as well.
- For a fill's line, a listing of the cycle's units, taken behind those
  reads, names the unit of the fill's start. An owner that published its
  trip record and ended, between the held start's exit and the fill or
  behind a fill's last acknowledgment, holds no state; `INSTANT` is said
  of a live unit alone, as `HELD` is.
- The state directory is synced behind those reads. The owner takes
  `cell-trip-pending` away and syncs the directory only then, so a line
  ahead of that sync could stand over a mark that a power loss returns, and
  the next start would refuse the trip record beside it.
- The clock, read behind the sync, stands inside the end of the fill's
  wait. A trip record read at or behind that end prints no line, and
  neither does one read under a clock that gives no reading.
- The fill's word is open. A failed act that the hold does not explain
  closes it.

**A fill at a held open lays the cycle's pattern record.** It sends no act,
since no owner opened. It takes the steps of the cell's `fill` that read no
open record and lays `cell-pattern` under the lifecycle lock and the
reserve of the cell's `fill`, ahead of its line. The cycle's second start
opens cold, and the cell's `check` refuses an open that it accepts beside
no pattern record, with exit 2 and no `RESULT`: without the record, a cycle
held at its open could be interrupted and then not judged. No rule of the
check changes. A second fill over the record exits 2.

**A trip record hides no other failure.** A call that ended with no reply
or at its limit, as `unanswered` of `gated/crash.rs` reads the cell's
channel's words, is the one failure of an act that a hold explains. An act
that the owner refused, a reply under another session and an acknowledged
act whose row the ledger did not take fail the fill, whether or not a line
stood ahead of them.

**The fill's line goes through the writer of the cell's fill.** `Lined` of
`cell/holds.rs` waits at most the exercise's limit for standard output to
take a write. A standard output that takes no byte fails the fill and does
not hold it under the ledger's lock.

**A start refuses a state of a fill that its workload cannot reach.**
`reached` of `gated/commands.rs` stands ahead of the bind, in both starts
of a cycle. Under `segment-write` and `segment-landed` the record of the
pattern's first fill, header included, is longer than the shape's buffer;
under `header-write` and `header-landed` the record of one fill of the
pattern is. A record that fits one buffer is one write command, which
holds the header: the line of such a hold would name a later segment where
the header's write was held. The start exits 2.

Reason: the line is the cell's only sign that the state is reached, and an
interruption behind a line whose cycle cannot be judged spends the cycle
and tells nothing of the device.

Limits. No run on a cell stands behind this entry. The start's rule on a
workload reads the record's length as the sizing's storage lays it out and
the shape's buffer; it does not read what a volume that joins its writes
makes of two records. The crash exercise's relay of a point's trip record
(`watched` of `gated/crash.rs`) reads `held` of `gated/point.rs` and is not
held to the writes record and the tenure record by this entry. The held
launch's restated steps run in no case; a case holds their text. The three
registry rows of `gated::commands::fill` stand in the class
`cell-privileged` with no profile.
