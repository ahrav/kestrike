# 2026-12-31. The cases of `measure-raw`'s disk words give the command the seconds it asked of fio, and a limit that must pass at an event is doubled until the event comes inside it

Three things change in the cases of
`crates/kestrike-tools/src/tools/measure_raw/disk/command_tests.rs` and
its file for the road through SPDK. No line of the tool changes.

- **The fixture's clock.** The command asks its host how long a run of
  fio took and judges fio's output by that time. The fixture's clock now
  answers with the seconds the command asked of fio, warm seconds among
  them and one at the least, or with a fixed 20 s or 60 s where a case
  sets one. It reads the host's clock for none of them. One case hands
  each of these clocks an instant that lies 120 s back and holds the
  answer to the stated seconds. This is not the run time that the
  stand-in states in its output, and it moves neither the command's
  limit nor the end of the overwrites: both read the host's clock in
  the tool.
- **A limit that has to pass at an event.** Four cases need a limit to
  pass behind an event: fio has started, the point has finished, the
  overwrites have settled, a bind has begun. Each runs again behind an
  attempt that missed its event, through the one helper `bounded`, which
  hands it a bound of 10 s and doubles the bound behind each miss. What
  each case does with the bound, and what shows it the event, stands
  under "The four cases" below.
- **The start instant.** The case that waits for a start instant reads
  a clock that only the command's own pause moves. It holds the clock
  and the recorded start of fio to the instant itself, and holds a
  later point, whose instant lies in the past, to no pause at all. The
  case moves that clock by a second between its first command and its
  second, so that the later points find their instant in the past.

Reason: the command starts each child behind a `pre_exec` hook, so the
library's test executable forks itself for every start, and in a whole
run of that executable a start can take longer than the seconds the
cases gave it. The fixture's clock counted that time as time fio ran,
and the bar on threads that ran together turned the run down; a limit
or the overwrites' time passed inside the starts, ahead of the event the
case was written for. The tool's bars stay as they are. A raised bound
would still count the start, so no bound that an event has to come
inside is raised: it follows the event.

## The four cases

An attempt is run again only where it shows that its event was not
observed, and everything else that the case holds of the tool is held
on every attempt, the missed ones among them.

- **The limit that ends fio.** Every attempt is the default point, whose
  own bound is 42 s, under a limit of the helper's bound and 1 s: 11 s,
  21 s, 41 s, 81 s. `--start-at-us` holds the point's load back to 11 s
  ahead of the limit's end, so the own bound ends 31 s behind the limit
  on every attempt, past the 29 s in which the command may return. A
  longer limit gives the starts ahead of the load more room and the
  load itself none. The event is the process id that fio's stand-in
  writes, found whole by a thread of the case ahead of the limit's end,
  on the clock from which the command counts that limit. On every
  attempt the kernel's list of the children of the case's thread is
  empty at the command's return, which a kernel built without
  `CONFIG_PROC_CHILDREN` cannot show: the case fails there.
- **The point that finished.** The limit is the helper's bound and 5 s,
  above the 12 s that the fixture's clock gives the point's fio. The
  check that the command runs behind the point reads the clock as it is
  asked: ahead of the limit's end the point finished ahead of its
  limit, and the check waits for that end; at or behind it the attempt
  is a miss.
- **The point behind settled overwrites.** The overwrites' time is the
  helper's bound and 70 s at the most, under the 75 s of one more run,
  so that a settled window has to be taken where no further run would
  fit, as under the 30 s the case had. The first attempt gives the
  overwrites 10 s where the case had 30 s. At 10 s and 20 s the point
  is the default point, whose fio sleeps 31 s; above them the point
  states its seconds and its fio sleeps 19 s more. Either ends 11 s
  ahead of the point's own bound, counted from the stand-in's own
  start: the time between the command's start of that fio and the
  stand-in's first line comes off those 11 s. The event is the
  stand-in's eighth start. A miss is taken only where the time from the
  second pass's end to the command's return reached the overwrites'
  bound and the refusal is one of the overwrites' two sentences, whole
  and with that bound.
- **The bind at the limit, on the road through SPDK.** The limit is the
  helper's bound. The event is the first bind's line in the binder's
  order, found by a thread of the case ahead of the limit's end, on the
  clock from which the command counts that limit. No attempt holds a
  second bind.

A missed attempt of the first, second and fourth case is held to the
limit's own sentence, whole, alone or with the words for a child that
the command killed there, to a command that ran as long as its limit,
and to a record that holds that sentence. A refusal with a second
cause behind the limit's fails the case. A file that a stand-in writes
at an event counts as absent only where it is absent: any other
failure of its read fails the case.

**What the attempts of one case go through.** `bounded` adds up the
bounds that missed on the case's thread and starts the next bound only
where that sum and the bound stay within 150 s: 10 s, 20 s, 40 s and
80 s where each misses. The reason is the guard
`the_cases_of_measure_raw_leave_the_standard_error_of_their_process_empty`:
it runs every case of the module once more in one child, which it stops
at 300 s, and a case whose attempts took longer in sum would fail the
guard where it passed alone. An attempt lasts about its bound where its
starts are prompt, as they are in that small child, and the attempts of
a case then end inside the child's time. The sum is of bounds and of no
clock. The same cases run in the large process of a whole run, under no
guard, and a missed attempt there lasts longer than its bound by the
starts it waited for: a sum of measured time would end a case there
that no guard holds, and a slow start takes none of the bounds that are
left.

Two limits are raised, and neither is one that its case holds: six cases
whose sweep runs dozens of starts, or well over a hundred, take a limit
of an hour where they took ten minutes (`SWEEP_LIMIT_S`), and the point
behind the settled overwrites takes the same hour. An hour is room and
no proof: it still counts each start, and inside the guard's child a
sweep has what is left of the child's 300 s, whatever its own limit.

What still reads the host's clock, and stays as it is:

- **Bounds that count a start.** On the road through SPDK the tool
  counts the own bound of a run of fio, 42 s for a default point, from
  ahead of that run's start, so a start longer than that bound cuts the
  run of any case on that road; where the signal then ends a fio that
  had just started, the stop is unproven and the drive stays bound.
  That bound is fio's and no bound on the binder's answer, which the
  cases that wait for one set by itself.
  `a_sustained_sweep_overwrites_ahead_of_each_load_until_the_drive_settles`
  holds two starts inside the 20 s of its third run's overwrites, with
  the step held to under 26 s, and three starts inside the 60 s of its
  fourth run's. The cases of the road through SPDK that take `bounded`
  run a default point, and that road takes no `--seconds` and no
  `--start-at-us`.
- **Bounds that count no start of their own.** The tool gives
  `fio --version` 10 s from behind its start, which the stand-in's own
  run has to fit. `a_drive_that_another_program_locks_ends_the_wait_at_the_command_s_limit`
  and the case of the limit that ends fio hold the command's return to
  29 s behind its limit, which hold the reaping of fio and the writing
  of the record.
- **The event of the last release.** The case of a limit that passes in
  the last release, on the road through SPDK, still orders its mark
  against the limit by the file's time on the host's wall clock.

The first group waits for a start that does not fork the executable,
which is a change to how the tool starts a child. The second group does
not go with it: a thread of a loaded host can still be late there.
