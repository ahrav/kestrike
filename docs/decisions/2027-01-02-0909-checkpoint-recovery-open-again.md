# 2027-01-02. Open the rows of the ledger checkpoint-recovery again

The 8 rows of `verification/checkpoint-recovery/ledger.json` are open again, so
this ledger credits no row at this commit. The 24 receipts of the credit at
`cc1c7165c6f6944fc6cf99cf99b54af53f6f2e6f` stay beside the ledger: they speak of
that commit alone, and that credit stays true for it, as [its
decision](2027-01-02-0159-checkpoint-recovery-credited.md) says. The next credit
takes them out.

**What moved.** This change brings one of the ledger's frozen files with it,
`crates/kestrike/src/storage/volume/tick.rs`. A change of a frozen file sets the
credited rows of its ledger to `open` in the same change. Reason: a receipt says
nothing of a file that changed behind it.

While the rows are open, the admission compares no frozen file with a base. A
row is credited again only by a new round of its lane at one later commit.

This replaces the first sentence of the decision that credited the rows; the
rest of that file stands, for the commit that it names. The rows of every other
ledger keep their status.
