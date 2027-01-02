# Verification claim: kestrike

Generated from `verification/ledger.json`. Edit the ledger and render again.

0 of 2 statements are credited.
- proved: 0
- exhaustive-within-bounds: 0
- sampled: 0

## Statements

| Id | Property | Status | Strength | Kind | Artifact | Agreed by | Bounds: checked only up to | Assumptions |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `e-release-keeps-the-record-until-every-device-is-restored` | A release of a record of this boot is at its record's removal only with the device that stands at each address its record names on its kernel driver with the override as found and, where the record names the ENI's address, the ENI's four network values restored: the device the release restored, or the device that stands in the place of a function that left, which the release passes with no write. The clear of a record of an earlier boot restores nothing; at its removal the set of released names is empty, so neither clause constrains the clear. | open | exhaustive-within-bounds | model | model | panel | 2 binders and 2 addresses, a controller's and an ENI's, at each of which one of two devices stands; a kill of either binder between any two steps, a reboot, and a function that leaves its address; the whole instance, 2,292,013 distinct states at depth 61 | a kill is a SIGKILL with the kernel up; a reboot keeps each completed record write and removal and puts every device on its kernel driver; a function that leaves its address takes its driver state with it, which no run shows; a function leaves only while no call names its address, and once under one record of this boot; power loss, a third owner, a second ENI or volume beside the two devices that can stand at each address, a third device at one address, a device that stands at another address behind a reboot and a record of an older format or of another instance are outside the model; a restore that fails and keeps the record has no step in the model; each binder consults the other's record and holds its device locks from before the consultation to its return; the fixture kernel's handling of each write is outside the model |
| `e-release-replay-follows-the-binder-model` | The binder's steps are the model's actions: each recorded action is the next step of that binder's process, and each network command the next of the restore's four. | open | sampled | conformance | source | panel | 2 committed schedules: a campaign of 225 actions with 6 kills, and a prefix of 7 actions | the fixture's sysfs tree and fake kernel stand in for the host |

2 statements were agreed by a panel from prior sources. The owner has not confirmed them.

## Trusted base

- for everything a lane read beside a row's statement file and mutant target, the row's receipt trusts the lane's receipt, which credit held to the judged revision; the credit change binds the judged commit and each lane run by name and by the digest of its receipt, and the pointer rule of verify-receipts admit guards a credited row's obligation record and the expected entries that record names
- one lane run that the grader starts from a clean tree serves every row of its lane, two runs a lane and one mutant run a row
- the validator compares a row's receipts with each other and with the tree and does not authenticate who ran a lane
- the ledger verification/service/ledger.json and the claim verification/service/CLAIM.md, which the credit change writes
- the lanes' shared registries, namely the obligation catalog verification/obligations.json, the expected-outcome file verification/quint/expected.json and the test inventory scripts/test-inventory.json, which the row judge reads as the judged commit holds them; an edit of the inventory alone reopens no row
- the lanes' own judges and pinned tools, namely the workspace lane of scripts/rust-lane.sh with its summary and its receipt step, under the toolchains and the native install that .github/workflows/agent-checks.yml states, and the Quint lane with judge-quint and the tools that verification/quint/expected.json pins, with the operating system and the processor under them
- the judge's tool root crates/kestrike-tools/src/tools/verify_receipts.rs, the tools crate's build script, which computes the digest of the verifier's sources that a row receipt's key holds, its manifest and its other modules outside crates/kestrike-tools/src/verify_receipts/
- the toolchain pin, the STABLE line of .github/workflows/agent-checks.yml that scripts/tool.sh reads
- Cargo.lock and .cargo/, which the lanes' locked builds bind, each made at the one commit that a row's receipts name
- the fixture's fake kernel and every source of the workspace outside frozen_paths that the replay reads, and the two committed traces under crates/kestrike/src/bind/replay_fixtures/, which hold the replay's schedules and its oracle; all of these stay editable
- each row's statement text, and the hand-written model that a model row's text is written against
- the claim covers neither the relation between the built bind tool and its source nor a real device, the rows being about the model and about source over a fixture

## Not covered

- On the host pair, a release of a second network interface in the same subnet ends at status 0 and removes its mappings file. (no-lane): No job of the obligation catalog judges a run on the host pair. The missing lane is a job for verify-receipts credit to judge over a run of the hardware lane, with an arm of the row judge, in which a host of the pair releases a second network interface of one subnet and the release's exit status and its mappings file are read.
- On the host pair, a bind of a volume no process holds succeeds while the host's services run. (no-lane): No job of the obligation catalog judges a run on the host pair. The missing lane is a job for verify-receipts credit to judge over a run of the hardware lane, with an arm of the row judge, in which a host of the pair binds a volume no process holds while that host's services start their tasks.
- A gp3 volume and a plain io2 volume report bit 0 of the controller attributes clear, and a Multi-Attach io2 volume reports it set. (no-lane): No job of the obligation catalog attaches a volume of each of the three types. The missing lane is a job for verify-receipts credit to judge over a run of the hardware lane, with an arm of the row judge, in which the controller attributes of an attached gp3 volume, an attached plain io2 volume and an attached Multi-Attach io2 volume are read.
- The SPDK bindings build against a real install at a second prefix. (no-lane): A case of the workspace lane builds the bindings against a copy of an install under a second prefix. The missing lane is a build of the bindings against an install that was built at another prefix than its install record states, with a job for verify-receipts credit to judge and an arm of the row judge.
- A release that is tried again until its guards and its restores succeed removes its record in the end. (no-lane): The binder cases of the Quint lane check invariants and reachability witnesses of quint/binder.qnt, and the replay runs two committed schedules; none states that a release ends with its record removed. A call can end with its record kept, as where a group guard refuses. What is missing is a case of that lane that checks this temporal property of the binder model under a fairness assumption, with its record in the catalog.
- `e-release-keeps-the-record-until-every-device-is-restored` is open and carries no claim.
- `e-release-replay-follows-the-binder-model` is open and carries no claim.
