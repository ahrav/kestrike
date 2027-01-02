# 2026-12-31. The cases of `measure-raw`'s disk words give the command the seconds it asked of fio, and a limit that must pass at an event is doubled until the event comes inside it

Three things change in the cases of
`crates/kestrike-tools/src/tools/measure_raw/disk/command_tests.rs` and
its file for the road through SPDK. No line of the tool changes.

- **The fixture's clock.** The command asks its host how long a run of
  fio took and judges fio's output by that time. The fixture's clock now
  answers with the seconds the command asked of fio, warm seconds among
  them and one at the least, or with a fixed 20 s or 60 s where a case
  sets one, or, in the one case of the kernel road where sizes pass 64
  bits together, with a fixed `1 << 40` ms whatever is asked. The
  seconds it returns read the host's clock for none of
  them. One case hands four clocks of the kernel road's fixture an
  instant that lies 120 s back and holds each answer to the stated
  seconds: the cell's own clock, the fixed 20 s, the clock of a timed
  cell, and the clock of the two cases below. The fixed time that one
  case of that road sets where sizes pass 64 bits together is not
  among the four. Those two cases, of the
  kernel road, install a clock that returns the same seconds and also
  notes the host's instant at which it is asked. The eight cases of a
  point that is taken on the road through SPDK install, through their
  helper, a clock of their own, which returns the same seconds and
  notes the instant it is handed and the instant at which it is asked;
  the case of the 120 s does not ask that clock. Each note is a witness
  of its case and no time the command sees. This is not the run time that the stand-in states
  in its output, and it moves neither the command's limit nor the end
  of the overwrites: both read the host's clock in the tool.
- **A limit that has to pass at an event.** Four cases need a limit to
  pass behind an event: fio has started, the point has finished, the
  overwrites have settled, a bind has begun. Five more, of the road
  through SPDK, send fio's stand-in a signal at a limit or at a run's
  own bound. Each runs again behind an attempt that missed its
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

A retry of the cases below discards an attempt only on evidence that
the attempt did not observe its event, and where the attempt wrote a
record it reads that record before the
discard. The room that grows from attempt to attempt is the room of the
thing the case waits for. A thread of the case that looks for a mark
beside the command ends its look with the command, whether that returns
or panics, and looks once more behind the command's end, so a mark
that was made ahead of that end is found; one case holds a panic ahead
of the mark to its case's
failure, in a process of the test program of its own with a bound.
What each case holds, by hit and by miss:

- **The limit's case.** Every attempt: the thread has no child left,
  running or ended and not reaped, and a fio that a look pinned is
  gone: it
  has ended and its parent, the test program or another process, has
  reaped it. A miss, no descriptor on fio's process held
  ahead of the limit's end: the command ran as long as its limit by its
  own thread's reading, the refusal is the limit's sentence whole,
  alone or with the words for a child it killed, and the record ends 1
  with it and holds no rung. A hit: the exact sentence, and the
  command's return inside its seconds.
- **The finished case.** A miss, no note of the clock ahead of the
  limit's end: the hold of the limit's miss on the time, the refusal
  and the record, and one start with its rung where the command read
  the point's fio to its end, no rung where it did not. A hit: the
  limit's sentence alone, one start, exit 1, one rung and its rate.
- **The settled case.** A miss, fewer than eight starts: the refusal
  is one of the overwrites' two sentences whole, with the attempt's
  bound; the time from the second pass to the return reached that
  bound; the record ends 1 with the refusal and no rung; its third
  step is the overwrites, unsettled, over the bound or more by the
  step's own seconds. A hit is a command that succeeds: it waits for no
  limit, and its record holds the overwrites' step as settled and one
  rung, behind eight starts. The record's exit is not read on a hit.
- **The bind's case.** Every attempt: the binder's order holds no
  second bind. A miss, no bind's line ahead of the limit's end: the
  hold of the limit's miss on the time, the refusal and the record. A
  hit: the limit's sentence alone, one bind and its release, and a
  record that ends 1 with that sentence.
- **The four cases of a signal at the limit.** A miss is an attempt
  whose stand-in of fio left no mark at all: no start, no `ready`, no
  signal. The command ran as long as its limit, and its refusal is one
  of three, whole: the limit's sentence alone or with a
  `fio --version` it killed, where each bind was released and the
  drive is the kernel's; or the limit's sentence with a fio that
  SIGINT ended ahead of its first command, where the drive stays bound
  with no release. The record ends 1 with the refusal and holds no
  rung. A hit is an attempt whose stand-in came to its mark, however
  late, or, for the fio that overstays, an attempt whose refusal opens
  with the overstay's words. What a hit is held to differs by case. The
  limit that ends fio by one SIGINT and the fio that overstays: the
  exact sentence, the one SIGINT in the stand-in's own record, a return
  no sooner than the limit, the drive's state, and for the overstay the
  one bind with no release. The fio whose exit does not show the drive
  stopped: the exact sentence with the words of its standard error,
  the bind and fio's line alone in the binder's order, the drive bound,
  no rung and those words in the record. The fio that a signal ends: the
  refusal opens with the whole sentence for that end, from its cause
  through the words for SIGKILL and for the drives that stay bound,
  and what stands behind that opening is not read; the bind and fio's
  line alone in the binder's order, the drive
  bound and signal 9 in the record. Neither of these two counts a
  signal or reads a time: their traps write no line to the stand-in's
  record.
