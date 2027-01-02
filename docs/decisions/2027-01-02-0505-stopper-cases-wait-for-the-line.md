# 2027-01-02. Four cases of the stopper wait for the line the command wrote, and not for a clock

Four cases of `crates/kestrike-tools/src/chaos_harness/stopper_tests.rs`
no longer rest a count of lines on the time that the stand-in's shell
takes. The stopper, `stopper.rs` beside it, does not change. No assertion
of the four cases was taken out, and no other case of the file changes.

## The two causes

Each cause lies in a case. The stopper was right in both.

<!-- figures: bound -->
The stand-in's shell runs its trap only behind its foreground command. On
a loaded host the trap had written no line into `terms` when SIGKILL
came, one stop wait of 400 ms behind a SIGTERM that went in time. The
case
`the_deadline_sends_sigterm_to_the_command_alone_and_later_sigkill_to_its_group`
then read no line where it requires one.

<!-- figures: bound -->
The command of
`each_delivery_sends_one_sigterm_and_the_last_signal_is_the_runs_as_in_the_script`
sent its four signals 0.25 s apart by `sleep`. On a loaded host SIGKILL,
due 1.5 s behind the first signal, came ahead of the fourth, and the case
read the third signal as the run's.

## The two forms

**SIGKILL waits for the line.** The stopper sends SIGKILL to the command's
group by `killpg`, which is the system call `kill`, and that call is the
first `kill` of the thread that calls `Stopper::run`. The helper
`sigkill_waits` puts a listener on that thread, through `hearing` of the
tools' process support. The listener holds the first such call until
`terms` holds the whole lines that the case asks for, for 20 s at the
most, and then lets the call run as the thread made it. It gives no call
an answer of its own and sends no signal. It keeps one thing: the instant
at which the first call was reported, read ahead of the hold. Three cases
use it:

- the case of the deadline above, with one line;
- `under_an_ignored_sigchld_the_stop_kills_the_group_reads_exit_0_and_keeps_the_action`,
  which has the same stop wait and the same assertion, with one line;
- `a_signal_behind_the_deadline_is_the_runs_reason_and_leaves_the_deadline_fired`,
  with two lines.

<!-- figures: bound -->
The case of two lines has a stop wait of 4 s where it had 1,200 ms. The
stopper's thread sits in the held call and sends no SIGTERM from there,
so the second SIGTERM has to go ahead of SIGKILL. No assertion and no
sentence of the case rests on the length of that wait.

**The command sends by what it sees.** The command of the case of four
deliveries sends one signal, waits until `terms` holds one more whole
line, and sends the next. Its shell reads the file behind its own trap,
so each delivery meets a stopper that answered the one before, and no two
signals stand pending together, at the stopper's process or at the
command. The shell counts the lines itself, by `read`: a count by a
program costs the start of a process in each look, and on a loaded host
those starts use up the stop wait. The case has no listener: its handlers
run in the process that holds the stopper, and a handler that runs on the
thread whose call is held ends the listener. Its stop wait is 4 s, a
parameter of `stopped_by` whose two other callers keep 1,500 ms.

## The assertions

Every assertion of the four cases stands. Two of them read another
value.

<!-- figures: bound -->
In the case of the deadline, "SIGKILL came no sooner than 1,400 ms behind
the start" reads the instant at which the group's SIGKILL was reported,
in the place of the run's end. The run's end now lies behind the hold,
which would hide a SIGKILL that goes early on a slow host. The reported
instant is the earlier of the two, so the bound is stricter than it was.

<!-- figures: bound -->
In the case of four deliveries, "SIGKILL near the stop wait" reads
4,000 ms where it read 1,500 ms.

## What of the clock stays

A hold of a loaded host can still turn a right stopper red in these
places, fewer than before:

- The listener answers for 30 s from its installation. A thread of the
  case that is held so long that its `killpg` is reported behind those
  30 s gets the kernel's refusal for the call: the group gets no SIGKILL,
  and the case reads a member of the group that runs on.
- The hold ends after 20 s. A stand-in whose trap has written no line by
  then is killed, and the case reads a line too few.
- In the case of two lines a right stopper has 4 s for the first line,
  the record of the signal and one look. The stopper's thread sits in the
  held call, so a second SIGTERM that has not gone when SIGKILL is due
  never goes.
- In the case of four deliveries the four signals and their four lines
  have to fit into the stop wait of 4 s, and the run has to end within
  1.5 s behind the instant SIGKILL is due.
- The deadline of 1 s of the three cases with the listener sends SIGTERM
  to a stand-in whose trap has to stand by then, as before.

## What the cases do not show

- A stopper that sends two SIGTERMs for one delivery. Two SIGTERMs that
  stand together at the command are one run of its trap and one line, so
  each count of lines reads as for a right stopper. That held before the
  change and holds behind it.
- How late SIGKILL goes, in the three cases with the listener. None of
  them held an upper bound before.
  `each_stop_signal_sends_sigterm_and_sigkill_follows_the_first_one_by_the_stop_wait`
  holds one.
- A SIGKILL that goes early by less than the listener's delay in the case
  of the deadline, and any early SIGKILL in the two other cases with the
  listener, which read no instant, before or now.
  `the_first_sigterm_sets_sigkill_one_stop_wait_ahead_and_a_later_sigterm_keeps_that_instant`
  holds the instant itself.
- A stopper that sends the group's SIGKILL by another system call than
  `kill`. The listener reports none of its calls: the case of the
  deadline then fails at the instant's read, and the two other cases run
  on the clock as they did.

## Evidence

Each fall was provoked on purpose in a scratch copy: a stand-in whose
trap sleeps ahead of its line, and a pause in each round of the four
signals. The cases as they stood fail there with the prints of the falls,
and the cases as they stand pass. Eight wrong stoppers were planted in a
scratch copy of `stopper.rs` and run against both forms of the file: none
passes the changed cases that the cases as they stood turn red.
