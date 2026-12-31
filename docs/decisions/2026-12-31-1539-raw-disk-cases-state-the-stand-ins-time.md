# 2026-12-31. The cases of `measure-raw`'s disk words state the time their stand-in ran, and a limit that must pass at an event is doubled until the event comes inside it

The fixture of `crates/kestrike-tools/src/tools/measure_raw/disk/command_tests.rs`
gives the command the seconds that its stand-in for fio states, on both
roads, and no clock of the fixture reads the host's clock for that time.
A case whose limit has to pass behind an event (fio has started, the
point has finished, the overwrites have settled, a bind has begun) says
by the stand-in's own evidence whether the event came inside the limit,
and runs again with the limit doubled, 10 s to 320 s, through the one
helper `bounded`. The case that waits for a start instant reads a clock
that only the command's own pause moves. A sweep that runs to its end
starts fio well over a hundred times, and no case holds it to its limit,
so such a sweep takes a limit of an hour where it took ten minutes.

Reason: the command starts each child behind a `pre_exec` hook, so the
library's test executable forks itself for every start, and in a whole
run of that executable a start can take longer than the bounds of
seconds that the cases held it to. The fixture's clock counted that time
as time fio ran, and the tool's bars turned such a run down: the bar on
threads that ran together, the command's limit and the end of the
overwrites. Those bars stay as they are. A raised bound still counts the
start, so no bound is raised: a doubled bound follows the event, and a
wrong form of the tool fails at the first bound.

Three places still count the time of a start and stay as they are:

- On the road through SPDK the tool counts a run's own bound from ahead
  of the start, so a start longer than that bound cuts the run of any
  case on that road, and its drive then reads as bound.
- `a_sustained_sweep_overwrites_ahead_of_each_load_until_the_drive_settles`
  holds two starts inside the 20 s that its last overwrites may take.
- `a_drive_that_another_program_locks_ends_the_wait_at_the_command_s_limit`
  holds the command's return to 29 s behind its limit, with no start
  inside them.

They wait for a start that does not fork the executable, which is a
change to how the tool starts a child and not to its cases.
