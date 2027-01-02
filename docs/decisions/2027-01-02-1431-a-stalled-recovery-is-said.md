# 2027-01-02. A recovery of a network hardware case that stalls is said, and it ends its process only under an IOMMU

The words asked were: "the recovery watch takes a supervisor of its own in the test module whose containment ends the
process, as the volume suite's unwind guard ends it on a failed stop, with a case in a process of its own in which a
containment requested from a second thread ends a process whose first thread does not return." This replaces no entry.

**Where the words hold.** A burst that a case builds itself arms its recoveries through `recovery_watch` of
`crates/kestrike/src/net/ena_hardware_tests.rs`, under the case's `RecoveryBound`. Where the host shows the recorded
function under an IOMMU, by the reading the three failed-start cases use (`protected`), made ahead of the first burst, a
passed recovery deadline has the watch's thread write one line on standard error that names the case, the function and
the deadline, and end the process with a status of its own (`STALLED`), which no passing case has.

**Where the process is held in their place.** Where the host shows the function under none, or gives no reading, the
line is written with that reason, and the process stays with its memory and its lock. The lane's own limit, `deadline`
and `grace` of the case's entry in `scripts/hardware-profiles.json`, ends the run from outside. A case whose thread comes
back behind the line fails where its bound drops, so no pass stands behind a passed deadline.

**Reason.** The end of a process gives its memory back, and a function whose recovery stalled may still write it; only
an IOMMU takes the function's mappings down with the process. A watch asks on its own thread, where the panic of
`Unexpected` ends that thread alone. A start through the shared runner keeps the runner's rule, and `Unexpected` stays.
