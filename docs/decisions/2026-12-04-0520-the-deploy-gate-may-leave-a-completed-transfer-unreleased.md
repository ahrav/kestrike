The deploy gate may refuse to release a completed planned
transfer. Its release waits on a reading a tick can miss, and that a
completed transfer may never offer: the target's completed lineage recovery
at exactly two attempts above the admitted count, read once and kept
(`recovered` in `failover/rollout/grade.rs`). A transfer whose target
reports no recovery kind, or whose record no tick read before the target
bumped again, keeps its slot until an approved `Abandon`. So does one whose
target's lineage arm held after its bump, with every tick read: the refusal
consumed one attempt, or a bump of unknown outcome committed late, and the
rerun completed the arm one attempt higher (`failover/restart.rs`). Reason:
the record is the same after a completed transfer and after a takeover by
the target that followed the owner's restart in place, and no wrong release
outranks a refused legal act that an `Abandon` ends. While the former
owner's host is live the runbook holds no target proof for that `Abandon`
yet (RB-wave step 7), so the act then ends at an escalation. A lineage recovery one
attempt higher is not accepted either: the target's restart leaves the same
after the owner's restart in place and a takeover write of the target that
ran no further. A stamp of the last
owner change in the shard record would make the evidence a fact of the
store and outlast a gate rebuild; it changes a persisted format and is not
built. Without it a rebuilt gate holds no kept reading for a transfer it
restores, and releases it only where it reads both readings itself.
