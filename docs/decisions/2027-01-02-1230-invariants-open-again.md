# 2027-01-02. Open the 42 rows of the ledger invariants again, ahead of the changes that move its files

The 42 rows of `verification/invariants/ledger.json` are open again, so this
ledger credits no row at this commit. The 126 receipts of the credit at
`cc1c7165c6f6944fc6cf99cf99b54af53f6f2e6f` stay beside the ledger: they speak of
that commit alone, and that credit stays true for it, as [its
decision](2027-01-02-0536-invariants-credited.md) says.

**Why now.** Changes that wait to land bring files of this ledger's frozen list
with them. A change of a frozen file sets the credited rows of its ledger to
`open`, and a receipt says nothing of a file that changed behind it. This change
moves no frozen file. It takes the credit back ahead of the first change that
does, so that `main` credits no row for files that the receipts did not judge.

A row is credited again only by two new runs of its lane at one later commit,
with a live judgment over each and a judgment that refuses its mutant.

This replaces the first paragraph of the decision that credited the rows; the
rest of that file stands, for the commit that it names.
