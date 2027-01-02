# 2027-01-02. Two persons look again behind each clear of a zone hold, and an ordinary entry of a run takes no lock

A run records its end in the evidence store, and two persons then clear the zone hold.
Somebody can still write into the store that the run worked on behind that end, and the
entry can come behind the search that the two made ahead of the clear. The loop then
attaches and replaces volumes beside work that nobody has verified.

Two ways could catch such an entry. It could be a record of its own, made under the
directory lock. Or the two persons make their search once more, behind the rename and in
the same holding of the lock, and set the hold again where it shows such an entry or is
not done in its time.

The second is taken, at every clear of a zone hold. An ordinary entry takes no lock.

Reason: a lock helps only where the writer knows what his entry tells, and it makes each
such entry wait for the directory lock. The look finds an entry of either kind that the
store returns behind the rename.

What it costs: each clear takes a second search under the lock, with a time of its own.
A store that answers too slowly for that look keeps the hold set.

What stays open: an entry that the store takes behind the look is seen by nobody at that
clear.
