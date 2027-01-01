# Findings policy

- **What to report.** Report every finding that breaks a row of `ledger.json`, and every other correctness gap found on the way as a finding of its own, with the invariant it touches.
- **Findings without a fix.** Welcome. A finding needs a regression that fails on the current code, named by its test, its history and root, or its model trace.
- **Fixes.** A fix of production code is a change of its own, decided before it starts, with the full review. Nobody edits a file under `frozen_paths` on a proof or test branch.
- **Paths.** A change that adds a row, or changes what the tests of a row are built from, updates `row-inputs.json` and computes the list `frozen_paths` again. The list changes only where the set does.
- **Refactoring for proof.** Not accepted on a proof branch; a change that makes code easier to verify is proposed as a change of its own.
- **New statements.** A statement proposed after the freeze is a sub-statement with a `parent`, or it enters at the next freeze. A property that no agreed source states goes under `excluded` as `hypothesis` until it is decided.
- **A gap that cannot be fixed.** It stands documented with its consequences under a decision of `docs/DECISIONS.md` that names the evidence, and its row reads `refuted` or its property stands under `excluded`.
- **Form.** One commit a finding, with the failing input in the commit message. No tracked file names a tracker item.
