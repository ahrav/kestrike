`regression_gap` of `scripts/verify-receipts.py` credits a test ID of
`fix.regression` only where some test build meets every `cfg` on one way to
the test together: the inner attributes that open each scope from the crate
root's on, the attributes of each `mod` item passed, and the test's own. The
predicates are parsed (`all`, `any`, `not`, an option, a key-value pair,
`true`, `false`) with their tokens read as rustc 1.99.0 reads them, a string
with its escapes, a raw string and a raw identifier included, and the walk
asks whether some choice of the options and pairs they name makes all of them
hold, beside `test`, which every build that keeps a `#[test]` fn holds, and
with one value at most of `panic`, `target_abi`, `target_arch`,
`target_endian`, `target_env`, `target_os`, `target_pointer_width` and
`target_vendor`. The choice is free otherwise. A predicate that does
not parse, and a way with more than 16 names to choose among, refuse the ID by
their text. `cfg_holds` of `scripts/test-select-tests.py` reads its predicates
with the same parser and keeps its own table of what the workspace lane's
build holds. This entry amends
`docs/decisions/2026-12-06-0552-the-shared-walk-and-the-subject-lists-read-six-more-shapes-as-rustc-does.md`
in its sentence on conditions: the walk no longer credits a test under
conditions that no build meets together. It credits still what only knowledge
of a build refutes: a feature that no manifest declares, an option that only
another target's build sets, the words of a `cfg` inside a `cfg_attr`, a
`cfg` other than `cfg(any())` and `cfg(false)` on the `include!` call that
brings an item in, and a macro that drops a test. Reason: cargo prints no ID of a test that no build compiles, so such an
ID is no regression test, and the forms that compare the texts of two
attributes refuse the plain negation and credit the same negation inside
`all`, on a block, as an inner attribute or as two values of one key. The
walk refuses what it cannot weigh because it grants credit and rustc refuses
such a predicate too. Two values of a target key count as unmet because rustc
refuses a `--cfg` flag that sets one beside the target's own, under a lint
that denies by default. One parser stays in the repository, so the walk and
the lane's evaluator cannot read one predicate two ways.
