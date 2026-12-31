# 2026-12-31. The cases of `measure-raw`'s disk words give the command the seconds it asked of fio, and a limit that must pass at an event is doubled until the event comes inside it

Three things change in the cases of
`crates/kestrike-tools/src/tools/measure_raw/disk/command_tests.rs` and
its file for the road through SPDK. No line of the tool changes.

- **The fixture's clock.** The command asks its host how long a run of
  fio took and judges fio's output by that time. The fixture's clock now
  answers with the seconds the command asked of fio, warm seconds among
  them and one at the least, or with a fixed 20 s or 60 s where a case
  sets one. It reads the host's clock for none of them. This is not the
  run time that the stand-in states in its output, and it moves neither
  the command's limit nor the end of the overwrites: both read the
  host's clock in the tool.
- **A limit that has to pass at an event.** Four cases need a limit to
  pass behind an event: fio has started, the point has finished, the
  overwrites have settled, a bind has begun. Each says by the stand-in's
  own files whether the event came inside the limit (the file that holds
  fio's process id, whole and written ahead of the limit's end; a mark
  that the check behind the run moves; the count of the stand-in's
  starts; the binder's order) and runs again with the limit doubled,
  through the one helper `bounded`, 10 s to 320 s. An attempt is run
  again only where the case's own clock shows that the time passed and
  the refusal is the limit's own or the overwrites' own; any other end
  fails the case at once. The first attempt of each case keeps the
  figures the case had: 11 s for the limit that ends fio, 15 s for the
  point that finished, a default point behind the overwrites.
- **The start instant.** The case that waits for a start instant reads
  a clock that only the command's own pause moves.

Reason: the command starts each child behind a `pre_exec` hook, so the
library's test executable forks itself for every start, and in a whole
run of that executable a start can take longer than the seconds the
cases gave it. The fixture's clock counted that time as time fio ran,
and the bar on threads that ran together turned the run down; a limit
or the overwrites' time passed inside the starts, ahead of the event the
case was written for. The tool's bars stay as they are. A raised bound
would still count the start, so no bound that an event has to come
inside is raised: it follows the event. The wrong forms of the tool that
were planted each failed at the first attempt; a wrong form that shows
only behind a slow start fails at the attempt whose limit that start
fits.

Two limits are raised, and neither is one that its case holds: six cases
whose sweep runs dozens of starts, or well over a hundred, take a limit
of an hour where they took ten minutes (`SWEEP_LIMIT_S`), and the point
behind the settled overwrites takes the same hour. An hour is room and
no proof: it still counts each start.

What still reads the host's clock, and stays as it is:

- **Bounds that count a start.** On the road through SPDK the tool
  counts a run's own bound from ahead of the start, so a start longer
  than that bound cuts the run of any case on that road; where the
  signal then ends a fio that had just started, the stop is unproven and
  the drive stays bound. `a_sustained_sweep_overwrites_ahead_of_each_load_until_the_drive_settles`
  holds two starts inside the 20 s of its third run's overwrites, with
  the step held to under 26 s, and three starts inside the 60 s of its
  fourth run's. The cases of the road through SPDK that take `bounded`
  run a default point, whose own bound of 42 s comes ahead of a limit
  of 80 s or more.
- **Bounds that count no start of their own.** The tool gives
  `fio --version` 10 s from behind its start, which the stand-in's own
  run has to fit. `a_drive_that_another_program_locks_ends_the_wait_at_the_command_s_limit`
  and the case of the limit that ends fio hold the command's return to
  29 s behind its limit (25 s on the later attempts of the second),
  which hold the reaping of fio and the writing of the record.

The first group waits for a start that does not fork the executable,
which is a change to how the tool starts a child. The second group does
not go with it: a thread of a loaded host can still be late there.
