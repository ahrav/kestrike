# 2027-01-01. Step W1 of `RB-correlated-hold` judges no attempt from two replies of the store and escalates every case outside its predicate

Step W1 of `docs/runbooks/failover/RB-correlated-hold.md`, the step of
people behind the alarm row `replacement-created-past-window`, ends
on one predicate over two documents of the reconciler's status and
escalates every other case to the escalation owner. It reads the receipt
and the shard record of each listed shard as the escalation's evidence
and judges no attempt from two such replies: it records neither that an
attempt ended nor that a replacement completed. This amends the decision
of 2026-12-29 in
[its own file](2026-12-29-1412-row-for-a-receipt-created-past-its-window.md),
which opens "The alarm catalog holds
the row `replacement-created-past-window`": that decision gave the catalog
the row and named its runbook, and this one decides what the step that
it names does with what it reads. It replaces nothing else of
that decision.

Reason: earlier drafts of the step held a list, in prose, of pairs of
reads that it took for an end: a receipt at another attempt, a shard
record at the receipt's generation, and others. Each read of those
drafts found a pair that the list took for an end and that the code
forbids or explains otherwise; each repair added a check, and the next
read found the check's own hole. The list restated what
`Receipt::succeeds` (`crates/kestrike/src/failover/loss.rs`), the flip
and the loop's withdrawal (`crates/kestrike/src/failover/zone_loop/replace.rs`)
decide in code, for people to apply by hand under a ticket. Prose does
not hold that, and a runbook that records a completed replacement on
evidence that the reconciler would reject is worse than one that
escalates. The requirement is the alarm row and a step that tells its
operator what to read and when to stop; it is no second implementation
of the receipt's rules.

What it costs: a benign end of an attempt reaches the escalation owner,
since the step tells no attempt that ended from a receipt that stands.

Limits: no case runs the step; the word rows of
`crates/kestrike-tools/tests/readiness_words/tables/RB-correlated-hold.json`
hold its text. The ban is on a judgment of an attempt. It is no ban on
the shared store read's own checks: the step compares the key and the
table of each read with what was entered and sets a wrong target right,
as "Reading a store record" of `docs/runbooks/failover/README.md` has it.
