# 2026-12-31. Open the rows of the two verification ledgers again

The rows of `verification/invariants/` and `verification/checkpoint-recovery/`
are open again. The changes behind the credit of
`a131ec793089df6a134441aae75a8d140e292ae5` move files that the ledgers hold
frozen, so no row is credited at this commit. The receipts of that credit stay
beside the ledgers: they speak of that commit alone. A row is credited again
only by a new round of its lane at one later commit.

This replaces the first paragraph of
[the decision that credits the rows](2026-12-31-2105-ledgers-credited.md); the
rest of that file stands.
