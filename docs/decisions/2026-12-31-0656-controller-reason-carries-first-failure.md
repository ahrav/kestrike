# 2026-12-31. The fault controller's reason for a receipt that lacks the revision alone carries the receipt's first failure

Where an uncredited receipt names the launch's `profile`, `role` and
`episode`, records no `revision` and holds a first failure, the fault
controller's reason is the sentence of the missing name, then `; the
receipt's first failure: ` and that failure's text (`credit` of
`crates/kestrike-tools/src/fis_controller/finish.rs`). The verdict
stays INCONCLUSIVE, and no verdict is taken from the receipt's cases,
which the reading has validated and scanned ahead of the look at the
names.

Reason: the lane writes `revision` into a receipt behind its read of
the host's facts, so a role that ends ahead of that read saves a
receipt with the three other names and its fault as `first_failure`.
The controller read it by the reason of the missing `revision` alone,
and its reason did not say why the role failed.

This reason goes into the section through `fail` of
`crates/kestrike-tools/src/fis_controller/section.rs`, which keeps a
failure that stands, of whatever verdict. The lane's own role stores
its revision ahead of its readiness, so a role of that lane that ends
ahead of its read of the host's facts ends ahead of its readiness. A
whole run of the controller over it has then recorded a failure ahead
of the finish that its cleanup calls: `the case ended or stalled
before its readiness` in its readiness window (`ready` of
`crates/kestrike-tools/src/fis_controller/run.rs`), a refused target
check of that window, or its own interruption or fault. The section
keeps that failure and names the receipt under `lane_receipt`, and the
role's own failure is read in that receipt. So with the lane's own
role no whole run shows the new reason as the section's first failure.

With another lane program it can. The controller starts the program
that `--lane` names, and its readiness window asks the observer log
for a `ready` event past the frontier, not the receipt for its
`revision`. A lane program that readies and then saves an uncredited
receipt with the three names, no `revision` and a first failure comes
to the finish through `complete` with no failure standing, and the new
reason is then the section's first failure.

The lane's writes stay as they are. Its `revision` is the one the
run's open read by its Git probe, and the open stores it in the run's
record at its end, ahead of its save (`Run::open` of
`crates/kestrike-tools/src/test_run/run.rs`). Four ends of a role save
a receipt ahead of the section's `revision` (`Execution::execute` of
`crates/kestrike-tools/src/hardware_run/role.rs`): a stop of the run's
open behind the directory's making, a run directory that the lane
cannot hold at its first look and holds at the save, a failed save of
the run's record, and a fault of the host's facts that the lane
handles. At a stop of the open ahead of its save, a failed probe among
them, the lane holds no revision; at the open's failed save and at the
three ends behind the open the run's record holds it. So the lane
cannot write the four names ahead of every fault, and a write of the
revision where it holds one would give each recorded receipt of those
ends a member. A receipt that names another launch keeps its sentence
alone: its failure is another run's.

This replaces the last sentence of the entry of 2026-12-30 in
[Decisions](../DECISIONS.md) that opens "The hardware lane's tools
make four reads of a run's files": "For such a receipt the
controller's verdict is inconclusive as before, by the reason of the
missing `revision` where it gave the receipt's own first failure,
which stands in the receipt." The verdict is inconclusive as before,
and the reason holds both.
