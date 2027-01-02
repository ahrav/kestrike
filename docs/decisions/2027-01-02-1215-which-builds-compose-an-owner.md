# 2027-01-02. Which builds construct a gate, where an owner is composed, and what a claim and a lab run's record name

The code that owns a volume can be started only by a caller that holds a
`HostGate`, and a planned transfer takes a `StandbyGate`. This entry says which
builds can make one, where an owner is put together outside the tests, and what
follows for a claim and for a record of a run.

**Which builds construct a gate.** No build with neither the test cfg nor the
lab cfg `kestrike_lab` constructs a `HostGate`, a `StandbyGate` or an
`OperatorRelease`. A build under the lab cfg can construct a `HostGate` and a
`StandbyGate` from a `LabQualification`; `OperatorRelease` has no lab
constructor.

**Where an owner is composed.** Test builds compose the owner that drives the
capture pass, the journal on the store lane, the checkpoint publication and the
planned exit. Outside tests the product's owner, the one that `incarnate` of
`crates/kestrike/src/host/incarnation.rs` runs, is composed under the lab cfg
alone, and both of its gates are then built from a `LabQualification`. There are
two such places: the word `run` of the binary `kestrike-owner` (`qualified` in
`crates/kestrike-aws/src/bin/kestrike-owner/run/start.rs`) and the measuring
cell of the binary `kestrike-measure` (`gates` in
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/shipped.rs`).

Under the same cfg a gate is built where no owner is composed as well: the word
`abandon` of `kestrike-owner` builds a `StandbyGate` for one act of the
reconciler (`acted` in `crates/kestrike-aws/src/bin/kestrike-owner/lab/acts.rs`).

A default build composes no such owner. So no shipped build composes an owner.
That is a limit of what is shown, and it is no result.

**What a claim names.** A claim about the production behavior of capture, the
journal, publication, recovery or a planned handoff speaks of the production
source as test builds or lab builds compose it. It names three things:

- DEPLOYED-COMPOSITION of `docs/storage-assumptions.md`, the external assumption
  that a deployed composition equals the one that its evidence ran;
- the gate constructor that its evidence ran under;
- the attach shape that its evidence ran under.

**What the record of a lab build's run names.**

- its lab constructors, and what their qualification took for the host:
  `BuiltHere::ask`, or `BuiltHere::no_device`, the word of a caller that opens no
  device behind its gate;
- its attach shape;
- the clock source that its start named;
- where it composed an owner, whether it planned one owner or one for each of
  several ranges of a drive;
- where it is the measuring cell's, the cell's own start order and its
  stand-ins;
- DEPLOYED-COMPOSITION, on which it rests.

**What this does not show.** The sentences state what the source composes. They
show no build and no run. Neither a `LabQualification` nor a lab constructor
shows that the key is the host's own, or that the assignment names the running
instance and the volume: the caller owes both. A constructor that compiles under
the lab cfg alone is no production constructor. Opening a gate in a default build
stays step 13 of `docs/runbooks/failover/RB-activation.md`, with its two persons,
and the readiness gate `real-path` stays not lifted.

**What it does to standing entries.** It adds to the entry of 2026-12-15 in
[Decisions](../DECISIONS.md) that opens "The owner composition (the capture pass
of the duties," and to the entry of 2026-12-18 that opens "No shipped build
constructs a gate". Both stand, the first as the second
narrows it: the first says that test builds alone build that composition, and the
second adds the lab build.

Reason: those entries say who constructs a gate, and neither says where a lab
build composes an owner. The tree holds such places now. A record of a run there
that did not name its gates would read as evidence about a deployed owner.
Three independent judges read the source and asked for these sentences.
