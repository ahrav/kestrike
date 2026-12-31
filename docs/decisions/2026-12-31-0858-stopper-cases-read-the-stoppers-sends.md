# Read the stopper's signals where it sends them

On 31 December 2026 we changed how five cases of the chaos harness's stopper wait and count,
in `crates/kestrike-tools/src/chaos_harness/stopper_tests.rs`. The stopper did not change.

Each of the five failed on a loaded host under a correct stopper, because it held a limit to
the host's pace. The stand-in sent its signals between pauses of a fixed length and wrote one
line for each SIGTERM in a trap, which a shell runs only behind its foreground command. A run's
deadline of one second began ahead of the stand-in. Each case read SIGKILL in a window that
opened at the case's own start. On a host that gave the case little processor time, the
stand-in's pauses outlasted the stop wait, the deadline passed ahead of the stand-in's first
signal, and SIGKILL cut lines that were still owed.

The cases now read each SIGTERM and the command's SIGKILL where the stopper sends them. A
seccomp listener reports each `pidfd_send_signal` of the thread that runs the stopper.
`reporting` of `crates/kestrike-tools/tests/process_support/mod.rs` is `answering` with an
answer that also takes the reported call's six argument words, and `answering` calls it, so
one listener stands. The stopper's cases need the words because the stopper sends SIGTERM and
SIGKILL through the same call, and the second word alone tells the two apart.

A count of the stand-in's lines cannot do this. Two SIGTERMs that the stopper sends in one look
are one pending SIGTERM to the kernel, and a shell runs its trap once for all that came since
the trap's last run. Under a correct stopper two deliveries that share a look therefore leave
one line, and a stopper that sends one SIGTERM for each look leaves the same line.

What replaced the fixed pauses:

- **A wait rests on its event.** The kernel holds the stopper's thread ahead of a reported
  send until the listener's thread answers. At the first SIGTERM that thread waits for the
  stand-in's `ready` file and then lays down the case's further deliveries, which therefore
  stand before the stopper looks again: two or three in one look, and in the case of four
  deliveries the last one once three quarters of the stop wait have passed. At each later
  SIGTERM it waits for the stand-in's line of the one before.
- **A window opens at the event that sets it.** SIGKILL is read against the stopper's own due
  instant, which must lie no sooner than one stop wait behind the first SIGTERM's cause and no
  later than one stop wait behind the report of the first SIGTERM. A later SIGTERM that moved
  the due instant fails the second bound. SIGKILL must go no sooner than due, and less than
  one stop wait behind the later of the due instant and the last SIGTERM's send, which the
  listener may have held past the due instant.
- **A count is read behind the last event that can add to it.** The count of SIGTERMs is the
  listener's record, read once the run has returned. The stand-in's file must hold a line for
  each SIGTERM, or for each but the last, which SIGKILL can cut.
- **A deadline that a signal runs ahead of is read behind the run.** Two cases gave their run
  a deadline of one second and sent a signal first, and on a loaded host the deadline came
  first. Their runs now have a deadline an hour off. Once the run has returned, the case sets
  the deadline to an instant that has passed and requires that reading it fires nothing.

The stand-ins stay shells. A pause of a stand-in's own loop that fails now ends the script
with exit 3, so a stand-in that cannot pause fails its case where it spun before.

What the cases leave open:

- One bound still holds the host: SIGKILL goes less than one stop wait behind its due
  instant. A host that keeps the stopper's thread and the listener's off the processor for a
  whole stop wait fails it. The bound stays because a stopper that sends SIGKILL a stop wait
  late would pass without it.
- A wait of the listener's thread ends after 20 seconds and the listener after 30, as the
  cases' other waits end after 30. Behind either the case fails.
- A host that refuses the filter fails the case where the listener is installed.
- The stopper sends one SIGTERM for all the deliveries that stand before its first look at a
  command. The cases lay every delivery but the first behind the report of the first SIGTERM,
  and none holds the stopper to a count for deliveries ahead of that look.