- **The case of a run's own bound** runs the seats directly and writes
  no record. A miss is a run whose fio left no mark and ended by
  SIGINT, with the run's own sentence for that and the one bind. A hit
  is every run whose stand-in came to its mark: the cause, one SIGINT,
  and a call for the seats' release that gives no error. The case
  asks for the release and holds no more than that the call answered:
  the answer itself, whether a drive went back, is dropped, and no
  state of the drive is read.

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
  earliest end of that bound: 29 s, 19 s, then 9 s. The event is a
  process descriptor that a thread of the case opens on the process id
  that fio's stand-in writes, ahead of the limit's end, on the clock
  from which the command counts that limit. An id that a look read
  whole and could not open, since its process had ended and been
  reaped, is no event, and the look goes on. The descriptor names the
  process that holds the id at that
  open, whether or not it is a child of the test program. At the
  command's return the case asks two
  things through that descriptor: whether the process it names still
  stands, by a signal 0, which the kernel refuses with `ESRCH` only
  once the process
  has ended and its parent has reaped it, and whether it is a
  child that any thread of the process has yet to reap. The look goes
  on until it holds a descriptor or the command has ended, and reads
  the id once more behind the command's end where it holds none: it
  pins the process that holds the id then, and pins
  nothing where that process has been reaped. A fio that was pinned
  only there is
  asked the same ahead of any
  discard. Whether the thread has a child left is asked of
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
  stands, and the stand-in set its trap some lines into its run. A
  case that waits for a signal now gives its cell a stand-in whose
  first two commands set a count to zero, whatever the environment
  holds, and trap SIGINT to count it; the stand-in of every other case
  is as the base has it. The behavior starts its sleeper and writes
  `ready` under that counting trap, then sets its own traps, and then
  sends itself each signal that was counted. So a signal that comes at
  any line behind the first two is taken once, by the behavior's own
  trap, behind the mark, and an attempt whose stand-in came to its
  mark is held as a hit however late the mark came. No deadline of the
  case stands between the start and the mark. Each of the five runs in
  a process of the test program of its own, with SIGINT at its
  default: the command starts fio through `env`, which sets the signal
  to its default for fio, and where a bound passed inside the start
  the command's signal comes ahead of that reset. A test program that
  runs with SIGINT ignored hands that on, and the signal is lost in
  `env`; with the default the signal ends `env`, which the case reads
  as an attempt that was not observed. The test program runs with
  SIGINT ignored where a shell with no job control, as the shell of a
  script is, started it or the `cargo test` above it as a job in the
  background; with their own process the cases do not rest on how the
  test program was started. One case runs the two
  counting commands and a handoff by bash alone, with a count in its
  environment and a signal ahead of the handoff, and holds the
  behavior's record to one signal. Above 40 s the binder
  holds each bind until 40 s are left of the limit and no longer: fio's
  own bound on this road is 42 s, and the command's limit is the cause
  of a cut only where less than that is left as fio is granted its
  time. The binder waits by the kernel's uptime to an instant that the
  case reads behind the one its command counts from, so a binder that
  enters behind that instant holds nothing and the row's whole room
  above the hold is the start's.
  Each of the five arms a guard ahead of its command that ends and
  reaps, where the attempt ends or unwinds, every child that the
  case's thread has left; the kernel names those children, and no file
  that a child writes is read for it. One case holds that guard to an
  unwind.
