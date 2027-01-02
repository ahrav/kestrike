# 2027-01-02. A gated start's armed record names its start, and a lost one is never read as no instant

This file replaces sentences of two entries of [Decisions](../DECISIONS.md)
and adds a rule to
[the decision on the two gated checks](2026-12-31-1800-gated-checks-one-hold-and-sample.md).
Those entries stay as they are, and where this file and one of them differ,
this file holds. Paths are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`. The code holds each
rule with its order, and `gated/guide.md` states what each command does.

**What the two entries say no longer.**

- The entry of 2026-12-15 that opens "The gated `start` takes the instant of a
  crash exercise in `KESTRIKE_CELL_INSTANT`" says that a start behind an
  earlier accepted start is held to that start's rounds, "none where that start
  holds no armed record or the record of a held instant". An absent armed record
  no longer means no rounds. It means none only where `cell-start.<ordinal>`
  states that the start was given no instant.
- The entry of 2026-12-27 that opens "`KESTRIKE_CELL_TAKEOVER` gives every start
  of a gated cycle one form of a takeover" says that "An absent
  `cell-armed.<start>` of an earlier accepted start reads as no stream", that
  such a directory admits a start with no stream and refuses one with that
  start's stream, and that the record "is bound to no start record, so an equal
  or stale one of another launch is taken as the current start's". None of the
  three holds. What that entry says of the takeover's form stands, the limit on
  a start that another one overtakes among it.

**What holds.**

- The start record states in `handed` what the start handed its owner's unit,
  and in `launch` the identifier of its launch. The armed record states that
  start record's digest. Reason: a directory that lost the armed record still
  says what it held, and two launches that read their clocks in one microsecond
  would otherwise leave records of the same bytes.
- One function, `Armed::standing` of `gated/instants.rs`, compares the armed
  record with one reading of the start record, for each writer and each reader.
  The owner compares what its unit was given with that reading ahead of its
  record. Reason: where two paths compare different things, one accepts a record
  that the other refuses.
- A start asks for the earlier start's stream, and confirms the record of the
  start that it launched, under the one hold of the lifecycle lock that it
  launches under. Reason: behind a freed lock another start could open, and its
  record was then confirmed in the place of the lost one.
- A refused record takes away what it could excuse and never what is proved.
  The crash exercise's `check` judges what each start owes start by start, so a
  missed fill that a start with readable records owes stays a failure. Only a
  miss that the start of the refused record alone could owe has no verdict.
- The reading exercise's `check` and the damage exercise ask the start records
  of the accepted starts beside the names that they listed before. A start record
  that states nothing of what its start was given withholds a pass there and no
  failure.

**What it costs.** A start record from ahead of this decision holds no `handed`.
An honest cycle with an accepted start of that kind gives no pass at the three
checks and takes no further start. It is begun again at a wipe, as is each cycle
that lost an armed record: no command writes a lost one anew.
