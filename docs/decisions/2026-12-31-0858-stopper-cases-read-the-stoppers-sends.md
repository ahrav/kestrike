# Read the stopper's signals where it sends them

On 31 December 2026 we changed how nine cases of the chaos harness's stopper wait and count,
in `crates/kestrike-tools/src/chaos_harness/stopper_tests.rs`. The stopper did not change.

Five of the nine failed on a loaded host under a correct stopper, and four more held the same
kind of limit. Each held a limit to the host's pace. The stand-in sent its signals between
pauses of a fixed length and wrote one line for each SIGTERM in a trap, which a shell runs only
behind its foreground command. A run's deadline of one or two seconds began ahead of the
stand-in. A case read SIGKILL, or the end of two commands, in a window that opened at the
case's own start. On a host that gave the case little processor time, the stand-in's pauses
outlasted the stop wait, the deadline passed ahead of the stand-in's readiness or of its first
signal, and SIGKILL cut lines that were still owed.

Each case now holds its limit to the failure it detects. The list at the end names each
place we know in the file where a verdict still rests on the host's pace or on the shell. The
cases read each SIGTERM and the command's SIGKILL where the
stopper sends them. A seccomp listener reports each `pidfd_send_signal` of the thread that
runs the stopper. `reporting` of `crates/kestrike-tools/tests/process_support/mod.rs` is
`answering` with an answer that also takes the reported call's six argument words, and
`answering` calls it, so one listener stands. The stopper's cases need the words because the
stopper sends SIGTERM and SIGKILL through the same call, and the second word alone tells the
two apart.

A count of the stand-in's lines cannot do this. Two SIGTERMs that the stopper sends in one look
are one pending SIGTERM to the kernel, and a shell runs its trap once for all that came since
the trap's last run. Under a correct stopper two deliveries that share a look therefore leave
one line, and a stopper that sends one SIGTERM for each look leaves the same line.

The cases hold the count of one SIGTERM for each delivery from the stopper's first look at a
command on. Every delivery that stands before that look is one SIGTERM, by the text of the
stopper's `followed`, and that stays: a command that has not started is told once to stop when
it runs, and a count for each delivery begins where the command can be seen not to react. So
the cases lay every delivery but the first behind the report of the first SIGTERM, where the
stopper follows the command, and none holds the stopper to a count ahead of that look.

What replaced the fixed pauses:

- **A wait rests on its event.** The kernel holds the stopper's thread ahead of a reported
  send until the listener's thread answers. At the first SIGTERM that thread waits for the
  stand-in's `ready` file and then lays down the case's further deliveries, which therefore
  stand before the stopper looks again: two or three in one look, and in the case of four
  deliveries the last one once three quarters of the stop wait have passed. At each later
  SIGTERM it waits for the stand-in's answer to the one before, which is a line in a copy that
  the stand-in's loop makes of its trap's file. The case that reads the stand-in's
  own stamp of the deadline's SIGTERM holds the stopper's `kill` of the command's group, by the
  same listener, until the stamp is whole: the line with its line feed that the case reads.
- **The answer is read outside the trap.** The trap writes one line for each SIGTERM, and the
  stand-in's loop copies the trap's file to a second file. The listener waits on the copy. A
  wait on the trap's own file let the next SIGTERM go behind the last command of the trap and
  ahead of the trap's end, and bash drops a SIGTERM that arrives there: it clears its count
  of the pending signal once more behind the trap's action. The copy is safe because it is a
  foreground command of the loop, and a shell runs no trap while a foreground command runs:
  the copy never holds a line of a trap that has not ended. A reader of the copy can see
  fewer lines than the trap's file holds, never more.
- **A window opens at the event that sets it.** SIGKILL is read against the stopper's own due
  instant, which must lie no sooner than one stop wait behind the first SIGTERM's cause and no
  later than one stop wait behind the report of the first SIGTERM. A later SIGTERM that moved
  the due instant fails the second bound. SIGKILL must go no sooner than due, and less than
  one stop wait behind the later of the due instant and the last SIGTERM's send, which the
  listener may have held past the due instant. In two cases whose first SIGTERM answers an
  instant the case knows, the deadline in one and the case's own first signal in the other,
  that SIGTERM must be reported less than one stop wait behind that instant.
