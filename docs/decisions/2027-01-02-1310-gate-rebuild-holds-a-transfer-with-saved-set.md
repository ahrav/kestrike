# 2027-01-02. A rebuild of the deploy gate holds every logged transfer with `saved` set

A rebuild of the deploy gate sets `saved` on each transfer that it adds
from the log, also where the logged row has it false (`Gate::staged` in
`crates/kestrike/src/failover/rollout/gate.rs`). It does so behind the
comparison of each logged row with a held or a handed row and behind the
check of each first retry. Both read the rows as they were logged: a
first retry that lost the flag under a parent that holds it still ends
`Conflict`, and a logged row without the flag still repeats a held row
that has it. A restart's row is held as it was logged. Its flag can be
false, and a tick can set it.

Reason: the gate sets the flag at every transfer's admission and a retry
keeps it, so true is the one value that a transfer's row can have. A
grade counts a cold open of the renewed tenure as load damage only where
the flag is set. A gate that held such a row as it was logged graded a
target that opened cold as if no checkpoint had been owed until a tick
set the flag, and could miss that cause of a halt. No shipped service
hands a rebuild a log yet.

It narrows no statement of the entry of 2026-12-25 in
[Decisions](../DECISIONS.md) that opens "The rollout gate grades a renewed
tenure by what it reads of the set it saved": a rebuild refuses `Conflict`
a first retry whose row reads false behind the log under a parent that
reads true, a transfer's as well as a restart's. Nor does it add a cause
to what a rebuild refuses `Malformed`.

Rejected: to refuse such a log as `Malformed`. A rebuild takes that log
today, and the one thing in it that is wrong has one right value, so the
refusal would leave a gate unrebuilt for nothing. Rejected as well: a
grade that takes the need of a retention account from the action's kind.
It would give the flag two readings.

Limits: the rebuild tests a row's form and not who wrote the row. It sets
`saved` in no row of a predecessor's record, since that record is a
gate's own state and holds no such transfer.
