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
piece is no name. A byte string whose escapes name bytes above 0x7f has
no value as a string: it is searched as it is written, a limit.

**The replay constant is credited as the replay runs it.** The entry of
the same day on the constant credits a literal whose value is one test
path. The literal now also has to end the declaration, so a call behind
it, as `.split_at(1).1`, leaves the path unread; and the name has to be
an ignored test's, since the replay's command passes `--ignored`.

**A fault that several rules return is one line.** Four rules read the
same placement sources, and a failed read printed four equal lines.

**A filter that opens no test of its command's targets is refused.** The
entry of 2026-12-21 says that "any other filter that ends inside a
module's name is judged by its text, since the lists name no module that
a target builds", and its fifth limit says that a filter above a keeper
counts as built by its tree's own target, "as `storage::gate::` does on a
command of `storage_unit` alone". This paragraph replaces both. Reason:
such a line passes and runs nothing.

The source is the kernel crate's own text. `opened` follows the `mod`
items from a tree's `mod.rs` down along the filter, and the trees' lists
give each test's target by its name. A committed listing of each target
was weighed and not taken: a build alone makes one, and a second rule
would have to hold it fresh. The check asks the question of a filter that
a command or a declaration explains and that the lists place, for each of
the command's targets that the lists name. There are three answers:

- One of these targets builds a test that the filter opens: the filter
  stands.
- None does, and every module at or below the filter was read whole: the
  filter is refused with the targets asked, and it answers for no keeper.
- None was seen, and a form at or below the filter was left unread: the
  filter keeps the judgment by its text.

The third answer is a limit. Of the 16,171 tests that the four targets
list for `storage`, its three inner trees and `host` on 64-bit Arm Linux,
the walk leaves 760 unread: 392 below 19 `mod` items under attributes
outside the check's three lists, 334 in 41 scopes that hold a macro call
whose expansion can make a test, and 34 whose `fn` stands under a `cfg`
or a `cfg_attr`. Of 1,185 module filters with a test in their target, 58
have no test that the walk reads. No rule asks whether the test exists
whose whole name a command or a declaration of the lane script gives, and
a filter on several targets passes where one of them builds a test that
it opens.

**A lane line that can leave its named test unrun earns no credit.** Four
forms did, with every lane green:

- a command behind a `#` that Bash can take for a comment's start and that
  the reader keeps as code, as in `seen[0]=1 # cargo test ...`: the
  command and its names are read ahead of that `#` alone;
- a filter beside a `--skip` on a command of the kernel package without
  `--exact`. The entry of 2026-12-21 refused such a command only where the
  skip's value "is held in the name closed with `::`"; a skip can leave
  out each test that the filter opens. The ThreadSanitizer lane of
  `scripts/rust-lane.sh` hands such a line its filters through the
  declaration `TSAN_FILTERS`, which keeps its credit, since
  `select-tests sections` (`crates/kestrike-tools/src/selector/sections.rs`)
  refuses a run that passed no test of a filter, and the lane then ends
  red;
- a path in a declaration of the lane script's tests in the form of a
  documentation case's entry, as `"x.rs - PATH:1"`: the lane hands on the
  entry's text, which is no test's name;
- a required module of the library below which the Loom build alone keeps
  tests, as `storage::readiness`.

Limits, each weighed against that measure. The check takes a `--test`
value or a feature that the package does not have, and Cargo then ends the
lane red ahead of any test. It refuses three forms that would run a test,
and names each: a filter that a test's name holds and does not open, the
bare module of a tree of `cell_unit` on the library's target with
`--ignored`, and a `#[path]` in an inline module whose name is a tree's,
in a file that its own name mounts.

**A filter that is an inner tree's module whole goes to that tree.** So
`storage::device::spdk::hardware_tests::cell` is refused by the name of
its own tree and answers for no keeper of `storage`. On the library's
target alone it stays refused, as the same filter closed with `::` is.

**The module of a keeper that the Loom build alone compiles takes the
sentence of that build in both spellings.** `storage::credit_model` on a
command of the library's target was refused as a test that builds in
`storage_unit`, which builds none there; with its closing `::` it was
refused as one of the Loom build. The sentence of the entry of 2026-12-21
stands, "A keeper that the Loom build alone compiles builds in no target
of a lane outside Loom.", and it holds for the open spelling as well.

**Four more forms end the reader's comments on their line.** `shell_code`
takes no `#` for a comment behind a group of an extended pattern, as in
`[[ $mode == @(--doc|#) ]] || step ...`; behind a backquote outside single
quotes; behind a quote that opens or closes between `${` and its `}`; and
behind a subscript, as in `seen[a #b]=1; step ...`. Reason: Bash takes such
a `#` as text or as part of a command of its own, and the reader lost the
path that the step hands on. The decision of the same day on the
documentation path names the forms that did so ahead of these. A path of a
real comment behind one of them is read as well.