- **A count is read behind the last event that can add to it.** The count of SIGTERMs is the
  listener's record, read once the run has returned. The stand-in's file must hold a line for
  each SIGTERM, or for each but the last, which SIGKILL can cut.
- **A deadline that a signal runs ahead of is read behind the run.** Two cases gave their run
  a deadline of one second and sent a signal first, and on a loaded host the deadline came
  first. Their runs now have a deadline an hour off. Once the run has returned, the case sets
  the deadline to an instant that has passed and requires that reading it fires nothing.
- **A deadline that two commands share is moved by the case.** The first command starts a
  clock of an hour. It writes a file and then waits, ahead of its pause, until the case has
  answered with a second file. A thread of the case takes an instant only where it saw the
  first file, writes the second behind it, and gives up where the run returns with no such
  file. So the instant lies between the first command's start and its end on any host, and
  the case requires it before it compares. It reads the clock's start against an instant
  ahead of that command and against that one, so a clock that started at the command's end
  fails. The case then sets the shared deadline close ahead: four times as far off as the
  first command took, no nearer than one second and no farther than five, which the second
  command's pause of a minute outlasts. It requires that the second command neither moves
  that deadline nor outlives it: the stopper ends the command by one SIGTERM, no sooner than
  the deadline and less than five seconds behind it, or starts none where the deadline
  passed first, and then the second command's `ready` does not stand. A second command that
  ends by itself fails the case.
- **A run with a deadline of one second is held to its stop wherever it starts a command,
  and to nothing else.** The stopper arms the deadline, creates the capture files and reads
  the deadline again ahead of the start. A host that takes that second in between gets no
  command from a correct stopper. Four of the nine cases give their run such a deadline.
  Each keeps the run and its verdict wherever the run starts the command. Where it starts
  none, the case first requires that the expiry is one: the deadline was armed inside the
  run, has passed and fired, no signal and no instant of SIGKILL stand, the capture files
  stand, and the stand-in wrote nothing and got no signal. The case then starts the command
  itself, arms a stopper of the same deadline and stop wait behind that start, and holds its
  assertions on that stop. A run that starts no command passes none of them, and no run is
  tried again.
- **An instant is taken where its event was seen, and a file is read where it is whole.**
  One sweep of the nine cases for both kinds found three places, and each is closed. The
  instant of the two commands' case was taken at the bound of a wait that could have seen
  nothing; it is taken as the entry above says. The stamp was awaited as a file that is not
  empty; the listener now waits for the whole line. The case of the SIGTERM to the command
  alone read the stand-in's `ready` at its end; it now requires `ready` where the deadline's
  SIGTERM goes on, since a group's member that does not run yet takes no SIGTERM from a
  stopper that signals the group and records none.
- **A delivery is awaited to the handler's end.** The handler records the delivery first and
  stores the signal as the last one second. The wait for a delivery now requires both, so no
  thread stands between the two when the next signal goes or the run returns: a thread held
  there left the earlier signal as the run's under a correct stopper.

The stand-ins stay shells. A pause or a copy of a stand-in's own loop that fails now ends the
script with exit 3, so a stand-in that cannot pause fails its case where it spun before.

Where a verdict still rests on the host's pace. Each of these fails a correct stopper on a
host that is slow enough:

- SIGKILL goes less than one stop wait behind the later of its due instant and the last
  SIGTERM's send. The stop waits are 0.4, 1.2 and 1.5 seconds. The bound stays because a
  stopper that sends SIGKILL a stop wait late would pass without it.
- The first SIGTERM is reported less than one stop wait behind its cause, in two cases that
  know the cause's instant, with stop waits of 1.2 and 1.5 seconds. In the one whose cause is
  the run's deadline, a start that outlasts the deadline and the stop wait together fails it.
  The bound stays because a stopper that looks at its command too seldom would pass without
  it.
- The case of the deadline's SIGTERM to the command alone knows its first SIGTERM's cause as
  well and does not bound it from above. Its stop wait is 0.4 seconds. Under a load one loop
  heavier than the one this change was run under, the report of that SIGTERM came later than
  the stop wait behind the deadline, under a correct stopper, while SIGKILL went inside the
  stop wait of its due instant in every run. Why the host delays the one and not the other
  was not traced.