- **A point that is taken, on the road through SPDK.** The command
  counts fio's own 42 s from ahead of fio's start, so a start that
  outlasts them cuts a run that no case asked to be cut. Eight cases
  that expect their point to be taken run it through one helper, which
  asks for a new cell and runs the point once more, and no more, only
  where the refusal is the command's sentence for that bound, whole,
  with one of its three ends of fio, the command asked the fixture's
  clock, as it came back from its wait for fio, at or behind the
  bound's end, and the line that the
  stand-in writes as it begins its
  run through SPDK was not seen ahead of that end: the look dates its
  own read of the line and not the line's writing, and the clock's
  note dates the command's question and not the return of its wait.
  Only that
  run writes the line, so a fio that the condition ran ahead of the
  point does not stand for it. The end is the instant
  that the command hands the fixture's clock for the run and 42 s, and
  the command asks that clock as it comes back from its wait. Ahead of
  the discard the run is held to what its refusal says of fio's end.
  What fio's stand-in wrote, where the command has no hand, shows how
  far the stand-in came and not which end it came to: the line of its
  run in the binder's order stands once it has begun that run, some
  lines behind its start, and the sectors read are a sum that it
  writes with each group. Without both, the line and a sum above zero,
  the refusal has to be the one that names fio's end with
  `signal: 2 (SIGINT)`; with both, each of the three refusals passes.
  A mark that is missing does not show that the process never started.
  What else is expected follows the refusal itself. Under the refusal
  of `signal: 2 (SIGINT)`: `bound` in
  each row of the record's drives, 2 in the record's
  `spdk.fio_killed_by`, no
  release in the binder's order, and as many state directories, each
  with its mappings, as the record has rows. Under each of the other
  two: `kernel` in
  each row, null in `spdk.fio_killed_by`, as many releases at the end of
  the binder's order as the record has rows,
  and no state directory. In all three the record ends 1 with the refusal
  and holds no rung. Two of the eight forbid marks in their cell, the
  mark of another executable than the one that was checked and the
  marks of a plugin that a binder saw and of a drive that a bind or a
  release inherited; the helper looks for
  them in the cell of a run that it is about to discard as well. A
  run whose line the look saw ahead of the bound's end, a run whose
  command asked the clock ahead of that end, any other refusal and
  a second cut fail the case with what each attempt showed. The case
  of a file-size limit runs its point in the cell of its refusal, on
  the drive that the refusal left; the helper's new cell is only for a
  run whose refusal the helper discards, by that sentence and those
  two instants. The helper
  covers those cases and leaves the tool's bound to the open issue on
  the disk words' bounds that count a start.

**What the attempts of one case go through.** `bounded` adds up the
bounds that missed on the case's thread, over every row of the case,
and starts a bound only where that sum and the bound about to be tried
stay within 150 s: 10 s, 20 s, 40 s and 80 s where each misses in one
row. Two cases pin that schedule with a closure that
misses by script and waits for nothing: three misses and a hit, and a
miss on every bound, which has to fail; each is one row, so neither
shows the sum carried from one row to the next. The reason for the sum
is the guard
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
- **The base's other cases under `bounded` on that road** differ in
  what they read of an attempt that missed. Four return from the miss
  on its condition alone, with no more of the attempt read than that it
  was refused:
  `a_binder_s_refusal_is_told_from_a_binder_that_gives_no_answer`,
  `a_drive_that_stays_in_use_is_asked_for_no_longer_than_the_command_s_limit`,
  `a_limit_that_passes_in_the_last_release_fails_the_command_and_keeps_its_rung`
  and `a_drive_whose_binder_may_still_run_gets_no_read_of_its_queues`.
  `a_bind_or_a_release_whose_end_is_not_seen_is_followed_by_no_other`
  holds every attempt, a miss among them, ahead of its return: the
  drive's `unknown`, the process of the bind that runs, the answer's
  time, the one state directory and a prefix of the binder's order.
- **Cases of that road that no helper covers.** A case that expects a
  refusal which fio's own run gives, and two whose point the helper
  does not run
  (`each_size_of_a_paced_point_polls_on_processors_of_its_own` and
  `fio_loads_the_plugin_that_was_digested_wherever_its_path_leads_meanwhile`),
  can still be cut by fio's own 42 s inside a start.

What the cases do not show, and the open issue on these bounds holds:

- **No case shows that a signal waited for its deadline.** Where a hit
  counts the one SIGINT, the stand-in's record holds the signal and not
  its time. The
  limit that ends fio by one SIGINT and the fio that overstays hold the
  command's return to no sooner than its limit, so there a command that
  signals a second early passes on a prompt host only where it still
  returns at or behind its limit. The other three cases of a signal
  read no time on a hit, and such a command passes them.
- **A point that finished can read as one that did not.** The finished
  case takes the clock's note for its witness, and a return between
  the point's capture and the clock's call leaves no note and no rung,
  which is what a miss expects.
- **The record of a hit and of a cut.** The limit's case reads the
  record's exit and its empty rungs on a miss alone. The settled
  case's miss takes any count of runs but five with the cut's
  sentence, and holds the step's seconds at their printed precision.
- **The binder's wait of the bind's case reads the kernel's uptime,**
  another clock than the command's and one that counts a suspend.
- **One sibling of the start instant,**
  `a_start_is_read_at_the_spawn_and_one_behind_the_limit_reaches_no_drive`,
  reads its instant of 601 s ahead of the command's start of 600 s, so
  a wait of more than a second between the two lets the instant inside
  the limit. It stands as the base holds it.
- **The sum of `bounded` over two rows** is held by no scripted case.

The first group waits for a start that does not fork the executable,
which is a change to how the tool starts a child. The others do not go
with it: a thread of a loaded host can still be late there.
