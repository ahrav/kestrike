# 2026-12-31. The cases of `measure-raw`'s disk words give the command the seconds it asked of fio, and a limit that must pass at an event is doubled until the event comes inside it

Three things change in the cases of
`crates/kestrike-tools/src/tools/measure_raw/disk/command_tests.rs` and
its file for the road through SPDK. No line of the tool changes.

- **The fixture's clock.** The command asks its host how long a run of
  fio took and judges fio's output by that time. The fixture's clock now
  answers with the seconds the command asked of fio, warm seconds among
  them and one at the least, or with a fixed 20 s or 60 s where a case
  sets one. The seconds it returns read the host's clock for none of
  them. One case hands each of these clocks an instant that lies 120 s
  back and holds the answer to the stated seconds. Two cases install a
  clock that returns the same seconds and also notes the host's instant
  at which it is asked; that note is a witness of the case and no time
  the command sees. This is not the run time that the stand-in states
  in its output, and it moves neither the command's limit nor the end
  of the overwrites: both read the host's clock in the tool.
- **A limit that has to pass at an event.** Four cases need a limit to
  pass behind an event: fio has started, the point has finished, the
  overwrites have settled, a bind has begun. Five more, of the road
  through SPDK, need fio's stand-in to stand ready for a signal ahead
  of the limit. Each runs again behind an attempt that missed its
  event, through the one helper `bounded`, which hands it a bound of
  10 s and doubles the bound behind each miss. What each case does with
  the bound, and what shows it the event, stands under "The cases"
  below.
- **The start instant.** The case that waits for a start instant reads
  a clock that only the command's own pause moves. Its instant lies
  325 ms ahead, which no count of the command's looks of 50 ms adds up
  to. It holds the clock and the recorded start of fio to the instant
  itself, and holds a later point, whose instant lies in the past, to
  no pause at all and to a recorded start that is the clock as it then
  stood. The case moves that clock by a second between its first
  command and its second, so that the later points find their instant
  in the past.

Reason: the command starts each child behind a `pre_exec` hook, so the
library's test executable forks itself for every start, and in a whole
run of that executable a start can take longer than the seconds the
cases gave it. The fixture's clock counted that time as time fio ran,
and the bar on threads that ran together turned the run down; a limit
or the overwrites' time passed inside the starts, ahead of the event the
case was written for. The tool's bars stay as they are. A raised bound
would still count the start, so no bound that an event has to come
inside is raised: it follows the event.

## The rule of a retry

A retry discards an attempt only on evidence that the attempt did not
observe its event, and it reads that attempt's record before the
discard. The room that grows from attempt to attempt is the room of the
thing the case waits for.

**What a case holds on every attempt,** the discarded ones among them:

- the refusal is one of the sentences that a right tool gives where the
  event stayed out, whole: the limit's sentence, alone or with the words
  for a child that the command killed there, or one of the overwrites'
  two sentences with the attempt's bound; a second cause behind it
  fails the case;
- the command ran as long as its limit, by a reading of the clock that
  is taken on the command's own thread as it returns;
- the record ends 1 with that refusal;
- the limit's case: the thread has no child left, running or ended and
  not reaped; a point that was not seen running left no rung;
- the finished case: a point whose fio the command read to its end left
  one start and its rung, and one whose fio it did not read left none;
- the settled case: the record's third step is the overwrites,
  unsettled, over their bound or more by the step's own seconds, with
  no rung;
- the bind's case: the binder's order holds no second bind.

**What a case holds on the attempt it takes alone:** the exact sentence
of its event, the window in which the command may return, the starts,
the rung and its rate, the settled step.

## The cases

- **The limit that ends fio.** Every attempt is the default point,
  under a limit of the helper's bound and 1 s: 11 s, 21 s, 41 s, 81 s.
  The point's own bound is 42 s and counts from behind the return of
  fio's start, in the capture: the time that the start itself takes
  comes off the command's limit and not off that bound. The room that
  the start of the point's fio has ahead of the limit's end rises with
  the attempts: 11 s, 21 s, then 31 s. On the first two attempts that
  is the whole limit and the line names no start instant, so the first
  attempt is the case as the base had it. On the later two
  `--start-at-us` holds the load back to 31 s ahead of the limit's end;
  the instant and the limit count from one reading of the clock. The
  limit's end stands ahead of the own bound on every attempt, and the
  command's return is held to the seconds that end 2 s ahead of the
  earliest end of that bound: 29 s, 19 s, then 9 s. The event is the
  process id that fio's stand-in writes, found whole by a thread of the
  case ahead of the limit's end, on the clock from which the command
  counts that limit. Whether the thread has a child left is asked of
  the kernel by a wait that reaps nothing, the form that other suites
  of the tools crate hold; one case holds that wait to its three
  answers.
- **The point that finished.** The limit is the helper's bound and 5 s,
  above the 12 s that the fixture's clock gives the point's fio. The
  event is the note of the fixture's clock for the point's run, ahead
  of the limit's end: the command asks the clock as soon as it has that
  fio's output, ahead of every check of what the run left. The check of
  a drive's number that runs behind those checks waits for the limit's
  end, so that the limit passes behind the point, and is no witness.
