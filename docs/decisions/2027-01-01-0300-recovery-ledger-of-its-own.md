# 2027-01-01. The rows on recovery and handoff stand in a ledger of their own

`verification/recovery-and-handoff/` holds 33 rows and seven entries that stood
in `verification/checkpoint-recovery/`. Each says what a recovery or a planned
handoff reads, installs, leaves out or serves, what a late operation leaves of
it, or that the code follows the traces of a model. The eight rows that stay
behind are on the custody of buffers and extents. No row changes but for the two
paths in its `judge`, and each reads `open`.

Reason: the admission reads one list of `frozen_paths` for a whole ledger, and a
change of a file under it sets each credited row of that ledger to `open`. With
41 rows in one ledger, a change of a file that the 33 need would end the credit
of the other eight, which need none of it. The list of the older contract is
again the one that stood before the 33 rows came, 24 paths. The new contract
freezes 53: the files of its rows' statements and mutants, the three directories
of traces that its rows replay, the row judge with its launcher and its lane, the
files of the toolchain, and its own two.

A row of either ledger states one of the six invariants of the entry of
2026-12-15 in [Decisions](../DECISIONS.md) which opens "The agreed properties of
checkpoint and recovery correctness" and names that entry as its source. Where
that entry and the one of 2026-12-28 on the `freeze` line name
`verification/checkpoint-recovery/` alone, they hold for the new contract too.

Limit: ten paths stand in both lists. Eight are the judge's and the toolchain's;
the other two are `crates/kestrike/src/storage/record/header.rs` and
`crates/kestrike/src/storage/volume/suffix_sim_tests.rs`. A change of one of the
ten still ends the credits of both ledgers.
