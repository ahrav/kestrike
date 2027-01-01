# 2027-01-01. A restore of the store table goes to a new table name alone

`docs/runbooks/failover/RB-store-degraded.md`, "Store restore", holds one
rule: a restore goes to a new table name, with no exception, and
`{store_table}` is never bound to another table, also where its own table
is gone. Step R2 loses its branch for a restore that took the old name
again: the precondition, the wait ahead of the bind and the time of the
bind in its evidence. The step stays for a table that changed under the
running processes. The section also says what a restore costs: each write
that was acknowledged between the backup and the restore is lost.

Reason: the branch rested on a list of every process that had the name
open and on a stop of each one, and no command of this tree shows either.
A name that is bound once needs neither.
