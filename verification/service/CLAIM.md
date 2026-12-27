# Verification claim: kestrike

Generated from `verification/ledger.json`. Edit the ledger and render again.

0 of 2 statements are credited.
- proved: 0
- exhaustive-within-bounds: 0
- sampled: 0

## Statements

| Id | Property | Status | Strength | Kind | Artifact | Agreed by | Bounds: checked only up to | Assumptions |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `e-release-keeps-the-record-until-every-device-is-restored` | A release is at its record's removal only with every device its record names restored, the ENI's four network values included. | open | exhaustive-within-bounds | model | model | panel | 2 binders, 2 devices (an NVMe controller and an ENI), a kill of either binder between any two steps; the whole instance, 152,323 distinct states | a kill is a SIGKILL with the kernel up; power loss, a third owner and a second ENI are outside the model |
| `e-release-replay-follows-the-binder-model` | The binder's steps are the model's actions: each recorded action is the next step of that binder's process, and each network command the next of the restore's four. | open | sampled | conformance | source | panel | 2 committed schedules: a campaign of 225 actions with 6 kills, and a prefix of 7 actions | the fixture's sysfs tree and fake kernel stand in for the host |

2 statements were agreed by a panel from prior sources. The owner has not confirmed them.

## Trusted base

- for everything a lane read beside a row's statement file and mutant target, the row's receipt trusts the lane's receipt, which credit held to the judged revision; the credit change binds the judged commit and each lane run by name and by the digest of its receipt, and the pointer rule of verify-receipts admit guards a credited row's obligation record and the expected entries that record names
- one lane run that the grader starts from a clean tree serves every row of its lane, so a credit rests on two runs a lane and one mutant run a row
- the validator compares a row's receipts with each other and with the tree and does not authenticate who ran a lane
- the ledger verification/service/ledger.json and the claim verification/service/CLAIM.md, which the credit change writes
- the lanes' shared registries, namely the obligation catalog verification/obligations.json, the expected-outcome file verification/quint/expected.json and the test inventory scripts/test-inventory.json, which the row judge reads as the judged commit holds them and of which the pointer rule compares a credited row's obligation record and named expected entries alone, so an edit of the inventory alone reopens no row
- the lanes' own judges and pinned tools, namely the workspace lane of scripts/rust-lane.sh with its summary and its receipt step, and the Quint lane with judge-quint and the tools that verification/quint/expected.json pins
- the judge's tool root crates/kestrike-tools/src/tools/verify_receipts.rs and the other modules of the tools crate outside crates/kestrike-tools/src/verify_receipts/
- the toolchain pin, the STABLE line of .github/workflows/agent-checks.yml that scripts/tool.sh reads
- Cargo.lock and .cargo/, which frozen_paths does not list and which the lanes' locked builds bind, each made at the one commit that a row's receipts name

## Not covered

- On the host pair, a release of a second network interface in the same subnet ends at status 0 and removes its mappings file. (no-lane): No lane credits a run on the host pair. The missing lane is a hardware lane, with an arm of the row judge, that releases a second network interface of one subnet on a host of the pair and reads the release's exit status and its mappings file.
- On the host pair, a bind of a volume no process holds succeeds while the host's services run. (no-lane): No lane credits a run on the host pair. The missing lane is a hardware lane, with an arm of the row judge, that binds a volume no process holds on a host of the pair while that host's services start their tasks.
- A gp3 volume and a plain io2 volume report bit 0 of the controller attributes clear, and a Multi-Attach io2 volume reports it set. (no-lane): No lane attaches a volume of each of the three types. The missing lane is a hardware lane, with an arm of the row judge, that reads the controller attributes of an attached gp3 volume, an attached plain io2 volume and an attached Multi-Attach io2 volume.
- The SPDK bindings build against a real install at a second prefix. (no-lane): Each lane builds the bindings against the one SPDK install that its host holds at the prefix of that install's record. The missing lane is a build of the bindings against a real install at a second prefix, with a receipt that the row judge has an arm for.
- A release eventually removes its record. (no-lane): The binder cases of the Quint lane check invariants and reachability witnesses of quint/binder.qnt, and the replay runs two committed schedules; none states that a release ends. The missing lane is a check of a temporal property of the binder model under a fairness assumption, with a record of the catalog and an arm of the row judge.
- `e-release-keeps-the-record-until-every-device-is-restored` is open and carries no claim.
- `e-release-replay-follows-the-binder-model` is open and carries no claim.
