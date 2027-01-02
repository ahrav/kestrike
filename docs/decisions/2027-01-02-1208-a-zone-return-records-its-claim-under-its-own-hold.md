# 2027-01-02. A zone return records its work as outstanding under its own hold too, and every clear of a zone hold looks for such records over the whole directory

A run of `docs/runbooks/failover/RB-zone-return.md` brings hosts of a lost zone
back while the operator's hold keeps the loop from new attaches. On its first
pass through step 1 that reaches the read of the hold it records a claim in the
evidence store and reads it back, in the same holding of the zone's directory lock
and ahead of any write of the flag and any start of a host, or it stops. It does so where it set the hold itself and where
another run had set it. A claim that the store
kept stands until a completion, a rollback or an abandonment is recorded behind
the return's last claim and its last work.

Ahead of each clear of a zone hold, in `RB-zone-hold.md` and at the two clears of
the return itself, two persons search for the claims of returns from the lowest
directory version possible for the zone, whichever run set the hold that is read
now. The hold stays set while another return that this search finds has recorded none
of the three ends, and while the search cannot be completed.

Reason: the rule for an inherited hold asked no record of outstanding work of a
return under its own hold. Another run could account for the setter's reason,
clear the hold, and set the loop free beside hosts that were still starting. And a
search that starts at the version of a later set can miss a claim below it.

What it costs: a return stops where the store does not take its claim or does not
give it back, also under its own hold, and starts no host. Ahead of a
clear the two persons read the records of each other return whose claim the search
returns, all within the step's one stated wait; a history that takes longer leaves
the hold set and goes to the escalation owner.

A run that clears a hold at its completion or its whole rollback, and has a claim on
record, records that end and reads it back ahead of the write of `false`. So a clear
never stands with its run's claim open, also where the persons stop between the two
acts. Three readers of three makers held that order on 2 January 2027 against one
that recorded the end last. What it costs: a recorded end is no proof that the clear
held, since the loop can refuse the file and the look behind the clear can fail. The
hold that a failed look sets again is another hold, with a reason of its own.

This extends the entry of 2026-12-18 in [Decisions](../DECISIONS.md) that opens
"In step 1 of the zone hold runbook a run that relies on an inherited operator
hold records that". That entry stands for every other run: one that relies on no
inherited hold, and is no return, records no claim.
