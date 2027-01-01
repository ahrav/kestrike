# 2027-01-01. The rows on recovery and handoff stand in a ledger of their own

`verification/recovery-and-handoff/` holds 33 rows and seven entries that stood
in `verification/checkpoint-recovery/`. Most rows say what a recovery or a
planned handoff reads, installs, leaves out or serves, or what a late operation
leaves of it. Four hold the code to the traces of a model. Some hold a part that
a recovery or a handoff stands on, and run neither; examples include the
header's comparison of an identity, the writes of a shard record across a crash,
the stages of an owner's admission and the machine that orders a planned exit.
The seven entries name checks of the same work that have no row. The eight rows
that stay behind are on the custody of buffers and extents. No row changes but
for the two paths in its `judge`, and each reads `open`.

Reason: the admission reads one list of `frozen_paths` for a whole ledger, and a
change of a file under it sets each credited row of that ledger to `open`. With
41 rows in one ledger, a change of a file needed only by the 33 would end the
credit of the other eight. The list of the older contract is the one that stood
before the 33 rows came, with one path more, 25 in all:
`crates/kestrike/src/storage/volume/tick.rs`, on which its row
`d-closed-release-recovers-intact` leans. Since that file is frozen there, a
change of it opens each credited row of the older ledger.

At its first landing, with 33 rows, the new contract froze 195 paths, and with
the rows that followed, 66 in all, it freezes 341. Fifteen of the 195 belonged
to no one row: the row judge with its launcher and its lane, the tool
`reproduce-test` by which it runs a row's test again under the mutant, the
readers of that test's outcome and of its text, the files of the toolchain with
the manifest that names the test targets, and the contract's own policy and
project file. They are 31 today: seventeen came, which are named below, and one
of the fifteen, a file of the test selector, went into its directory. The other
180, which are 310 today, come from the rows: the file of each row's statement
and of its mutant, which the ledger names, and the files that were found under
the row's tests, which `verification/recovery-and-handoff/row-inputs.json`
names:

- `tests`: the files of the tests and controls that the row's `judge` selects;
- `helpers`: the files of test modules found under those tests: what gives them
  a history, an expected value or a verdict, the doubles of the device and the
  store, the draws of a seed, the oracle and the harness that starts a host.
  Four harness directories stand as directories;
- `code`: a product file that the row's history leans on and that neither its
  statement nor its mutant names;
- `texts`: the traces, models, contracts and sources that a test reads as text.

Seventeen entries that belong to no one row came later. Four are the roots of
the targets that hold the rows' tests, `lib.rs`, `net_unit.rs`,
`failover_unit.rs` and `storage_unit.rs` of `crates/kestrike/src/`: their macros
choose the tests that a target keeps. Two route the attributed unit tests among
these four targets, `mod.rs` of that directory and
`crates/unit-test-attribute/src/lib.rs`. A change of one of the six can take a
row's test away. The cases of the long-run worker are routed by `worker.rs`
itself, which its rows name. A route outside the list, such as a `mod` line or a
macro between one of these roots and a test, can take a test out of its target
as well: then the lane's listing refuses the run, and not this list.

The other eleven are of the judge, all under `crates/kestrike-tools/src/`.
`selector/` and `tools/lane_read/` are directories. The first judges a run of
the lane `long-run`: it reads the run's text and the names of its cases, matches
each witness and each member, and gives the verdict on a row's lines and on the
run. The second reads from the inventory the target, the flag and the exact
tests that the lane starts. They stand as directories because a list of their
files fell short twice: each of two readings found more files by which the same
output can get another verdict. `classes.rs`, `python.rs` and `text.rs` are what
the selector reads a line by. `red_green/runner.rs` holds the ceiling that
`reproduce-test` puts on the output of a rerun, and `red_green/evidence.rs`
names its two streams in the order in which the judge searches them.
`tools/lane_supervise/supervise.rs` tells a step's own exit from a time-out, and
`process.rs` tells an exit from a signal. `tools/cargo_config/merged.rs` reads
Cargo's merged configuration, and `tools/weaken_orderings/runner.rs` picks from
it the settings that would bound a Loom run. The reader of JSON is left out, as
the inventory that it reads is.

A change that adds a row, or changes what a row's tests are built from, updates
that table and computes the list again. The list changes only where the set
does, since a change of the project file sets each credited row to `open`. This
command prints each file that the ledger or the table names:

```sh
cd verification/recovery-and-handoff && jq -r -n --slurpfile l ledger.json --slurpfile t row-inputs.json \
  '[($l[0].rows[] | .statement.path, .mutant.path), ($t[0].rows[][][])] | unique[]'
```

The list is this wide since width costs little. Of the last 470 landings on
`main` ahead of the first landing, 135 touched one of the 53 paths that the
statements, the mutants, the traces and the judge alone would give, and 200
touched one of the 195. Of the same 470, 238 touched one of the 341.

A row of either ledger states one of the six invariants of the entry of
2026-12-15 in [Decisions](../DECISIONS.md) which opens "The agreed properties of
checkpoint and recovery correctness" and names that entry as its source. What
this contract commits, and the words of a row's judge, stand in the entry of
2027-01-01 under "What is committed" there.

Limit: 18 paths stand in both lists. Eight are the judge's and the toolchain's:
`.cargo/`, `.github/workflows/agent-checks.yml`, `Cargo.lock`, `Cargo.toml`,
`crates/kestrike-tools/src/tools/verify_receipts.rs`,
`crates/kestrike-tools/src/verify_receipts/`, `scripts/rust-lane.sh` and
`scripts/tool.sh`. Ten are under `crates/kestrike/src/`: `net/put.rs`,
`net/put_tests.rs`, `storage/publication_tests.rs`, `storage/record/header.rs`,
`storage/release.rs`, `storage/volume/authority_tests.rs`,
`storage/volume/suffix_sim_tests.rs`, `storage/volume/tick.rs`,
`storage/volume/write.rs` and `storage/writable_tests.rs`. A change of one of
the 18 still ends the credits of both ledgers.

Limit: no check holds the table to the code. The list holds the files that
five readings and a program found, and it is not proven complete. The program
follows names from each test through the test modules of the crate. It reads no
types, so it can name a file that a test does not run and miss one that it does.
It does not follow a test helper that stands inside a product file. Those were
found in two steps. In a scratch copy each function of a product file that a
test build alone holds and that can take the mark was marked as deprecated, and
the compiler gave the lines that use one. Then the tests and controls of the
rows ran with their lines counted, and the count gave the lines that ran for
each row. A product file is a helper of a row where a line of test code is in
both. A method of a trait's impl takes no mark: of those that ran, the one that
a test calls, in `failover/rollout/gate.rs`, was added by hand. Left out are the
hooks that product code alone calls, test-only constants, types and statics,
and the lane `loom`, whose two rows over one test were read by hand. Nor does
the program follow
product code: a product file beyond a row's statement, mutant and `code` is not
followed for that row, and where it stands in the list through another row, a
change of it opens the whole ledger.
A file that a row rests on and the list lacks is a gap to add, with its row, and
a credit says what ran at its own commit.

Left out by name are `scripts/test-inventory.json`,
`scripts/test-registry.json` and `verification/atomics/census.json`, which the
row judge reads: a later change of a row's own entry there opens nothing by
itself. Each record of the lane `long-run` that the row selects or assumes is
the exception: with a base, `admit` compares the inventory's entry of that lane,
its shared fields and the rows that hold a test of the record or of its
controls, and refuses a change of them under a credit.