- **The point behind settled overwrites.** The overwrites' time is the
  helper's bound and 70 s at the most, under the 75 s of one more run,
  so that a settled window has to be taken where no further run would
  fit, as under the 30 s the case had. The first attempt gives the
  overwrites 10 s where the case had 30 s. At 10 s and 20 s the point
  is the default point, whose fio sleeps 31 s; above them the point
  states its seconds and its fio sleeps 19 s more. Either ends 11 s
  ahead of the point's own bound where the stand-in comes to its sleep
  as soon as its start returns; the time it takes to that line comes
  off those 11 s. The event is the stand-in's eighth start. A miss is
  taken only where the time from the clock's note for the second pass
  to the command's return reached the overwrites' bound, which is an
  upper bound of their time, and where the record's step states that
  bound or more, which the command reads ahead of the record's writing.
- **The bind at the limit, on the road through SPDK.** The limit is the
  helper's bound. The binder of a bind waits to the attempt's own end
  and half a second more, by the kernel's uptime, whenever it was
  started, so an attempt lasts its limit and not a start of the binder
  and the limit again. The event is the first bind's line in the
  binder's order, found by a thread of the case ahead of the limit's
  end, on the clock from which the command counts that limit.
- **The signal's cases, on the road through SPDK.** Five cases send
  fio's stand-in one SIGINT at a limit or at a run's own bound and read
  what it left: the limit that ends fio by one SIGINT, the fio that
  overstays, the run's own bound, the fio whose exit does not show the
  drive stopped, and the fio that a signal ends. bash drops a SIGINT
  that comes while it waits for a foreground command and no trap
  stands, and the stand-in set its trap some lines into its run. Its
  first command now traps SIGINT and counts it, and a behavior that
  sets its own trap sends the counted signals to itself behind that
  trap and behind its mark `ready`. So no signal is lost and none is
  taken ahead of the mark. The event is the mark `ready`, found by a
  thread of the case ahead of the limit's end or of the bound's; the
  bound counts from inside the run, behind the instant the case reads.

**What the attempts of one case go through.** `bounded` adds up the
bounds that missed on the case's thread and starts the next bound only
where that sum and the bound stay within 150 s: 10 s, 20 s, 40 s and
80 s where each misses. Two cases pin that schedule with a closure that
misses by script and waits for nothing: three misses and a hit, and a
miss on every bound, which has to fail. The reason for the sum is the
guard
`the_cases_of_measure_raw_leave_the_standard_error_of_their_process_empty`:
it runs every case of the module once more in one child, which it stops
at 300 s, counted from the child's start and not from a case's. The sum
is a ceiling on the bounds that a case names and no promise that the
child ends in time. It counts no clock: the same cases run in the large
process of a whole run, under no guard, where a missed attempt lasts
longer than its bound by the starts it waited for, and a sum of
measured time would end a case there that no guard holds. It counts
neither a row of the case that hit nor the wait for a thread of cases,
which a host of few threads makes long.

Two limits are raised, and neither is one that its case holds: six cases
whose sweep runs dozens of starts, or well over a hundred, take a limit
of an hour where they took ten minutes (`SWEEP_LIMIT_S`), and the point
behind the settled overwrites takes the same hour. An hour is room and
no proof: it still counts each start, and inside the guard's child a
sweep has what is left of the child's 300 s, whatever its own limit.

What still reads the host's clock, and stays as it is:

- **Bounds that count a start.** On the road through SPDK the tool
  starts the timer of a run of fio ahead of that run's start, so the
  run's own bound, 42 s for a default point, counts the start, and a
  start longer than that bound cuts the run of any case on that road;
  where the signal then ends a fio that had just started, the stop is
  unproven and the drive stays bound. That bound is fio's and no bound
  on the binder's answer, which the cases that wait for one set by
  itself. On the kernel road the own bound of a run counts from behind
  the return of its start, and the start comes off the command's limit
  and off the overwrites' time.
  `a_sustained_sweep_overwrites_ahead_of_each_load_until_the_drive_settles`
  holds two starts inside the 20 s of its third run's overwrites, with
  the step held to under 26 s, and three starts inside the 60 s of its
  fourth run's. The cases of the road through SPDK that take `bounded`
  run a default point, and that road takes no `--seconds` and no
  `--start-at-us`.
- **Bounds that count no start of their own.** The tool gives
  `fio --version` 10 s from behind its start, which the stand-in's own
  run has to fit. `a_drive_that_another_program_locks_ends_the_wait_at_the_command_s_limit`
  holds the command's return to 29 s behind its limit, and the case of
  the limit that ends fio to 29 s, 19 s or 9 s, which hold the reaping
  of fio and the writing of the record.
- **Two marks that are read by a file's time.** On the road through
  SPDK, `a_limit_that_passes_in_the_last_release_fails_the_command_and_keeps_its_rung`
  orders its mark against the limit by the file's time on the host's
  wall clock, and `no_bind_is_asked_again_once_the_command_has_to_end`
  decides by the age of a file's time whether the command may ask
  again. A step of the wall clock moves either. Both stand as the base
  holds them.
- **The base's other cases under `bounded` on that road** still return
  from a missed attempt with no look at it.

The first group waits for a start that does not fork the executable,
which is a change to how the tool starts a child. The others do not go
with it: a thread of a loaded host can still be late there.
