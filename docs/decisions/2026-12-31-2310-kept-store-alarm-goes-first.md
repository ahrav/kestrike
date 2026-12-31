# 2026-12-31. The host agent keeps the last status of a tenure for its store alarms, and such a status goes first and does not expire

**The store alarms of an entry are the fifth count for which the host
agent keeps a tenure's last status** (`Agent::kept_counts` in
`crates/kestrike/src/host/agent.rs`): one for the store client's mark
where it is neither unavailable nor clear, and one for the withdrawal
`regression`. The agent keeps the status where a status of another
incarnation or tenure takes its row while the count stands above what a
report carried for that tenure. Reason: a tenure that the store ended
says so in its last status alone, the next start's first status takes
the row a second later, and a report falls due each 10 s or more seldom.
So the rows `store-regression`, `withdrawn-regression` and
`store-instance-change` could page nobody. It is a count and no flag: a
tenure keeps its first mark and its first withdrawal, so the count only
rises, and a status that a report carried from the row is not kept
again.

**A report still carries one entry a volume, so the kept statuses of a
volume go in an order.** A last status with a store alarm goes first,
then a last status that a report passed over, then a later last status,
then the final status of a start that ended held short of service.
A store alarm does not expire, as a kept exit does not: a zone's report
period can be longer than the 60 s in which the other kept statuses
expire.

**A store alarm takes away no report that another kept status would have
had.** Three rules hold this:

- A new last status replaces a kept one with a count where it holds a
  count itself, and a kept one with a store alarm where it holds an
  alarm itself. A replaced store alarm whose entry holds the volume's
  latest count stays on for that count.
- A status that a sealed report passed over for a store alarm, or for
  one that had waited so itself, neither expires nor is replaced until a
  report carried it.
- A status whose entry does not encode is not kept and replaces nothing.

A volume holds four kept statuses at most: one with a store alarm, one
passed over, a later last status and a later final status. The bound has
a cost: where a store alarm and a count both end in each report period
without a gap, the later count is replaced ahead of its report.

**A kept parked status is read by the tenure of its entry.** A parked
status names no tenure and keeps the entry of the tenure that ended. The
agent compares the reports' entries with the entry's tenure, so one
report ends the wait of such a status, and the row of a parked status
takes over what a report carried of the same incarnation's tenure.

Costs: for one report the ended tenure's entry stands in its successor's
place, as for the other counts, and a status that waits stands in a
report one period later. A release wave can halt on an entry that no
report held before, since the deploy gate halts on each withdrawal but a
planned one.

Limits: an agent that restarts forgets what it kept, a volume that gives
no later status leaves its last status to the 3 s in which it is fresh,
and an entry has one member for the withdrawal, so a store regression
behind an earlier cause of withdrawal with a clear mark stays unseen.

This decision replaces two rules of the entries of 2026-12-28 in
[Decisions](../DECISIONS.md) that open "The host agent keeps the last
status of a tenure for the next sealed report": that the agent holds one
kept last status a volume, and that a later one always replaces it. It
extends their counts, four since the decision of 2026-12-31 on
[the count of unanswered device commands](2026-12-31-1047-count-of-unanswered-device-commands.md),
to five.
