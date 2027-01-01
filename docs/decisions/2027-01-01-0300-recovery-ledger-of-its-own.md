# 2027-01-01. The rows on recovery and handoff stand in a ledger of their own

`verification/recovery-and-handoff/` holds 33 rows and seven entries that stood
in `verification/checkpoint-recovery/`. Most rows say what a recovery or a
planned handoff reads, installs, leaves out or serves, or what a late operation
leaves of it. Four hold the code to the traces of a model. Two hold a part that
a recovery or a handoff stands on, and run neither: the header's comparison of
an identity, and the machine that orders a planned exit. The seven entries name
checks of the same work that have no row. The eight rows that stay behind are on
the custody of buffers and extents. No row changes but for the two paths in its
`judge`, and each reads `open`.

Reason: the admission reads one list of `frozen_paths` for a whole ledger, and a
change of a file under it sets each credited row of that ledger to `open`. With
41 rows in one ledger, a change of a file needed only by the 33 would end the
credit of the other eight. The list of the older contract is again the one that
stood before the 33 rows came, 24 paths.

The new contract freezes 94 paths. Thirteen belong to no one row: the row judge
with its launcher and its lane, the tool `reproduce-test` by which it runs a
row's test again under the mutant, the reader of that test's outcome, the files
of the toolchain, and the contract's own policy and project file. The other 81
come from the rows: the file of each row's statement and of its mutant, which
the ledger names, and the files that
`verification/recovery-and-handoff/row-inputs.json` names for the row:

- `tests`: the files of the tests and controls that the row's `judge` selects;
- `helpers`: the files from which those tests take a history, an expected value
  or a verdict;
- `code`: a product file that the row's history leans on and that neither its
  statement nor its mutant names;
- `texts`: the traces, models, contracts and sources that a test reads as text.

A change that adds a row, or changes what a row's tests are built from, changes
that table and the list together. This command prints each file that the ledger
or the table names:

```sh
cd verification/recovery-and-handoff && jq -r -n --slurpfile l ledger.json --slurpfile t row-inputs.json \
  '[($l[0].rows[] | .statement.path, .mutant.path), ($t[0].rows[][][])] | unique[]'
```

A row of either ledger states one of the six invariants of the entry of
2026-12-15 in [Decisions](../DECISIONS.md) which opens "The agreed properties of
checkpoint and recovery correctness" and names that entry as its source. Where
that entry, the one of the same day on the tree's statement ledgers and the one
of 2026-12-28 on the `freeze` line name `verification/checkpoint-recovery/`
alone, they hold for the new contract too. The words that start the judge of a
row are those of the `judge` of the ledger that holds it: a grader takes them
from there, and not from the command that the entry on the statement ledgers
gives for the older one.

Limit: 15 paths stand in both lists. Eight are the judge's and the toolchain's:
`.cargo/`, `.github/workflows/agent-checks.yml`, `Cargo.lock`, `Cargo.toml`,
`crates/kestrike-tools/src/tools/verify_receipts.rs`,
`crates/kestrike-tools/src/verify_receipts/`, `scripts/rust-lane.sh` and
`scripts/tool.sh`. Seven are under `crates/kestrike/src/`: `net/put.rs`,
`net/put_tests.rs`, `storage/publication_tests.rs`, `storage/record/header.rs`,
`storage/release.rs`, `storage/volume/suffix_sim_tests.rs` and
`storage/writable_tests.rs`. A change of one of the 15 still ends the credits of
both ledgers.

Limit: no check holds the table to the code, and the table is not the whole of
what a test is built from. The harness that many tests share gives some rows
their first record or the way they start a host, and stands outside the list,
since most of it changes often and seldom turns what one row shows. Under
`crates/kestrike/src/` it is `failover/takeover_tests.rs`,
`failover/restart_tests.rs`, `host/serve_loop_tests.rs`,
`host/duties_roll_tests.rs`, `host/recover_tests.rs`, `net/owner_tests.rs`,
`storage/publish_tests.rs` and `storage/volume/gate_fixture.rs`. A change there
can change what a credited row shows while its credit stands. So can a change of
a row's own entry in `scripts/test-inventory.json`, `scripts/test-registry.json`
or `verification/atomics/census.json`, which the row judge reads and the list
leaves out.
