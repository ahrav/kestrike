# 2026-12-30. A lab build's run waits as a standby, behind the proven stop of its controller

The owner program's lab build runs the wait of a host the records name standby
or in no role, and stops the controller its stage attached to its proven stop
ahead of that wait's first role read (STANDBY-WAITS in
`crates/kestrike-aws/src/bin/kestrike-owner/run/tenure.rs`). This replaces the
end of `run` at status 7, under which the build ran no waiting role's wait:
that status is gone, and the table of `run`'s ends holds twelve.

Reason: `stand_by` leaves a controller that its caller's stage attached to that
caller, to bring to its proven stop ahead of the wait's first status. A waiting
host so holds no disk handle: the controller stays attached under its device
lock with no reservation command and no read or write sent, and the host holds
its port and, with no IOMMU, the mark of the boot. Each view period the wait
takes a lab witness from the state directory into its nominations. Behind a
takeover's committed write the takeover's connect finds no handle, the run ends
as a rerun with status 3, and the supervisor's next start, one backoff behind
that end, runs the same-host restart over the record that names the host owner,
whose lineage arm preempts the former owner. Between the takeover's write and
that preempt the former owner's registration holds the device's reservation.
The library gives a standby no connect inside its arm behind the proven stop,
so a lab takeover costs one start of the process.

Limit: a run of several owners of one drive runs no such wait. An owner of a
range whose records name its host standby or in no role ends at its first park
and says so (`crates/kestrike/src/host/range_serves.rs`).

This replaces part of one entry of [Decisions](../DECISIONS.md). The entry of
2026-12-29 in "Recovery" that opens "behind the entry of 2026-12-28 on a
standby's present limits: a planned transfer toward an enrolled target whose
pair states no limits goes on with no comparison" says that the owner program
"ends a standby's wait at its first view period, ahead of the role read
(STANDBY-ENDS of the program's run), so no restart of it enrolls a pair or
writes limits", and that "Every pair of a host of that program states none".
Neither sentence holds for a lab build's run of one owner: it waits, its
restart enrolls a pair where the records show its attach, and it states its
limits in the first view period whose role read shows the pair with other
limits or with none. The entry's decision on a transfer toward a pair that
states no limits stands, with its reason and its limit, and so does its
sentence on the next start that the plan's owner composes: no default build
runs the wait.
