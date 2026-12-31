# 2026-12-31. The fault controller's reason for a receipt that lacks the revision alone carries the receipt's first failure

Where an uncredited receipt names the launch's `profile`, `role` and
`episode`, records no `revision` and holds a first failure, the fault
controller's reason is the sentence of the missing name, then `; the
receipt's first failure: ` and that failure's text (`credit` of
`crates/kestrike-tools/src/fis_controller/finish.rs`). The verdict
stays INCONCLUSIVE, and nothing is read from the receipt's cases.

Reason: the lane writes `revision` into a receipt behind its read of
the host's facts, so a role that ends ahead of that read saves a
receipt with the three other names and its fault as `first_failure`.
The controller read it by the reason of the missing `revision` alone,
and its section did not say why the role failed.

The lane's writes stay as they are. Its `revision` is what its own Git
probe read; at two of the four ends that save such a receipt the lane
holds none, so it cannot write the four names ahead of every fault,
and each recorded receipt of an early end would gain a member. A
receipt that names another launch keeps its sentence alone: its
failure is another run's.

This replaces the last sentence of the entry of 2026-12-30 in
[Decisions](../DECISIONS.md) that opens "The hardware lane's tools
make four reads of a run's files": "For such a receipt the
controller's verdict is inconclusive as before, by the reason of the
missing `revision` where it gave the receipt's own first failure,
which stands in the receipt." The verdict is inconclusive as before,
and the reason holds both.