- The second of two commands gets its SIGTERM less than five seconds behind the deadline
  both share, and that deadline lies at most five seconds ahead while the command pauses a
  minute: a host that holds the case for the rest of that minute lets the command end by
  itself, and the case fails.
- A fifth case of the file, outside the nine and unchanged, gives its run a deadline of one
  second as well: `a_command_that_ends_by_itself_past_the_deadline_ends_the_run_late`, whose
  command pauses 1.3 seconds and ends by itself. A host that takes that second between the
  arming and the start gets no command from a correct stopper, and the case fails at its
  exit. It stays as it is: what the case holds is the run's own read of the deadline behind
  the command's end, and a command that the case starts itself is followed by no such read,
  so the way of the four cannot stand in for it.
- Bounds on a hang. Each wait of the listener's thread, and each wait for a delivery to be
  counted and stored, ends after 20 seconds; the send then goes on, and the case reads what
  the record and the stand-in's files then hold. The case of the SIGTERM to the command alone
  then fails, since it requires both traps where that SIGTERM goes on. The listener answers
  for 30 seconds from its installation, and the kernel refuses a send behind that: the
  stopper returns that error for a SIGTERM and the case fails at its exit; it drops that
  error for the command's own SIGKILL, and the case fails at its read of the record, which
  then holds no SIGKILL. A stand-in's `ready` is awaited for 30 seconds, and so is the end
  of the group's member. In the two commands' case neither the first command's wait for the
  case's answer nor the thread's wait for the first command's file has a bound of its own.
  A case's own process ends inside 300 seconds. The stand-in of the case of the stamp pauses
  a counted two minutes and then ends by itself. The file's cases outside the nine, which
  this change leaves as they are, hold bounds of this kind as well: commands that pause 30
  seconds, waits of 30 seconds and a deadline of 60 seconds.
- A host that refuses the filter fails the case where the listener is installed.

Where a verdict still rests on the shell:

- SIGKILL can cut the line of the last SIGTERM, so a line for each SIGTERM but the last is
  accepted. A stopper whose last SIGTERM never reaches the command is read by the listener's
  record alone.
- The stand-ins run under `/bin/sh`, which differs by host; this change was run under bash
  5.2 alone. The cases need of it: a trap action for each SIGTERM that arrives outside a
  trap, no trap action while a foreground command runs, the status of a foreground command,
  `kill -INT "$PPID"` and `$!`.

What still passes: a SIGKILL, and a first SIGTERM, late by less than one stop wait, and a
SIGTERM to the second of two commands late by less than five seconds.

What the judges who read this change named as open, and where each stands:

- **A deadline that passes inside a signal's stop wait is held by no case.** A stopper whose
  look marks the deadline as fired by itself, once the deadline passes behind a signal's
  SIGTERM, and sends nothing passes every case: two cases read the deadline behind a run that
  a signal stopped, through the stopper's own read of it and not through a look. A case that
  held it would start a command itself, record a signal, set the deadline a short way ahead,
  hold the first SIGTERM by the listener until that instant has passed, and require one
  SIGTERM and no fired deadline.
- **Two deliveries ahead of the stopper's first look are held by no case.** The stopper sends
  one SIGTERM for all that stand there, as the text above says.
- **A stand-in that is never ready ends at a bound and at no assertion of the case.** In the
  two cases whose command sends the first signal itself, the run then lasts to the bound of
  the case's own process. In the case whose thread sends the first signal behind `ready`,
  that thread fails at its wait of 30 seconds and the run lasts to the same bound.
- **The first SIGTERM is bounded from both sides in three cases alone.** Those are the two
  cases of the bound above and the two commands' case. Four cases bound it from below alone:
  no sooner than the run's start in the two whose command sends the first signal, whose
  instant the case does not know, and no sooner than the deadline in the case of the stamp
  and in the case of the SIGTERM to the command alone, whose stop wait is 0.4 seconds. Two
  cases hold counts and the run's reason and bound no instant of it.
- **The fifth case with a run of one second** stays as the list above says.
- **The handler's window, the branch that starts no second command, and the words on the
  listener's end** are closed in this change, as the entries above say.
