# 2027-01-02. Open the 42 rows of the ledger invariants again

The 42 rows of `verification/invariants/ledger.json` are open again, so this
ledger credits no row at this commit. The 126 receipts of the credit at
`cc1c7165c6f6944fc6cf99cf99b54af53f6f2e6f` stay beside the ledger: they speak of
that commit alone, and that credit stays true for it, as [its
decision](2027-01-02-0536-invariants-credited.md) says.

**What moved.** This change brings one of the ledger's frozen files with it,
`scripts/rust-lane.sh`, which runs the lanes that the rows were judged by. A
change of a frozen file sets the credited rows of its ledger to `open` in the
same change. Reason: a receipt says nothing of a file that changed behind it.

A row is credited again only by two new runs of its lane at one later commit,
with a live judgment over each and a judgment that refuses its mutant.

This replaces the first paragraph of the decision that credited the rows; the
rest of that file stands, for the commit that it names.
