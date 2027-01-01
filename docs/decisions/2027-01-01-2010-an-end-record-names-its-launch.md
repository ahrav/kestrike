# 2027-01-01. Every end record of a cell's owner names the owner's launch, and a planned handoff takes no end that names another or none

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
  that the accepted open record names, or where neither names one. Another
  end is no end of the start while the unit runs, and the command waits
  behind it. Once the unit is gone the command refuses, and says whose the
  end is. Reason: an owner that still runs can yet end by the transfer that
  was asked, and a failed end of another launch with the same cause would
  otherwise stand in for it.
- `handoff` asks the start whose record it read with the open record that it
  accepted. It looks up no start behind that. Its limit runs from that
  reading on. Reason: a second lookup could name another start at the same
  number than the one whose end is then compared.

This replaces the rule by which `handoff` took an end that names no launch
by its number alone. `mark` of a takeover keeps that rule.

What it costs: a build from before this decision reads a clean end, and a
failed one without a cause, of a build behind it as no record of the run.
A cycle whose owner and commands come from two such builds is refused there.

Not shown: no run is known that met one of these states, and no start was
run on a device for this decision.
