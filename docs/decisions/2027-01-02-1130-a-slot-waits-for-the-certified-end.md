# 2027-01-02. A removed object's slot returns behind the certified end that the store acknowledged, and the record's cut raises no bound

While admission is open, a slot whose removal a journal block records returns
once its removal's block lies below two bounds: the durable prefix, and the
certified end that the store acknowledged. This is EXCLUSION-BEFORE-REUSE of
`crates/kestrike/src/storage/recovery/mod.rs`, and its words stand as they were.

The code now keeps them. `certain_end` of
`crates/kestrike/src/storage/checkpoint.rs` gives the certified end of the
tenure's own first suffix in an adopted shard record, and 0 where the record
holds no suffix of the tenure, which raises nothing. Since 2026-12-29 it had
given the larger of that end and the record's cut, so a slot could return at a
block from the certified end up to the cut.

**Why the earlier return did no harm.** A pass seals its cut under the mutex that
orders the removals, so the checkpoint at that cut leaves out each entry whose
removal a block below the cut records. A load reads no block below the cut of the
record it adopts, so it meets neither that removal nor the insert it ends. And no
later checkpoint of the same history has a lower cut.

**Why the code gave way and not the rule.** Those three sentences show a second
way to be safe. They do not show that the promised wait is impossible, contradicts
another promise or rests on something false. A rule that an agent wrote is turned
only where it is shown false; where it only asks for more than the code does, the
code changes. Three judges of three makers read the question, and one of them held
the rule not shown false, which decides it.

**What the wait costs.** A Publish can leave the record's cut above the own
certified end, or leave the record with no suffix of the tenure. The adopted
Publish makes a store step due on the same turn, and that step certifies the
durable prefix or records the suffix anew from the cut. So the slot waits for one
step more.

**A tenure at its bound has no such step.** This is a tenure that takes no journal
block a second time, as behind a write of its metadata area that ended with no
success, and whose Publish cuts at its bound. No block lies ahead of the bound, so
the record takes no suffix anew, and the store certifies no end above the last
removals. Their slots wait until a service call observes admission closed, which
is the other end that the rule gives a wait. A roll is due from that Publish on,
and it closes admission. Where the tenure's next start is refused or uncomposed no
roll begins, and the slots wait for as long as that tenure serves. With the larger
value they had come back behind the Publish, at the bound. The wait costs such a
tenure no fill: its log takes no record at the bound, so an upload that got the
slot could not be published.
