# 2026-12-31. `select-tests check` refuses a mount and a filter that it cannot place

`bash scripts/tool.sh select-tests check` gives a test's target by the
test's name and the trees' lists. Each rule below refuses a form whose
target that name does not give. The rules stand in
`crates/kestrike-tools/src/selector/check.rs`. The entries of
2026-12-21 and 2026-12-28 under "Tests" in
[Decisions](../DECISIONS.md) stay as written; each paragraph quotes the
words it replaces there.

**A `#[path]` that enters a tree from outside it is refused for each tree
that the lists judge.** The trees are `failover`, `host`, `net`,
`storage` and the three trees of `cell_unit`, which count as trees of
their own inside `storage`. The entry of 2026-12-28 that opens "The
declaration of a test module whose tests one unit target keeps" refused
"a `#[path]` that leads into `net` from outside it or into `src`
itself". Reason: a test's name opens with the tree that declares its
module, so a file of `failover` that keeps its tests in the library's
target, mounted from `host/mod.rs`, read as a test of `failover_unit`.
The rule asks which trees the two files stand in and does not ask
whether the mounted file defines a `unit_test!`: a tree that needs a
file of another declares it by a plain name in its own tree and imports
it. The crate's one `path` that leaves its tree enters none and passes.
A pass says nothing on a file that one tree mounts twice. The receipt
verifier's admission does not ask this rule.

**A string literal of the keyops driver is searched by its value.** The
entry of 2026-12-21 that opens "`bash scripts/tool.sh select-tests check`
judges each path" reads "each string literal of the keyops driver" in
its source spelling. A name written with an escape or over a continued
line was then missed or read in part. `cfg_value` of
`crates/kestrike-tools/src/control_text/cfg.rs` reads the value, the one
decoder of a Rust string in the crate. A `concat!` of literals in the
driver is a fault that names its line: the check joins no pieces, and a
piece is no name.

**A fault that several rules return is one line.** Four rules read the
same placement sources, and a failed read printed four equal lines.
