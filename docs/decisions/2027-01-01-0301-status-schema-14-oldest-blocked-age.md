# 2027-01-01. The sealed status states the age of a zone's oldest blocked run, the row `blocked-stuck` tickets on it, and the status takes schema 14

`zones.blocked_oldest_us` is a flagged age in each zone part of the
sealed status, behind `zones.stale_oldest_us`; `status.json` prints it
as `part.blocked_oldest_us` and stays at format 14. It is the longest
time since a shard's blocked run began, null with no run (BLOCKED-RUN in
`crates/kestrike/src/failover/report/status/build.rs`).

A run begins at 0 on the first tick that reads its shard in class
`blocked`. A later tick that reads the shard in another class than served,
or that cannot read it, leaves the run going, so a rerun of a held process
does not cut it. A served reading ends the run, and so does a directory
that leaves the shard out. Where the survey's state gave the run's last
blocked reading, as an impaired volume's does, a served reading ends it
only on a tick whose volume listing is whole: a failed listing leaves
the volume's health unread, and the shard then reads by its owner's
entry. The age is taken over every shard of the zone, ahead of the cut
of the exception rows.

`blocked-stuck` is a ticket on the recovery route with the blocker runbook.
For each writer and zone, a positive age counts even if the store or
volume flag is false. With either flag false, null or zero neither
counts nor clears; with both true, null or zero clears the streak and
rearms the ticket. It fires on the 90th counted positive. 90 is a working
value that no measurement sets, the number that `exit-stuck` has. It is a
count of statuses and no fixed time: from an initial zero with a positive
reading every default tick, it fires 15 minutes later; skipped readings,
a different tick, or statuses that the evaluator did not accept, give
another span.

The status moves from schema 13 to schema 14, since a wire row changes
under a new schema alone, by the entry of 2026-12-29 on schema 13 in
[Decisions](../DECISIONS.md). A part is 657 bytes, where it was 648,
and the longest status 17,760 bytes, where it was 17,616. STATUS-BOUNDED
stays at 18 KiB and a zone part at 32 exception rows: no row is cut for
the age. The evaluator holds a reader built from this build's contract
ahead of the install of a reconciler that seals schema 14, as for each
step before it.

Reason: the blocked class count does not time a run, and an exception row
times its observed class rather than a blocked run across class changes.
`shard-blocked` fires on the third qualifying status and stays latched
until 30 qualifying clear statuses in a row. An exception row's age
restarts at an observed change between read classes, but can resume
after an unread tick. A rerun not observed in a different class need not
reset it. Both keep their form, as do `shard-unserved`, the two rows of
a refused load, the classes and the exception rows' ages.

Limits: the runs stand in the zone loop's memory, so a restart of the
reconciler starts each one anew. Where the survey and lost-owner rules
defer to the entry and the host sends no fresh report, a held owner reads
class `silent` and begins no run, so an age that is null or 0 is no proof
that no shard is held. The oldest run need not be of one shard through
the window: a firing says that some run stood on each of its counted
statuses. The age measures from an observed block, not the duration of a
particular hold. A ticket can fire with zero shards currently classified
blocked. It neither identifies a continuously blocked shard nor repeats for
a new shard while latched. The shard supplying the maximum can be outside
the 32 exception rows, which rank class age. A reference-evaluator firing
does not establish ticket delivery.
