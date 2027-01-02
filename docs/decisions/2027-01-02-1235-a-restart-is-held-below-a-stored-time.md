# 2027-01-02. A planned restart is held where its next start's clock reads below a stored time, and the owner's line names a new reason of the clock

The check ahead of a planned restart asks the load's clock verdict, as the
entries of 2026-12-26 and 2026-12-27 under "Recovery" of
[decisions](../DECISIONS.md) record. It now also refuses with the load's
reason `BackwardStep` where the latest bound of the next start's reading
lies below the volume's kept reading (READING-KEPT in
`crates/kestrike/src/storage/volume/next_start.rs`).

Reason: a warm load refuses whole where a pair that it judges came from a
reading above its own latest bound. The check read no stored time, so an
owner could drain and end ahead of a start that refused.

The kept reading is the highest one among those of the puts that the
tenure published and of the rows that its load judged or found shadowed. A
later entry shadows a row by its key, its slot or its units, as the replay
judges. While it is shadowed, such a row cannot by itself cause the refusal
for a backward step. A time that is present, also one of a discarded row,
still counts where the load asks whether any entry needs a trusted clock. A
shadowed row counts for the kept reading because a REMOVE of the later
entry can expose it at the next load. A row that a coverage page covers, or
that a REMOVE names, comes back at no later load over the same names and
does not count. The kept reading falls at no leave of an object within the
tenure, so the check can hold a restart whose load would pass, and the
tenure then serves on. No time is promised for the end of such a hold.

The line. An owner looks at the last refusal of a planned restart at most
once in 10 ms (`CHECK_US` of both owner programs). It says a line on the
held restart where such a look finds another stage or other words of the
start for the configuration file than it said last, as the entry of
2026-12-28 under "Failover rollout" records, and now also where the clock
holds the start for a reason that the last line did not name. So
a new reason that still stands when the owner looks is printed, and a
reason that came and went between two looks is not: a missing line does not
show that no such reason held the start. A refusal in which a number alone
moved, as the width of a reading, says none. `StartTold` of
`crates/kestrike/src/host/duties.rs` judges it on top of
`Duties::start_changed`, and both owner programs ask it. Reason: every
refusal by the clock stands at one stage, `load`, so an owner that first
waited for a clock that was not synchronized and then met a reading below
the kept one said the first reason alone.

Limits: no report field carries the stage, the reason or the kept reading.
A clock that goes back and forth between two reasons says a line at each
look that finds the other one. The lab owner's lines were not compiled: the
lab step of the lane `workspace` is the one setter of the cfg that builds
them.
