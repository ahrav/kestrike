# 2026-12-31. The selector refuses a Loom-only test in every list outside Loom

`bash scripts/tool.sh select-tests check` refuses a test of the kernel
library that the Loom build alone compiles in each source that a lane outside
Loom reads. Two rules of `crates/kestrike-tools/src/selector/check.rs` divide
the sources:

- The set `outside` of `Placed` covers the names that the check reads as
  placed in the library's target: every source of that union but the
  inventory's `loom` entries and the orderings record's entries of the lane
  `loom`.
- `library_lists` covers the library's required tests and modules and its
  required ASan tests in `scripts/test-inventory.json`, and `bound_rows` the
  rows of `scripts/test-registry.json` of the target `kestrike` under another
  configuration than `ordinary`, today `miri` and `asan`.

A required module is refused only where no ordinary keeper builds a test
below it. The inventory's `loom` entries stay free to name a Loom-only test,
and so does a registry row under `loom`, which names its module as its target:
the inventory's load refuses one that names `kestrike`, ahead of every rule.

This replaces one statement of the entry of 2026-12-21 in
[Decisions](../DECISIONS.md) that opens "`bash scripts/tool.sh select-tests
check` judges each path": that the library's required tests and modules and
the registry's rows of another build than `ordinary` "are held by rules of
their own, which ask whether another target builds a name and not which build
compiles it". The rules are still their own, and they now ask both.

Reason: `storage::credit_model::two_returns_are_conserved_and_never_hidden`
passed the check as a required ASan test, although
`crates/kestrike/src/storage/mod.rs` declares `credit_model` under
`#[cfg(all(test, loom))]` alone. A lane that requires such a test cannot run
it. Both functions ask `Split::built`, which already says what a lane outside
Loom builds, so no second list of Loom-only files stands.

The two lists and the rows do not join `outside`. A name in that set answers
for its keeper as a test that a lane runs, and a listing is no run.
