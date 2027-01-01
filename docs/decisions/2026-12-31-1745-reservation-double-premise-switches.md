# 2026-12-31. The reservation double of the host cases models NEW-EXCLUSION and END-foreign, each behind a switch that is off unless a case sets it

The table of `crates/kestrike/src/storage/volume/gate_fixture.rs` holds
two switches.

- `exclusion`. While a case sets it, a medium command that a host double
  submits from a pair the reservation excludes, and that its device
  accepts, completes with Reservation Conflict and moves no byte. A pair
  is excluded where a reservation of type 2 stands and another pair holds
  it.
- `abort`. While a case sets it, a Preempt-and-Abort of another host's key
  that completes with success ends each medium command that a host double
  of a registration it removes submitted ahead of it and that its device
  has not executed. The command completes with the status of a preempt's
  abort and moves no byte.

With both off the double passes each medium command in every state of its
table and lets each queued command complete in its own order, as it did.

A rule ends a command at the device, so its two words hold for each input that
the device takes, but for a later part that reaches the submit with a name
that a pending command or a posted completion bears, which the first bullet
states last:

- A command that the device runs in parts ends in every part that the device
  holds waiting without a fault when the rule acts, and completes once on
  final delivery. The count of a rule counts those parts. A part that executed
  ahead of an abort keeps the bytes it moved. Where the device refused a later
  part, the command completes with `Unsent` in the place of the rule's status.
  One kind of input is not modeled: where a command that is still pending or a
  completion that is still posted bears the name with which a later part
  reaches the submit, the submit of that part fails the device's assertion,
  the parts ahead of it stay queued, and no record of the double names them.
  Behind a caught failure of that kind the exclusion misses them. An abort
  reaches them only by the table's note of the device, which an accepted
  medium command of a host double makes: where that note stands for a pair
  that the abort removes, the abort ends each such part that waits without a
  fault. A part that no rule ended can still move its bytes. No standing case
  does this.
- A write that a rule ended lands no byte at a power cut ahead of its
  completion. The device keeps the end on the command
  (`SimControl::try_end`), where a scripted `Fault::Status` alone leaves a
  waiting write to the cut.

The double models both inputs and refuses neither. The device names the
parts of a command already, and one mark on a command keeps it from the cut,
so a model is as small as a refusal and leaves no case with a bound to know.

Three things stand ahead of a rule:

- A command that the double or its device refuses is no command of a rule.
  While it runs, a double with reservation limits refuses its reads and writes
  with `NotVerified` in every state of the table unless already admitted; a
  gate value for its own pair opens it.
- The abort leaves a command that already carries a scripted fault to that
  fault, so a write scripted to land under an error status lands. The
  exclusion acts as the device accepts a command, ahead of any script.
- On a device that a case set read-only, a write completes with that device's
  failure status in the place of a rule's. It moves no byte either way.

A host double takes its device idle, by an assertion that stands under both
settings of each switch: an abort takes every command on a double's device for
one of the pair that issues there now.

Reason: NEW-EXCLUSION and END-foreign are rows of
`docs/storage-assumptions.md` with the word `external assumption`. The
standing cases judge what the product does over a double that gives it no
such help, and a rule that were always on would end commands under them
that no case asks about. A case whose subject is one of the premises needs
the double to hold it. One double with switches keeps one table and one
driver for every kind of case, where a second double would hold the
reservation commands twice.

The abort acts at a preempt of another host's key alone. A preempt of the
issuer's own key ends no command under either switch: the row END-self
was measured false on volumes of the kind `io2`, and no claim rests on it.

Each switch is a member of the table with the default `false`, reads no
environment and exists in test builds alone. The rules model the premises
and are no evidence of a device. Whether either becomes the double's
default is not decided here.
