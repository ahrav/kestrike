# 2026-12-31. Open the rows of the two verification ledgers again

The rows of `verification/invariants/` and `verification/checkpoint-recovery/`
are open again, so no row is credited at this commit. The receipts of the
credit of `a131ec793089df6a134441aae75a8d140e292ae5` stay beside the ledgers:
they speak of that commit alone.

**No frozen file had moved when the rows were opened.** Between `a131ec793089`
and that change, 0 of the 61 paths of `verification/invariants/project.yaml`
and 0 of the 24 of `verification/checkpoint-recovery/project.yaml` differ. The
moves come with changes that were waiting to land behind it. They touch files
of both lists:

- in `crates/kestrike-tools/src/verify_receipts/`: `checker.rs`,
  `checker_inputs_tests.rs`, `row_quint.rs` and `row_tests.rs`;
- in `crates/kestrike/src/`: `net/put.rs`, `storage/record/header.rs` and
  `storage/volume/write.rs`;
- tests in `crates/kestrike/src/`: `storage/store_tests.rs`,
  `storage/writable_tests.rs` and `storage/volume/suffix_sim_tests.rs`, and
  with one further change `net/owner_tests.rs` and `net/put_tests.rs`.

The rule that a change of a frozen file sets the credited rows of that ledger
to `open` in the same change stands. Here the rows were opened once, ahead of
the first of those changes. Reason: several of them would each have opened the
same rows and rendered the same claim, and edits of the same lines in changes
that wait beside each other can conflict.

While the rows are open, the admission compares no frozen file with a base. A
row is credited again only by a new round of its lane at one later commit. That
round is due once the waiting changes have landed, at the landing planned for 4
January 2027.

This replaces the first paragraph of [the decision that credits the
rows](2026-12-31-2105-ledgers-credited.md); the rest of that file stands.
