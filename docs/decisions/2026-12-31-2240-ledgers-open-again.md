# 2026-12-31. Open the rows of the two verification ledgers again

The rows of `verification/invariants/` and `verification/checkpoint-recovery/`
are open again, so no row is credited at this commit. The receipts of the
credit of `a131ec793089df6a134441aae75a8d140e292ae5` stay beside the ledgers:
they speak of that commit alone.

**No frozen file had moved when the rows were opened.** Between `a131ec793089`
and this change, 0 of the 61 paths of `verification/invariants/project.yaml`
and 0 of the 24 of `verification/checkpoint-recovery/project.yaml` differ. The
moves come with changes that were waiting to land behind it. They touch both
lists: `checker.rs`, `row_quint.rs` and two test files of
`crates/kestrike-tools/src/verify_receipts/`; `net/put.rs`,
`storage/record/header.rs` and `storage/volume/write.rs` of
`crates/kestrike/src/`; and three test files below
`crates/kestrike/src/storage/`.

The rule that a change of a frozen file sets the credited rows to `open` in the
same change stands. Here the rows were opened once, ahead of the first of those
changes. Reason: each of them would have set the same 50 rows and rendered the
same two claims, so each would have conflicted with the next.

While the rows are open, no ledger holds back a change of a frozen file. A row
is credited again only by a new round of its lane at one later commit. That
round is due once the waiting changes have landed, at the landing planned for 4
January 2027.

This replaces the first paragraph of [the decision that credits the
rows](2026-12-31-2105-ledgers-credited.md); the rest of that file stands.
