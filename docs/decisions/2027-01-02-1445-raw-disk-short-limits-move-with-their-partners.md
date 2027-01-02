# 2027-01-02. The raw-disk cases that a short limit turned red on a slow host state longer times, each with its partner, and no assertion says less

The cases stand in `command_tests.rs` and `command_spdk_tests.rs` under
`crates/kestrike-tools/src/tools/measure_raw/disk/`. Each runs once, as
before. No production code changed.

## The figures that moved

Each figure below is one that the code of a case or of the tool fixes. None
is a reading of a run.

<!-- figures: bound -->
**`the_command_s_limit_ends_fio_and_leaves_no_process`.** The limit is
40 s where it was 11 s, and the window in which the command has to return
is 40 s to 69 s where it was 11 s to 40 s: both moved by 29 s, so the room
behind the limit is the 29 s it was. The point states `--seconds 39`, the
longest run that ends inside the limit. A run's own bound is its seconds
and 30 more, so it stands at 69 s, the window's end, where it stood at 42 s
above a window that ended at 40 s. A tool whose limit never ends fio
therefore still returns outside the window, whatever sentence it writes.

<!-- figures: bound -->
**Four cases of the road through SPDK whose limit sends fio its one
SIGINT.** They start at 40 s, the third bound of `bounded`, through
`bounded_from`, where they started at 10 s:
`the_limit_ends_fio_by_one_sigint_and_the_drive_goes_back`,
`an_fio_that_overstays_is_left_running_on_its_bound_drive`,
`an_fio_whose_exit_does_not_show_the_drive_stopped_leaves_it_bound` and
`an_fio_that_a_signal_ends_leaves_its_drive_bound`. Each body is the body
it was, so each holds at 40 s what it held at its third attempt. `bounded`
and its seven other callers keep 10 s. The doubling to 320 s stays.

**The cell's clock.** `asked_seconds` gives a job the seconds it asked for,
and one second where it asked for none, where the clock gave the time
since `begun` if that was longer. It adds the time of the job before where
`begun` stands ahead of that job's end.

## What else changed

- `a_sigterm_of_the_command_sends_fio_one_sigint_through_the_command_s_own_handlers`
  starts itself again through `rerun` of `crates/kestrike-tools/src/restart/`,
  which holds the second start to its exit status, to the token and to
  libtest's line of one passed case. It held the first two alone. This is the
  one case that asserts more.
- Two cases are new.
  `a_job_timed_from_the_command_s_start_is_refused_for_threads_that_ran_apart`
  hands the clock the command's start in the place of each job's own and
  reads the refusal of the rule on threads that ran together. It fails a
  clock that gives the asked seconds and does not look at `begun`.
  `a_job_that_the_host_starts_slowly_takes_the_seconds_it_asked_for` lets the
  stand-in sleep ahead of its answer and takes the point. It fails a clock
  that charges the job the host's time.

## Reasons

A limit counts from the command's start, on the host's clock. Each of these
cases starts children ahead of the event it waits for, and a host under the
load of the whole test target can take longer to start them than 10 s or
11 s. The case then failed a correct tool: the limit ended the stand-in
ahead of the file that the case reads, or the one SIGINT reached a child
that still ignored it, which a test program started with SIGINT ignored
hands on until `env` resets the signal.

40 s is the longest of the doubled bounds that these cases can pass. A run's
own bound is 42 s, and where the limit stands behind it, that bound sends the
signal and the tool writes another sentence. So the bounds from 80 s on fail
a correct tool in these four cases, as they did
before. The doubling still serves a child that has the default action: a
SIGINT ahead of its start ends it, it writes no `ready`, and the case goes
on. With one passable bound left, that branch ends in a refusal of the
run's own bound and not in a pass.

The old clock read the host's time for a job, so a slow start of the stand-in
read as threads that had not run together. The new clock cannot read that.
What the old clock also refused, a caller that times a job from a start ahead
of the job before, the new one refuses on every host by its check of `begun`,
where the old one refused it only once the host's time since that start
passed the rule's room.

## What stays open

- `a_point_that_reaches_its_limit_in_a_bind_starts_no_further_bind` keeps its
  10 s. Its red on a slow host comes from `fio --version`, which the tool
  ends at its own 10 s or at the limit, whichever is nearer. A longer limit
  changes the sentence of that refusal and not the refusal.
- `a_run_s_own_bound_and_a_signal_to_the_command_each_send_one_sigint` keeps
  its 10 s. Its bound counts from fio's own start and holds no step of the
  command ahead of it.
- The tool's 10 s for `fio --version`, the finished point's limit of 15 s,
  the 30 s of the overwrites and the raw side's start inside 5 s keep their
  figures. A slow host can still fail a correct tool in the cases that hold
  them.
- The clock of `seated`, of `timed` and `twenty_seconds` are as they were.
