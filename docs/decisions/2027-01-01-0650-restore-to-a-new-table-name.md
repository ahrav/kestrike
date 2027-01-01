# 2027-01-01. A restore of the store table goes to a new table name alone

`docs/runbooks/failover/RB-store-degraded.md`, "Store restore", holds one
rule: a restore goes to a new table name, with no exception, and
`{store_table}` is never bound to another table, also where its processes
are stopped or its own table is gone. Step R2 loses its branch for a
restore that took the old name again: the precondition, the wait ahead of
the bind and the time of the bind in its evidence. The step stays for a
table that changed under the running processes, also where a copy to a new
name is planned in answer to the change.

The section says what a copy holds: the chosen recovery point and no later
commit. The time of an acknowledgement does not tell which writes lie ahead
of that point.

A statement that the fleet is closed rests on what was read. Step R1 holds
the table it reads to the endpoint and the `TableId` that the reconcilers
opened. The store's contact names the recovery point and an unused
destination, and then the destination's ARN, its `TableId` and the finished
status. An unchanged `TableId` of the source ends no hold by itself. Step R3
makes one statement on the source and one on the destination. A list of
processes that is not shown complete keeps the source from "closed, stopped"
and takes nothing from the destination. A process configured for the
destination leaves the one "not shown closed" and the other not shown apart.

Reason: the branch rested on a list of every process that had the name
open and on a stop of each one, and no command of this tree shows either.
A name that is bound once needs neither. A copy to another name leaves the
source's `TableId` as it was, so that reading shows neither that a copy was
made nor that none was.
