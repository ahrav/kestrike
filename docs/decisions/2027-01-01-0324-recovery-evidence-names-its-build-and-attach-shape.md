# 2027-01-01. A claim on recovery names the build and the attach shape of its evidence

For a claim about capture, the journal, publication, recovery or
handoff, identify which build its evidence ran in: the crate's test
build or a lab build under `kestrike_lab`, as applicable. Classify
DEPLOYED-COMPOSITION, the deployment assumption that the entry of
2026-12-18 in [Decisions](../DECISIONS.md) requires (it opens "No
shipped build constructs a gate"), as an `external assumption`. If an
attach ran, state its shape and which gate constructor, if any, was
used; otherwise state that no attach ran. `HostGate::qualified`
admits every attach shape. `HostGate::serving` and `HostGate::lab`
use `AttachShape::admit_serving`, whose shape follows the driver and
host grants. A fixture that bypassed this check does not establish
that its shape would pass.

Reason: `LabQualification` by itself establishes neither that the
supplied key belongs to this host nor that the assignment names the
running instance and served volume.
