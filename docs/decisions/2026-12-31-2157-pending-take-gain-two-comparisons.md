# 2026-12-31. The gain of a `take` that answers `Pending` with no lock names two comparisons, which this record tells apart

The hosted lock's `take` answers `Pending` from its entry's mark, with no lock of the completion table, where that mark names the ticket's request and the time the take sampled stands ahead of the request's deadline (PENDING NEEDS NO LOCK in `crates/kestrike/src/native/hosted/lock.rs`); every other `Pending` of a take is the table's answer, read under the lock. The gain of the road with no lock names two comparisons, which are told apart here: a take that reads the mark against a take that locks the table, and the box of the marks on a line apart from the table's mutex against that box beside the mutex, which are two forms that both hold marks. This record states no reading of either comparison and names no record of one.

Reason: the message of the commit that moved the box of the marks off the mutex's line states readings of the second comparison alone, and a reader could take them for the gain of the take with no lock over a take that locks. No commit states readings of the first comparison.

It replaces no other decision.
