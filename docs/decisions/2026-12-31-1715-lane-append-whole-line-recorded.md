# 2026-12-31. An append of the hardware lane whose whole line stands in the observer's log is an event the lane recorded

The observer reports an append whose unlock or close failed behind the
write of its whole line as `ObserverError::Written`
(`crates/kestrike-tools/src/hardware_host/observer.rs`). The variant
holds the event of that line beside the failed step's error, and the
hardware lane reads it through one function, `recorded` of
`crates/kestrike-tools/src/hardware_run/lane.rs`, as the event of an
append that returned. Each append whose result the lane reads goes
through that function ahead of what its caller stores, under
`crates/kestrike-tools/src/hardware_run/`:

- The case's exit event (`after_case` of `case.rs`). The entry's `end`
  is the event, the lane reads the case's transcripts, and the role
  goes on to its verdict.
- The `killed` event (`killed` of `kill.rs`). The entry's `killed` is
  the event. The object with the member `unrecorded`, and the role's
  failure `<case> could not record its kill: <error>`, stand only where
  the append ends with an error that `failure` takes.
- A relayed observation (`relay` of `lane.rs`). The entry's `observed`
  gains the event, in the watch and behind a kill.
- The start event (`supervised_case` of `ending.rs`). The entry's
  `start` is the event, and the case starts.
- The readiness event (`note_ready` of `supervise.rs`). The entry's
  `ready` is the event, the lane reads the clock for the role's kill
  point, and the case is not stopped.
- The acknowledgement (`wait_after` of `lane.rs`). The entry's `ack` is
  the event, and the case starts.
- The role's `end` event (`finish` of `role.rs`), which read the
  variant before this decision and stores nothing of the event.

Reason: `failure` of `lane.rs` took `Written` as the error it holds, so
each of the first six treated the event as one that was not recorded,
beside a line that stands. What that cost differs by the append:

- The exit event: the role halted with the status 2, uncredited, with
  no transcript read, and the receipt's last case recorded no `end`, so
  the role's `end` event named no exit event.
- The `killed` event: the role ended uncredited by `could not record
  its kill`, and the entry held the `unrecorded` object.
- An observation in the watch: the entry took the stop `observer
  failure: <error>`, a case that still ran was closed, and the role
  ended uncredited by `could not record an observation`. Behind a kill the
  relay's error was passed over and the role's verdict went on: there
  the credit did not change, and the entry's `observed` lacked an event
  that the log holds. In both places the lines behind that one in the
  same read were not relayed.
- The start event: the role halted with the status 2, uncredited, and
  the case did not start.
- The readiness event: the entry took the same stop, a case that still
  ran was closed, and the role ended uncredited by `could not record
  its readiness`, while a role that waits for this one could
  acknowledge the `ready` event in the log and start its case beside a
  case that the lane was closing.
- The acknowledgement: the role halted with the status 2, uncredited,
  and the case did not start, beside an `ack` event in the log.

A failed unlock or close behind a whole line is rare, and no unforced
run has shown one of the six: they were read from the code, and the
cases force one.

The event comes from the variant. The observer builds the event, writes
its line and returns it, and the variant holds that same event where
the step behind the write fails. A read of the log back from the lane
takes a new descriptor and a new lock, whose unlock can fail as the
append's did. The lane makes no second append for such an event: a
second line would be a second event under another ordinal. Behind a
failed unlock the lock ends with the last close of the log's open file
description: the observer closes its own descriptor on its return, and
a copy of that descriptor, as a child forked meanwhile holds one until
its exec, keeps the lock until it is closed as well. Behind a failed
close the unlock had released the lock.

Only `Written` says that the whole line stands. `ObserverError::Write`,
a failure within the write, can leave a part of a line, and each of the
six ends for it as before: the exit event, the start event and the
acknowledgement end the role as a fault, the `killed` event stores the
`unrecorded` object, and the readiness event and an observation in the
watch stop the case by `observer failure: <error>`. `failure` returns
false for `Written`: no append of the lane hands it one, and a caller
that did would end the role by the error, where a stop would say that
the lane could not record an event that the log holds.

What the entry stores is what the log holds. The judge
(`crates/kestrike-tools/src/hardware_lane/judge/run_files.rs`) holds a
receipt's copy of an exit event to the log's event in every member, and
a case's `start` to the log's start events. A case of
`crates/kestrike-tools/tests/hardware_run/run_files.rs` runs a role
whose every append fails at its unlock behind the line, and the judge
credits its receipt. The fault controller's reading of a kill
(`killed_as_declared` of
`crates/kestrike-tools/src/fis_controller/finish.rs`) stays as it is: a
`killed` event that the lane stores where it stored an `unrecorded`
object holds `ended` as that object did, and a `killed` that holds
`ended` is no kill at the declared point, whatever else it holds.

What a reader of a receipt sees differently, only for a role one of
whose appends failed at its unlock or its close behind the whole line:
its entry holds the event where it held none, or held the `unrecorded`
object, and the append no longer costs the role its credit, where it
ended the role uncredited by the status 2 or 1. That is not the same as
credited: the role's verdict goes on as behind an append that returned,
and a role that the lane fails for another reason stays failed, as a
kill whose `killed` event holds `ended` fails the verdict. The one
place where the append cost no credit before is the relay behind a
kill, where the entry alone changes.

Limits. `Written` says nothing of a sync, or of what stood in the log
ahead of the line. The fault controller's own marks of a fault's start
and end (`crates/kestrike-tools/src/fis_controller/marks.rs`) still
read `Written` as the failed step's error through `observer_failure` of
`crates/kestrike-tools/src/fis_controller/failure.rs`: the section and
the mark's file stay as they were beside a mark's event in the log, as
that module states. That reading is not changed here.

This replaces words of the entry of 2026-12-30 in
[Decisions](../DECISIONS.md) that opens "A kill behind a leader that
had ended is no kill at the declared point": in the sentence on the
`unrecorded` object, the words "also where the event's line stands in
the log behind a failed unlock or close". Where that line stands, the
lane stores the `killed` event. The words behind them in that sentence,
"every other error of the append ends the lane's call with that error
and stores nothing", speak of the errors that `failure` does not take.
The errors that `failure` takes still store the `unrecorded` object,
and the rest end the lane's call with the error and store nothing, but
for `Written`: for it the lane's call goes on and stores the event.
