# 2027-01-02. Open the rows of the ledger invariants again

The 42 rows of `verification/invariants/ledger.json` are open again, so this ledger credits no row at
this commit. The 126 receipts of the credit at `cc1c7165c6f6944fc6cf99cf99b54af53f6f2e6f` stay beside the
ledger: they speak of that commit alone, and that credit stays true for it, as [its
decision](2027-01-02-0536-invariants-credited.md) says.

**What moved.** This change brings one of the ledger's frozen files with it, `scripts/rust-lane.sh`: at
the three places where the script makes a directory and removes it by an exit trap, the line that clears
the trap's name and the assignment behind a failed `mktemp` ([the decision on those
lines](2027-01-02-0629-lane-exit-traps-remove-only-their-own-directory.md)). A change of a frozen file
sets the credited rows of its ledger to `open` in the same change. Reason: a receipt says nothing of a
file that changed behind it. The credit's decision named this opening as its price:

> The price is one more opening: the change that brings those paths
> sets the 42 rows back to `open`, and a credit at that commit needs a round of its
> own.

While the rows are open, the admission compares no frozen file of this ledger with a base. A row is
credited again only by a new round of its lane at one later commit.

This replaces the first sentence of the decision that credited the rows; the rest of that file stands,
for the commit that it names. The ledger with its rows open is byte for byte the ledger that stood ahead
of their crediting, and `verification/invariants/CLAIM.md` is the file that was rendered over it then.

**One sentence of `docs/DECISIONS.md`, written anew here.** The credit's decision says that the change
which opens the rows once more writes a sentence of that page anew: the one in the entry of 2026-12-31
under "What is committed" that opens "`formal/project.yaml` pins the commit". The page keeps its bytes,
and the sentence reads there:

```text
The receipts speak of `a131ec793089` alone: the 50 rows were credited at that commit ([2026-12-31-2105-ledgers-credited.md](decisions/2026-12-31-2105-ledgers-credited.md)) and are open again ([2026-12-31-2240-ledgers-open-again.md](decisions/2026-12-31-2240-ledgers-open-again.md)).
```

What holds now: the receipts beside the two ledgers speak of `cc1c7165c6f6` alone. The 50 rows were
credited at that commit, the eight of `verification/checkpoint-recovery/` by [one
decision](2027-01-02-0159-checkpoint-recovery-credited.md) and the 42 of this ledger by
[another](2027-01-02-0536-invariants-credited.md), and are open again: the eight by [the decision of that
ledger's keeper](2027-01-02-0909-checkpoint-recovery-open-again.md), the 42 by this one.
