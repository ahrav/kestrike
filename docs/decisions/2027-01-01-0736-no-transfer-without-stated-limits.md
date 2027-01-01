# 2027-01-01. No planned transfer goes to a target whose pair states no limits

On 2027-01-01 we chose to refuse a planned transfer where the owner
reads no limits in the target's pair of the volume record, or has no
limits of its own to compare. Ahead of the withdrawal the transfer
resumes `resumed-target`. The owner serves on, and the shard record
keeps its attempt counter and each acknowledged write. Behind the
withdrawal the transfer job refuses its write, and the owner restarts
once on its own tenure.

Reason: a transfer toward such a pair went on with no comparison. A
target with less room than the owner could take the shard, refuse the
saved set for a limit and start cold. The owner cannot tell that target
from one whose limits equal its own, so it refuses both.

- The two places are `Planned::refusal` in
  `crates/kestrike/src/failover/planned/machine.rs` and
  `admits_transfer` in `crates/kestrike/src/host/lane.rs`. They land
  together: the write alone would refuse behind the withdrawal and cost
  the shard a restart.
- No new exit, label or store request comes with it. A target that the
  record does not enroll still reads `resumed-standby`.
- We do not wait until every pair of a zone is enrolled or renewed. The
  check reads the statement and not who wrote the pair last. A pair that
  is enrolled anew can state none, so no build and no renewal rules the
  case out for good.

What it costs: a handoff toward a standby that states no limits resumes
each time, and the deploy gate's one retry halts `resumed-twice` while
the pair still states none.
The standby has to state its limits first. The owner program's `run`
does that on an `ebs` plan, as
[the decision ahead of this one](2027-01-01-0545-standby-states-its-limits.md)
has it. A target planned for `nvme` or `hdd` states none, so no transfer
toward it lands, unless its pair still holds passing limits that an
earlier process of that host stated. Where a standby cannot state its
limits, its shard can leave the owner's host by a stop and a takeover,
which compares no limits.

Still open: a statement can be older than the process that runs. From a
standby's restart until its next write the pair states the limits of the
process before it, and a transfer can land on a target that now holds
less.

In the entry of 2026-12-29 in `docs/DECISIONS.md` that opens
"2026-12-29, behind the entry of 2026-12-28 on a standby's present
limits" this replaces the words that such a transfer goes on with no
comparison until every pair of a zone is enrolled or renewed. That
entry's order of the two builds and its part on the queue pairs of the
next start stand. In the
entry of 2026-12-28 that opens "A standby's enrollment states the limits
of its storage in the pair it adds" it replaces the sentence "A transfer
toward a pair that states none goes on with no comparison."
