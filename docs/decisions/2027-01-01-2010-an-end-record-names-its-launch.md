# 2027-01-01. Every end record of a cell's owner names the owner's launch, and a planned handoff takes no end of another launch, and none without a launch beside an open that names one

The owner of a measurement cell writes its launch into its end record,
`cell-end.<ordinal>`, as the member `launch`, whether the end is clean,
pending or failed, with a cause or without one. Before, only a failed end
with a cause named it. Files are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`; the writers and
the reader are `end_record`, `pending_end_record`, `caused_end_record` and
`end_stated` of `cell/exercise.rs`.

- Every reader takes the four lines under any launch and under none.
  Reason: a directory can hold the records of an earlier build, and the
  readers other than the two below judge a start by its number.
- `handoff` takes an end as the start's own only where it names the launch
  that the accepted open record names, or where neither names one: there it
  knows the number alone. Another end is no end of the start while a unit of
  the run's cycle runs on that host, and the command waits behind it. Once
  they are gone the command refuses, and says whose the end is. It can meet
  its limit first, and says it there as well where the last listing of the
  units and the last read of the end come through ahead of the limit.
  Reason: an owner that still runs can yet end by the transfer that was
  asked, and a failed end of another launch with the same cause would
  otherwise stand in for it.
- `handoff` asks the start whose record it read with the open record that it
  accepted. It looks up no start behind that. Reason: a second lookup could
  name another start at the same number than the one whose end is then
  compared. The owner that is asked still looks up its own start by the
  number.

This replaces the rule by which `handoff` took an end that names no launch
by its number alone. `mark` of a takeover keeps that rule.

What it costs: nothing tells two builds apart, so one build's commands run
over one cycle. A failed end with a cause has the form that it had, and an
older command takes it from a later owner. An older command refuses a
later owner's clean, pending and plain failed end as no record of the run.
An older `probe` takes such an end for none behind a listing and states
`former_end` as null. A preempt boundary without an end yet checks the
standing entry, and ends with an error where it cannot tell whose it is. A
preempt boundary with an end keeps it.

Not shown: no run is known that met one of these states, and no start was
run on a device for this decision.
