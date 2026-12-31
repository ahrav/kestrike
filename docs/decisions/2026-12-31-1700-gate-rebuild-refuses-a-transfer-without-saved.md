# 2026-12-31. A rebuild of the deploy gate refuses a logged transfer whose `saved` is false

A rebuild of the deploy gate ends `RebuildError::Malformed`, with the
action's identity and the gate left unrebuilt, at a logged transfer
whose `saved` is false (`Action::well_formed` and `Gate::staged` in
`crates/kestrike/src/failover/rollout/gate.rs`). The test stands among
the tests of a row's form, ahead of the test of its admission report's
pair and of the comparison with a held or a handed row. A copy of a held
transfer that lost the flag therefore ends `Malformed`, where the
comparison took it for a repeat. The test asks a transfer alone: a
restart's logged row can hold the flag false, and a tick can set the
flag of the held row that it repeats.

Reason: the gate sets the flag at every transfer's admission and a retry
keeps it, so no gate writes such a row from valid admissions. A log that
holds one was altered or built by hand, or it copies back a row that a
gate without this test had restored. A grade counts a cold open of the
renewed tenure as load damage only where the flag is set, so a gate
rebuilt from the row graded a target that opened cold as if no
checkpoint had been owed until a tick set the flag, and could miss that
cause of a halt. No shipped service hands a rebuild a log yet.

This adds a cause to the list of what a rebuild refuses `Malformed` in
the entry of 2026-12-29 in [Decisions](../DECISIONS.md) that opens "What
five sentences of the code said of a refused log and of an end's label
stands here". It narrows one statement of the entry of 2026-12-25 there
that opens "The rollout gate grades a renewed tenure by what it reads of
the set it saved": a rebuild refuses `Conflict` a restart's first retry
whose row reads false behind the log under a parent that reads true, and
a logged retry of a transfer that reads false ends `Malformed` by itself.
The rest of both entries stands.

Rejected: a grade that takes the need of a retention account from the
action's kind. It would accept the altered log and give the flag two
readings.

Limits: the rebuild tests a row's form and not who wrote the row. It asks
`saved` of no row of a predecessor's record, since that record is a
gate's own state and holds no such transfer.
