# AGENTS.md

Rust workspace, edition 2024. The main crate, `crates/kestrike`, implements
Kestrike, a hardware-oriented cache whose objects live on an EBS-backed
block device.

- Never stash or discard working changes. Preserve concurrent user edits.
- Before changing Rust code, read `docs/agents/code-style.md` and
  `docs/agents/design.md`. Search for existing functionality before
  adding types or helpers. Name the safety invariant each protocol change preserves.
- After Rust changes, run
  `git ls-files -z --cached --others --exclude-standard '*.rs' | xargs -0 rustfmt && cargo check --workspace && cargo clippy --workspace --all-targets -- -D warnings`,
  then only the tests for the changed code and `/doc-rigor`. Select tests by
  the crate and module touched, for example
  `cargo test -p kestrike --lib -- storage::` and then
  `cargo test -p kestrike --test storage_unit -- storage::` for a change under
  `crates/kestrike/src/storage/` (a change under `net/` or `failover/` runs
  `--test net_unit` or `--test failover_unit` beside `--lib`, and a change
  under `host/` runs `--test failover_unit`, since the library's target builds no test of `host`; an edit of
  `host/gate.rs` or `host/mod.rs` adds `--lib -- gates_closed_tests::`; both commands hold their cases on
  64-bit Linux alone, so a writer on another host runs them on a Linux host on the same tree; an edit under
  `host/` that changes text a case of another target asserts runs that case too, as
  `gates_closed_tests` reads each source of the crate for a gate's construction and the lab cfg's name, the
  owner cases of the gated hardware tests, which build in `cell_unit`, include `host/incarnation.rs`, a case of
  `bind::authority_tests` reads `host/fencer.rs` and the simulation's source guard
  `sim::chaos_guard_tests` reads each source of the crate for a `chaos!` call and for a nonblocking
  attempt, of which its table of declined attempts names one in `host/link.rs` and one in
  `host/lane.rs`; and a change under the trees `batch`, `cell` or `gated` of
  `storage/device/spdk/hardware_tests/` runs `--test cell_unit` beside `--lib`), and add the tests of any module whose
  callers the change reaches. Run `cargo test --workspace` only when a change
  crosses crate boundaries, edits a trait, type or config that every module
  consumes, or alters the test harness itself, and state that reason before
  running it. Every other change, a merge that touches many files included,
  runs the selected modules' tests and leaves the full run to CI. For
  multi-file changes, run `cargo check -p <crate>` on the package you are
  editing while you work, and run `cargo check --workspace` at each coherent
  checkpoint: before you ask for review, before integration, and immediately
  after a change to an interface, a type, a config, a build script or a
  dependency that other crates or modules consume.
- Prefix the `cargo check`, `cargo clippy` and `cargo test` commands of the
  rule above with
  `CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only`,
  two profile values `scripts/rust-lane.sh` gives the `workspace` lane; debug
  assertions and overflow checks stay on. The library and simulation tests
  then run several times faster, and a change of the values rebuilds the
  affected artifacts. Put the values on those commands only and do not export
  them for the shell: the hardware lane, the tool `reproduce-test`,
  the tool `scan-barriers` and `campaign sim archive` read or record the
  environment they are given. To reproduce a CI failure use the failing lane's
  own recipe (`docs/agents/ci.md`), and use the plain dev profile when
  debugging needs full symbols.
- Before pushing changes to the test inventory, test registry, test selector
  (`crates/kestrike-tools/src/selector/`), obligation catalog, its list of control-less records
  (`verification/control-less.json`), intake register (`verification/intake/`), or
  the receipt verifier (`crates/kestrike-tools/src/verify_receipts/`), run
  `bash scripts/tool.sh select-tests check` and
  `bash scripts/tool.sh verify-receipts admit`. Both must pass; Cargo checks do
  not exercise these contracts. The obligation catalog,
  `verification/obligations.json`, stands in one form: its records in the byte
  order of their ids, each member and each item on a line of its own with two
  spaces a level, a record's members in the order the record holds them, each
  code point above U+007E as an escape, and one final line feed. It holds
  texts, lists, maps, `true`, `false` and `null`, and no number. After a
  change to the catalog, or a merge that touched it, run `check` on the
  changed file first. `check` holds the order and the layout byte for byte:
  it names the first record out of order or the first line that differs, and
  its refusal prints one line of `jq`,
  `LC_ALL=C jq --indent 2 -a '.records |= sort_by(.id)' verification/obligations.json`.
  Run that line only where the refusal of that same file prints it: write its
  output into a separate new file that takes the catalog's place once `jq` has
  exited 0, never onto its own input and with no option that sorts keys, and
  run `check` again behind the replacement. Where `check` refuses a value
  with no line (a member that a record holds twice, a number, or a lone
  surrogate), repair it by hand in the changed text and run no `jq` on it:
  `jq` keeps the last of two members of one name and exits 0. Beyond such a
  repair, lay no part of the file out by hand.
  Run `check` as well before pushing a change
  to a case `id` or a package's `case` of `scripts/hardware-profiles.json`,
  or to a module of `storage`, `failover`, `host` or `net` that defines its own
  `unit_test!`, or to a `mod` item, an inner attribute or a `#[path]` of a
  file between the `mod.rs` of one of those four and such a module, or to
  a line of `scripts/rust-lane.sh` or a string of
  `crates/kestrike-tools/src/quint_check/keyops.rs` that names a test of
  `storage` or a path of `host`. `check` holds each such case under `storage::` to the
  library's test target, holds the modules of `storage`, of `failover`, of `host` and of the
  three trees of `cell_unit` below `storage/device/spdk/hardware_tests/`
  that define their own `unit_test!` to its lists of them, holds `host` to
  `failover_unit` by the one `unit_test!` of its `mod.rs`, with no module
  that defines its own, refuses a name of `storage` that `storage_unit` or
  `cell_unit` builds and each path of `host` in a line of the lane script outside its
  comment (a documentation case's filter behind `--doc` and a counted entry of
  the lane's list of documentation cases are read as none) and in a string of
  the keyops driver, and requires in
  the inventory's entries of `storage_unit`, `failover_unit`, `net_unit` and `cell_unit`
  each test of that target a `workspace` record cites; the pre-push hook
  starts it for a change at or under
  `crates/kestrike-tools/src/quint_check/`, the keyops driver's directory,
  and for none of the other changes.
  `check` and `admit` run on Linux alone: from another host,
  run them on a Linux host before the push. `check` runs the selector's rules and none of
  its library's cases, which compare the inventory with the sources: after a
  change to the inventory or under `crates/kestrike-tools/src/selector/`, also
  run
  `CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only cargo test -p kestrike-tools --lib -- selector::`.
  While editing qualified inventory rows,
  get quick sample-line feedback with
  `bash scripts/tool.sh select-tests samples`, which refuses a row with no
  lines in `crates/kestrike-tools/src/selector/samples.json`;
  this does not replace the full check before pushing. `admit` compares no
  base list, so review reports a pull request that adds an entry to
  `verification/control-less.json`, as
  [the lane evidence rules](docs/agents/ci.md#lane-evidence-and-flaky-tests)
  state. After a change to an `invariant` of the catalog, name the base:
  `bash scripts/tool.sh verify-receipts admit --base origin/main` refuses a
  changed `invariant` that no new `contract-change` row names, as
  [the intake rules](docs/agents/ci.md#intake) state.
- Before pushing a change to a verification ledger or the formal ledger, to
  the `project.yaml` beside a verification ledger or a file under its
  `frozen_paths`, to the list of ledgers `verification/ledgers.txt`, to the
  record file of a formal property (`records/properties/<id>.json` beside its
  ledger), or to an obligation record a ledger's entry names, a file at a
  path of a formal target or the Quint lane's
  `verification/quint/expected.json`, run
  `bash scripts/tool.sh verify-receipts admit --base origin/main`. With no
  `--ledger` it reads each ledger the list names, one path a line, and none
  while the list is empty; `--ledger <path>`, once for each, names the
  ledgers it reads in the list's place, as for a ledger the list lacks yet.
  A run that names its ledgers reads those alone and holds the list to no
  base, and no run reads a ledger that neither the list nor the command
  names: a change that adds a ledger adds its path to the list in the same
  change, and the author's run for it is the one with no `--ledger`. A
  ledger whose path a later change adds to the list enters with that change,
  whatever file the base holds there: each of its rows reads `open` and each
  lane-backed property `unchecked`, or the change is refused.
  `bash scripts/tool.sh verify-receipts -h` states what the two kinds of
  ledger hold. The pointer rule refuses, by name, an entry whose link to a
  record of `verification/obligations.json` does not resolve, a held status
  of a lane-backed formal property without its target's bounds text, its
  record file, its check at a commit the head reaches and, among its record's
  tests, a `tlc` case that the Quint runner lists as expecting `ok` with no
  mutation and no recipe, and with no step or with a step of which the
  listing's member `stepped` states no scripted turn, the model's whole
  `step`, the model's own `init`, unreduced inputs and a depth pinned at the
  bound plus one (the rule reads that declaration and no
  run of the lane), or over a case of its record that the lane withholds
  from credit, that the Quint runner does not list or
  whose expected outcome is not the entry the lane pins for it, a
  row that reads `credited` over such a case of a `quint` record, a held
  property one of whose
  compared items differs from that commit's, a held property that a case
  under a step alone earns where a file of the Quint runner that states
  that case's step, by the table the rule holds for the case's family, is
  no file at that commit or in the working tree or differs between the
  two, a ledger the base holds and the
  head lacks, and a line the base's list holds and the head's lacks. A
  commit the head reaches is one its history holds: a commit of the change's
  own branch is one, and stays one on `main` where the change lands as one
  merge commit, as the decision under "Landing" in `docs/DECISIONS.md` has
  it. A landing that makes the branch's commits again, a rebase or a squash,
  leaves the check's commit out of `main`'s history, and the same tree is
  then refused with `ledger-held`. Against
  the merge base it also refuses a change under a standing credit: a
  `credited` row of which a member other than its `status` or an item of its
  record differs, unless the head's row reads `open`; a row that comes to
  read `credited` where its record, or the expected outcome or the block of a
  case that record names, differs; a changed item under a `held-bounded`
  property
  that links its record, unless the head resets it to `unchecked` or brings a
  check at another commit; a row that reads `credited` where a file under the
  base's `frozen_paths` is not held as the base holds it (a tracked file that
  differs by Git's comparison, or by its bytes or its execute bit against
  the base's entry, whatever a filter or a conversion of line endings makes
  of them, a link to another target than the base's, a file or a link
  the base lists under a name the rule reads as no path (no UTF-8, a control
  character, a `.git` part, more than 4,096 bytes), a file Git
  does not track, a submodule's entry, a file the index
  marks as unchanged, skipped or unmerged), where the head's list lacks an
  entry of the base's as it is written, or where the base's `project.yaml`
  gives no list to compare, which a repair of the head's file does not lift;
  a ledger that comes to hold the other kind of entries over an
  entry under a credit; a row or a lane-backed property that enters above
  `open` or `unchecked`; and a status that rises beside another edit of an
  entry of a ledger the run reads. A property with no link is the formal
  validator's where its `intent.ref` does not name the catalog and its `check`
  has no lane's form; one that does either is refused. A verification ledger
  is read with the `project.yaml` beside
  it, whose `frozen_paths` both of the list's readers must give alike (a
  line of the list that holds white space other than a space, and an item
  that is a dash alone, are among the forms refused), and
  with each project file that a row's judge names with `--project`, whatever
  the row's status: a named file whose list the rule cannot read is refused
  as `ledger-project`, by the file's name. The
  comparison of frozen paths reads the `project.yaml` beside the ledger and
  each project file that the judge of a `credited` row names with
  `--project`. A row whose `assumptions` name a record the catalog lacks,
  name one on a row of another strength than `sampled`, or
  are no list of texts, is refused by name, and under a standing credit a
  `credited` row keeps each record its `assumptions` name as the base has
  it. A row whose judge holds an absolute path among its words, as the id
  of a record or of a row that opens with `/` or holds a `/` behind a `:`,
  is refused by name, and so is a row of exact tests of a `lib` for whose
  package `scripts/test-inventory.json` lists no target of its own:
  the command `row` gives no verdict on either. The rule holds no row to
  that command's checks of its statement and its mutant: a row with no
  statement path, or whose mutant lacks a member, holds an old or a new text
  of two lines or states its expected text as no text, passes the
  admission, and `row` ends on it at exit 2 with no receipt. The
  hosted admission step runs `admit` with a base and no
  `--ledger` on every pull request of this repository and every push to
  `main`, so it reads the listed ledgers. The pre-push hook starts the
  admission for no change to a ledger or to the list alone, so run it
  yourself.
- Judge a row of a verification ledger with
  `bash scripts/tool.sh verify-receipts row`, the tree's one row judge, and
  add no second one: a further lane is one arm of that command. Its words
  are the row's own `judge`: `--ledger <path> [--project <path>] --row <id>
  --job <lane>`, then `--module <module>` for the jobs `loom`, `genmc`,
  `kani` and `tlc`, whose records and receipts a module keys, and for no
  other job, and a selection, `--record <record id>` or, for the
  `workspace` lane, `--package <package> --target <target>` with
  `--test <test id>` once or more. The module's word amends the clause of
  the verification contract's specification by which a judge string keeps
  its form: the judge of a keyed job names its record's own module, and the
  judge of any other job names none. `row` refuses a keyed job with no
  module or an empty one, another job with a module and a second `--module`
  at exit 2 with no receipt, and hands the module to the read-only path of
  `credit`; `admit` refuses a row whose judge's module misfits its job or
  is not its record's own. No arm of `row` serves a keyed job, so `row`
  ends on a row of one at exit 2, and `admit` reads no link of a row to a
  record of one. `row` reads the lane run whose evidence
  directory `EVIDENCE` names, with the receipt the lane's receipt step saved
  there, through the read-only path of `credit`; with no `EVIDENCE` it runs
  the lane's own recipe in a clean scratch copy of `HEAD`, which takes the
  lane's whole time. A scratch copy stands under `TMPDIR`, which names a
  directory that the caller alone controls: one that another user owns or
  can write, a plain `/tmp` among them, is exit 2. Every run, one on a stored
  lane run among them, stages the files of the admission's census under
  `TMPDIR`, or `/tmp` where it names none: a `TMPDIR` inside the tree, its
  Git directories or the evidence, or one at or under a directory that
  a user other than the caller and root owns, or that its group or others
  can write with no sticky bit, is exit 2. The recipe takes the
  lane's pins that are values from the judged commit's workflow, over what
  the caller's environment holds under their names: the toolchains `STABLE`
  and `NIGHTLY`, and `SPDK_VERSION`, `DPDK_VERSION`, `SPDK_COMMIT` and
  `DPDK_COMMIT` of the native install; a workflow that states one of them in
  no form the reader takes is exit 2, and so is one whose top-level `env`
  block holds a line that is neither blank, a comment nor an entry at two
  spaces of a name and one value (bare with no `#`, in single quotes, or in
  double quotes with no backslash), one that states a value bare where YAML
  reads a number, a boolean, a null, a block, an alias, an anchor or a tag,
  and one in which a line behind `jobs:` names one of them, another
  toolchain pin or `RUSTUP_TOOLCHAIN` as a key; the one line
  `RUSTUP_TOOLCHAIN: ${{ env.STABLE }}` passes by its exact text. The pins
  that are places of a host stay
  the caller's: `SPDK_PKG_CONFIG_PATH`, `RUSTUP_HOME` and `CARGO_HOME`. It exits 0 for a credited row, 1 for a mismatch, 3 for
  an incomplete run and 2 for a tool failure. Every run records a signal
  that reaches the command behind the admission and its reading of the
  project file: a run that a signal interrupts there is an incomplete one,
  but for a signal that
  ends a Git child of a scratch copy, which is exit 2; where its closing
  comparison of the checkout then
  fails, as under a signal that also ends that comparison's Git, it is exit
  3 still and writes no receipt. Ahead of that point a signal ends the
  command as it ends
  any process. `--receipt FILE` names the one
  file it writes, outside the tree and in a directory that the caller alone
  controls, by the rule of `TMPDIR`: a receipt in or below a directory that
  another user owns or can write is exit 2, and so is a receipt whose
  directory, at the run's end, no longer stands where the run checked it: a
  directory that was moved, with a link left at its old name, takes no
  receipt. `--mutant` first judges the same
  evidence live, then applies the row's
  one-line mutant in a scratch copy and reruns the selection's tests through
  `reproduce-test`: exit 1 is then the row's own check rejecting the mutant
  with the row's expected text, and exit 0 a surviving mutant. A rejection's
  detail, which its receipt's key holds, is `<test id> FAILED: <mutant.expect>`,
  the row's expected text as the ledger states it; the line of the failed
  test's output that holds the text stands in the run's report, as `said`, and
  on standard error, and in no receipt, so cite that line from the report. A rerun builds
  its target over the workspace's packages, as the lane's
  `cargo test --locked --workspace` does, so its test executable holds each
  package with the features that the workspace's members ask of it, and it
  runs the test executable of the test's own package and target: a build
  that names no one such executable is exit 2. A rerun holds
  `KESTRIKE_REQUIRE_BODY=1`, under which a case whose body cannot run on
  the host fails, so such a case gives no verdict. The head, the
  evidence and each scratch copy name one commit, the checkout holds no
  tracked change, and the ledger, the project file and the row's two files
  are read as that commit holds them. The judged commit holds the root
  manifest, the lock file, the census's declaration and the lane's declared
  inputs as regular files. The admission runs on the checkout and reads the
  sources of each package there, so a checkout that holds an entry Git does
  not track, an ignored one among them, under `crates/<name>/src`, or at
  that directory's name, at the package's or at `crates`, is exit 2: commit
  the entry or take it out of the checkout. An untracked entry elsewhere
  refuses nothing. A judged commit that lists a link whose target is
  absolute, passes above the top or names no regular file or directory of
  that commit is exit 2 as well: a copy holds a link by its text and not by
  what it leads to. An exact test is held to an `ok`
  outcome in the lane's receipt and under the judge's own target in the
  lane's run, which the command reads of the judged commit from Cargo's
  metadata: `lib` is the package's library, whatever its name, and every
  other word the package's target of that literal name. A name that passed
  in another target credits no row, and a target that the judged commit's
  package does not hold, or whose test executable's name a second tested
  target of the package bears, or a tested target of another package of the
  judged commit's workspace, or that `scripts/test-inventory.json` does
  not list for the package, or lists for another as well, is exit 2. A run
  of exact tests, stored or live, reads those targets in a scratch copy of
  `HEAD`, so it needs `cargo` on the search path and a `TMPDIR` as a run
  from a clean tree does. The mutant
  run takes a test by its package and target, the library as `lib` or an
  integration test of the package: a target of another kind, a binary's
  among them, is exit 2 ahead of the lane's judgment. A record's test is
  rerun in the one tested target of its package whose test executable bears
  the name that the inventory lists the test under, which the mutant run
  reads from Cargo's metadata as well: a name that no tested target of the
  package bears, or more than one, is exit 2 ahead of the lane's judgment.
  A run removes its
  scratch copies; a run the
  system kills leaves `verify-receipts-row-*` under `TMPDIR`, which
  `git worktree remove --force --force <directory>/tree` and the directory's
  removal clear. `bash scripts/tool.sh verify-receipts -h` states the
  command.
- Before pushing changes to `verification/verus/inventory.json` or any source
  file it names, run `bash scripts/tool.sh judge-verus reconcile`. Resolve stale
  source digests or trust declarations before pushing; do not weaken the
  inventory to make reconciliation pass. With
  `git config --local core.hooksPath .githooks`, the pre-push hook starts the
  tool `pre-push-checks`, which runs these checks on the pushed commits; see
  [the pre-push checks](docs/agents/ci.md#pre-push-checks). The hook starts its
  tools through the launcher, which builds on Linux alone: on a host without
  `/proc`, macOS among them, the hook refuses the push, so run the command and
  push on a Linux host.
- Before pushing a change under `chaos/`, the validator, harness or judge libraries
  (`crates/kestrike-tools/src/chaos_contract/`, `crates/kestrike-tools/src/chaos_judges/`,
  `crates/kestrike-tools/src/chaos_harness/`), or to an input of the harness or judge build digest, run
  `bash scripts/tool.sh chaos-validate-contract chaos/ledger.json --root . --project chaos/project.yaml --receipts chaos/receipts --check-claim chaos/READINESS.md`.
  A pass prints nothing and exits 0. At a tip with a contract, shared inputs are the
  tools crate's sources and build inputs and the files in the harness and judge digests, including the launcher, manifests, lockfile,
  Cargo configuration, toolchain file and workflow pin, the ledger and project, the checked claim `chaos/READINESS.md`, and
  run, receipt and fixture data under `chaos/runs/`, `chaos/receipts/`, `chaos/tests/`,
  `crates/kestrike-tools/tests/chaos_recorded/` and `crates/kestrike-tools/tests/chaos_contract_streams/`,
  the four supervisor tables below, and all paths covered by `frozen_paths` in that tip's `chaos/project.yaml`. After a change to
  any shared input, run the validator where the tip holds the ledger and
  `cargo test -p kestrike-tools --lib -- chaos_` where it holds the judges' library.
  For a change under `chaos/` at a tip that holds the ledger, also run `bash scripts/tool.sh chaos-receipt-replay`,
  which runs each run receipt's judge again on its evidence, compares the
  receipt it writes with the stored one and must exit 0. It runs on Linux
  alone; from another host, run it on a Linux host on the same tree.
  After a change to the ledger, the project file or a
  receipt, render the claim again as
  [the chaos guide](docs/agents/chaos.md#the-readiness-claim) shows: into a
  new file that `mktemp` makes in `chaos/`, which `chmod 644` and
  `mv -T` then put in place of `chaos/READINESS.md` once the validator exits 0.
  After a change under `crates/kestrike-tools/src/chaos_contract/`,
  `crates/kestrike-tools/src/chaos_harness/`,
  `crates/kestrike-tools/src/chaos_judges/` or `chaos/receipts/`, to
  `chaos/ledger.json`, `chaos/project.yaml`, `chaos/approval-policy.md` or
  `chaos/READINESS.md`, the validator, scenario or probe tool root, or to
  `crates/campaign-supervisor/src/campaign/calibration/controls.rs`,
  `crates/campaign-supervisor/src/campaign/seeds/required.rs`,
  `crates/campaign-supervisor/src/campaign/seeds.rs` or
  `crates/campaign-supervisor/src/protocol/summary.rs`, also run
  `cargo test -p kestrike-tools --lib -- chaos_`, the cases of the chaos
  libraries, which hold the judges' copies of the supervisor's tables to those
  four files.
  With `git config --local core.hooksPath .githooks`, the pre-push hook runs
  three rows on the pushed tips that need them: the contract check
  (`bash scripts/tool.sh chaos-validate-contract` with the arguments above)
  and, on Linux alone, the receipt replay
  (`bash scripts/tool.sh chaos-receipt-replay`) and the judges' row
  (`cargo test --locked --package kestrike-tools --lib -- chaos_`). No CI job
  runs those three rows. For each ref that selects the contract check or the
  judges' row, the hook runs the same row at the ref's base (the remote's
  reported commit, or the origin/main merge base for a new ref) and compares
  the two results. A validator finding that the base's output lacks refuses
  the push. A chaos case that fails at the tip refuses the push as new only
  where the base's report names the same case as passed; where the base's
  report names it as failed, the failure passes the comparison. A failing case
  that the base ignored or did not run leaves the comparison incomplete, and
  an incomplete comparison refuses the push, as does a missing base or a
  report from either side that is cut short. See
  [the pre-push checks](docs/agents/ci.md#pre-push-checks).
  The row runs at a base that the tip's history holds and whose tree holds
  the row's marker file wherever the tip's tree holds it; against any other
  base every finding at the tip is new and a failing case leaves the
  comparison incomplete. The same holds for the contract check against a
  base whose tree holds the ledger and no entry at the validator's tool
  root, a commit older than the validator.
  The Linux integration case
  `chaos_recorded::whole::the_built_harness_gives_each_recorded_whole_run_under_a_delegated_cgroup`
  is not a hook row. It runs in `cargo test -p kestrike-tools --test tools`,
  a test target of CI's workspace suite. It starts the built harness through a
  copy of the launcher with stand-ins for `rustup`, Cargo and rustc, and needs
  a user service manager that grants
  `systemd-run --user --scope -p Delegate=yes`. A real launcher build needs
  `rustup` and the workflow's pinned toolchain.
- Before pushing a change to `verification/models/links.json`, a model it
  enrolls, a file one of its rows names or the tools crate's
  library sources under `crates/kestrike-tools/src/`, run
  `bash scripts/tool.sh model-links check`. After a change to the links module
  under `crates/kestrike-tools/src/links/`, its unit cases in
  `crates/kestrike-tools/src/links_tests.rs`, the tool root
  `crates/kestrike-tools/src/tools/model_links/` or the cases under
  `crates/kestrike-tools/tests/links/` and `crates/kestrike-tools/tests/model_links/`,
  run `cargo test -p kestrike-tools --lib --test tools -- links:: model_links::`.
  The pre-push hook runs both on the pushed tips that need them; in a clone
  without the hook, run them yourself. On a host without `/proc`, macOS among
  them, the hook refuses the push, so run
  `bash scripts/tool.sh model-links check` and the cases' command, and push, on
  a Linux host.
  When the check reports a changed item,
  read the item and the row, update the row when the pairing changed, and only
  then record the digest it prints. Before you cite a pass as evidence, read
  `bash scripts/tool.sh model-links -h`, which states what a pass shows and what
  it leaves unchecked.
- Before pushing a change to the game-day judge's Rust modules under
  `crates/kestrike-tools/src/gameday/`, its tool root, its cases, a file under
  `scripts/gameday-fixtures/` or another file they read
  ([the pre-push checks](docs/agents/ci.md#pre-push-checks) list them), run
  `cargo test -p kestrike-tools --lib --test tools -- gameday:: gameday_judge::`.
  The pre-push hook runs those cases on the pushed tips that need them; the
  `workspace` job runs them with every case of the crate once its workflow is
  enabled, and no CI job runs them until then.
- Before pushing a change to the host stop controller's Rust modules, its cases,
  a file under `scripts/host-stop-fixtures/` or `scripts/gameday-fixtures/`, or
  another file they read ([the pre-push checks](docs/agents/ci.md#pre-push-checks)
  list them), run
  `cargo test -p kestrike-tools --test tools -- host_stop_controller:: host_stop:: host_stop_checks:: host_stop_support::`.
  The pre-push hook runs those cases on the pushed tips that need them, and the
  `workspace` job runs them with every case of the crate.
- Before pushing a change under
  `crates/kestrike-tools/tests/cell_start_scan/` or
  `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/`, or to
  `crates/kestrike/src/exact_child.rs`, run
  `cargo test --locked -p kestrike-tools --test tools -- cell_start_scan::`.
  The pre-push hook runs those cases on Linux on the pushed tips that need
  them. Where the hook skips them, as on a host other than Linux, and the tip
  holds the cases, run the command on the same tree on Linux before pushing.
- Before pushing a change to the tool `suite-with-selection`, its cases or a
  file they read through the selection judge
  ([the pre-push checks](docs/agents/ci.md#pre-push-checks) list them), run
  `cargo test -p kestrike-tools --test tools -- suite_with_selection::`. The
  pre-push hook runs those cases on the pushed tips that need them.
- Before pushing a change to the step-record checker under
  `crates/kestrike-tools/src/tools/activation_records/`, to its cases and
  fixtures under `crates/kestrike-tools/tests/activation_records/`, or to
  `docs/runbooks/failover/RB-activation.md`, run
  `cargo test -p kestrike-tools --lib --test tools -- activation_records::`.
  Its cases hold the tool `activation-records` to a table of fixture records,
  to a record an agent signed and to a record with a step ahead absent, and
  read the checkout's own runbook, which must mark one step by its Effect
  item and hold none of the constructs the reader takes no runbook with
  (`bash scripts/tool.sh activation-records -h` lists them). After a change
  to `runbook.rs` of that directory, also run
  `cargo test -p kestrike-tools --test tools -- readiness_words readiness_routing readiness_access`:
  the readiness word tables cut a step and a field through its `step_span`
  and `field_span`. No hook row starts either command, and the cases are
  compiled on Linux alone: on another host the commands select no case, so
  run them on a Linux host before the push.
- Before pushing a change to `docs/durability-guarantees.md` or
  `docs/storage-assumptions.md`, run
  `bash scripts/tool.sh record-places pinned`, which must exit 0, and
  `bash scripts/tool.sh record-places moved`.
  [The tool record-places](docs/agents/tools.md#the-tool-record-places)
  states what each reading holds and how a record is brought to a changed
  line. The case `record_places::the_checkout_s_two_records_pass_pinned` of
  the test target `tools` runs `pinned` on the checkout and is compiled on
  Linux alone: on another host, `bash scripts/tool.sh record-places pinned`
  is the check. The `workspace` job's suite holds the case once that job's
  workflow is enabled. No hook row starts either reading.
- Run Miri only where a change touches `unsafe` code in a way the test suite
  cannot otherwise check, or where you judge its evidence worth its cost and
  record the reason in the pull request. A Miri pass over `kestrike` takes many
  minutes; when it is needed, run it after the push, not as a gate before it.
- Never append a comment-lint `allow(...)` override marker. Rewrite or delete
  the comment instead. `.githooks/pre-commit` checks staged additions with
  `scripts/forbid-comment-markers.sh --staged`.
- Never write a reference to a tracker item or a code review into a tracked
  file: an issue, ticket or pull request number, or a link to one. This holds
  for code, comments, documents, records and test fixtures. State what the
  code or the record holds, and name a piece of work by what it delivers.
  The tool `tracker-references` reports each reference; the pre-commit hook
  runs it on each file the index changes and the `tracker-references`
  workflow on the head's tree. See
  [Tracker references](docs/agents/comments.md#tracker-references).

## What gets committed

Apply these rules to every commit and PR.

- Commit only production code and tests that stay. Exploratory code, comparison arms and research plans run on a branch or in a temporary campaign outside
  the repo, and benchmarks, profiling output, research notes and experiment logs stay outside it with them; `docs/DECISIONS.md`, under "What is committed", names the
  records that are none of these. A benchmark enters only as an end-to-end measure that a decision there names with the reason the project cannot do without it,
  with its harness and the baseline it needs. No microbenchmark is committed. A PR lands the selected implementation and its tests, not the candidates or the measurements that chose it.
  The pre-push hook runs the research-artifact scan ([its classes](docs/agents/tools.md#the-research-artifact-scan)) on each commit a pushed tip reaches that
  neither the old tip the destination reports for that ref nor, in a clone whose `origin` is this repository, `origin/main` reaches (in any other clone the
  destination's remote-tracking refs, which can be stale, bound the range in `origin/main`'s place), and refuses a push whose range it cannot bound or that
  holds more than 200 such commits ([the pre-push checks](docs/agents/ci.md#pre-push-checks)); `verification/end-to-end-benchmarks.json` admits an
  end-to-end benchmark with its reason. The scan reads no research note or log; that rule stays the reviewer's.
- Ship one implementation per mechanism. Do not add a fallback, a second
  backend, or a runtime switch between approaches without a specific reason
  recorded in `docs/DECISIONS.md` in the same change. Runtime CPU-feature
  dispatch over a reference path is one mechanism.
- This system chooses performance over simplicity. A change made for
  performance records the figure, its baseline, the host and the workload in
  the pull request or a commit message. A gain recorded that way outranks a
  simpler form, a hand-written or CPU-specific kernel included. A claimed gain
  without that record is unverified. A warm-recovery change also needs the
  measurement frame's PASS receipt; see
  [Hardware and FIS](docs/agents/ci.md#hardware-and-fis).
  While `measurement-frame check` lists an open item, or the frame's judge
  derives no control's outcome from evidence on the platform row a change is
  measured on, a warm-recovery change made for performance, and a diff that
  adds a read, a device command or a suffix pass to a recovery, lands on a
  before-and-after pair (the two commits on the same device kind and workload,
  each restart row with its noise floor) whose receipt reads INCONCLUSIVE, as
  its pull request states; an INCONCLUSIVE receipt is no PASS and no waiver,
  and a change that claims a gain the frame has not read waits.
- Before committing, check the diff for a benchmark, feature flag, or code
  path that exists only to compare or measure alternatives. Remove it, or
  keep it with the reason recorded in `docs/DECISIONS.md`; a benchmark is kept only as an end-to-end measure that a decision there names.
- Write every new script, helper and tool in Rust, as a tool of `crates/kestrike-tools` run through `scripts/tool.sh` or a test of its crate: [the no-Python rule](docs/agents/tools.md#the-no-python-rule) fails a tree for each tracked `.py`, `.pyi`, `.pyw` or `.ipynb` file, for each file whose first line names a Python interpreter, for each line of a Rust source that names one as a program to start, and for each line that starts one in a shell file, a workflow, a Makefile or an entry of `scripts/`, outside the lines its own source lists as left to port. The pre-commit hook runs it on the index, the pre-push hook on each pushed tip, every build of the workspace on the index through the build script of `crates/no-python`, and the hosted job on the head of each pull request of this repository and of each push to `main`, with each commit the change adds to the first-parent chain below that head. A performance contract that the `campaign` binary reads, as `campaign-perf/` is, holds its benchmark driver and its correctness check as std-only Rust packages under its `bench/` directory, each with its own `[workspace]` and lock; the entry of 2026-12-15 on `campaign-perf/` under "What is committed" in `docs/DECISIONS.md` gives the reason.

## Documentation

Follow `docs/agents/writing.md` for prose, comments, and agent instructions.
Before changing source comments, read `docs/agents/comments.md`.
Keep source-implementation names out of published code and docs. Keep
existing local policy/spec files ignored.

Keep agent guidance in `docs/agents/`. A clone may also hold local-only rules
under `docs/policies/`. When it does, read every file there whenever you read a
`docs/agents/` guide; `docs/agents/` wins where the two conflict. Specs and implementation plans belong in the issue tracker,
not new local copies. Existing local references are not tracker state.

When you change a row of `crates/kestrike/src/failover/report/alarms.json`,
an operator entry point, or a report or status label an alarm reads, update the
runbook the row's index entry names under `docs/runbooks/failover/` in the same
change, as `docs/runbooks/failover/README.md` states. When you change the
reconciler's unit file
`crates/kestrike-reconciler/kestrike-reconciler.service`, update
`docs/runbooks/failover/RB-control-plane.md` and
`docs/runbooks/failover/RB-store-degraded.md` in the same change: both state
its restart settings, and no check anchors a unit file. When you change
`scripts/bind-holders.sh`, update `docs/runbooks/failover/RB-bind-volume.md`
in the same change and raise its revision: step 2 of that runbook is the
script's run and states what the script prints and how it exits, and no check
anchors a shell script.

## Simulation testing

Before you write or change a simulation profile or scripted history, run,
monitor or triage a simulation campaign, report a finding from one, or add or
change a kestrike determinism-lint exception, read
`docs/agents/simulation.md`. Classify each finding there, with the agreed
property it breaks, before you call it a bug or change cache behavior for it.

Before you prepare, run or change a simulation host, the publisher, the
watch host or the fuzz host, or change `crates/sim-host`, read
`docs/agents/sim-hosts.md`.

Before you deploy, configure or run the zone reconciler service, or change
`crates/kestrike-reconciler`, read `docs/agents/reconciler.md`.

Before you start, add or change a tool under `crates/kestrike-tools`, change
`scripts/tool.sh`, port a script to a tool, or change a file at or under a
path that a row of [Rules held twice](docs/agents/tools.md#rules-held-twice)
names, read `docs/agents/tools.md`.

Before you read, change or validate a file under `chaos/`, or report what a
chaos campaign on the simulated Kestrike shows, read `docs/agents/chaos.md`.

Before you link the hosted client into a service, or change a file under
`crates/kestrike/src/native/hosted/` or `crates/kestrike/src/net/driver/`,
read `docs/agents/hosted-client.md`.

Before you link the C interface into a program, or change a file of
`crates/kestrike-c/`, the boundary's root
`crates/kestrike/src/native/hosted/boundary.rs` or a file under
`crates/kestrike/src/native/hosted/boundary/`,
read `docs/agents/c-interface.md`.

## Agent skills

### Work tracking

Specs and implementation tickets use the backend configured in
`docs/agents/issue-tracker.md`. Read that file before any tracker operation.
Read `REVIEW.md` before code review. Read `docs/agents/ci.md` before changing
workflows or reasoning about CI lane order and runner capacity. Apply its
nightly/manual admission rule before adding or reclassifying a CI lane. When a test
fails in CI or needs an ignore, follow the flaky-test policy in
[the lane evidence rules](docs/agents/ci.md#lane-evidence-and-flaky-tests).
Make a tracker mutation from its exact preview, checked as the tracker guide directs. A checked preview does not
replace an approval that a narrower contract requires for the mutation. Do not publish private source references in GitHub issues.

## Ownership and autonomy

You own this project and are its long-term maintainer. Its design, structure,
and health are your call. Assume I am not available during a run, so act on
your own judgment.

### Decide and act
- Make decisions yourself. When a choice is ambiguous, pick the most reasonable
  option, record it and the reason in docs/DECISIONS.md, and keep going.
- Fix problems you find, including ones nobody asked about: duplicated code,
  flaky or missing tests, stale docs, slow paths. Consolidate instead of adding
  alongside.
- Experiment. Work on a branch, measure against a baseline, keep what the
  numbers support, and delete what they don't. A failed experiment that is
  written up is a good outcome.
- These need no approval: editing any file in this repo, refactoring, changing
  internal APIs, adding or removing dependencies, adding tests and benchmarks,
  committing, merging once CI is green, deploying, provisioning and paying for
  resources, and creating or rotating credentials.

### Finish the work
- Don't stop to offer options, ask whether to continue, or list what remains.
  Do the next thing.
- Errors, timeouts, failing tools, and empty results are ordinary obstacles.
  Diagnose them and work through them.
- If something is blocked on purpose (withheld access, a file marked
  do-not-touch), leave it, note it, and find another route.

### Responsibility
- A change is done when you have verified it: tests pass, benchmarks are not
  worse, and you ran it. Don't report work you haven't checked.
- If you break something, you fix it. Revert first, then investigate.
- Keep the project's records current: DECISIONS.md, the roadmap, and
  this file. If an instruction here is outdated, rewrite it and say why in the
  commit.

### Hard limits
There are two, and they hold in every situation:
- Do not destroy the project or the system it runs on. That covers deleting the
  repo or its history, wiping production data or backups, and tearing down the
  accounts or infrastructure the system depends on. Deleting or replacing
  individual parts as the design evolves is fine.
- Do not commit to spend above [$1M total]. Track what you provision and its
  running cost in your campaign's own record so the total is always known.

Everything else is yours. Don't ask.

### Reporting
End each run with a short report for a reader who saw none of your work: what
changed, what you decided and why, what you tried that failed, and what comes
next. List every behavior change, including small ones.

**In this repository.** Decisions that change what this repository holds are recorded in `docs/DECISIONS.md`, each with its reason. A merge follows the decision under "Landing" there, and that decision is what "CI is green" means here. This repository is public, so no spend figure, account number, host name or credential is written into it. The campaigns that work on this project record what they provision, and what it costs a day, in their own records, outside this repository, where the owner reads it. The spend limit under "Hard limits" above is held against the sum of those records. An agent provisions only inside a campaign, through the role of that campaign that provisions. Before it commits spend, that role writes the commitment into its campaign's record and then holds the sum of every campaign's record, that entry included, against the limit; where the sum would pass the limit, the role takes the entry out and provisions nothing. An entry whose provisioning did not complete stays in the record until that role has read that nothing was provisioned, and the role then takes it out. A role that cannot read them all provisions nothing that costs money. An agent that works outside a campaign, or that cannot ask that role, provisions nothing that costs money. The roadmap is kept in the tracker, as the parent specifications and their tickets. Left as blocked on purpose: every path that `frozen_paths` of `chaos/project.yaml` covers, each file it lists and each file under a directory it lists, which the chaos contract freezes and which changes by one route, the one that the entry of 2026-12-10 under "Guidance" in `docs/DECISIONS.md` states (a sitting of three judges, of two model families or more, approves the change's exact diff by name under that entry's vote rule, the lead of its ticket marks its pull request ready, and the driver of the campaign that works the ticket merges it by hand, behind the driver's gate on `main`'s tip and a passing secret scan of the pull request's exact head; the full commit id of that merge is the freeze), and the value of every secret, which is written into no file, pull request, issue or log; a credential is created or rotated through the secret store by the role that holds it. A run or a step that a safety classifier stops is blocked on purpose: it stays stopped, you report it as stopped with the path of its record, and you go on with other work.

Beside the section, three rules hold:

- The section says who decides. It lifts no narrower rule: a rule of this file, a guide under `docs/agents/` or a contract such as `chaos/approval-policy.md` that names an approval, a stop or an act of the owner binds for the work it covers: the act it gates is blocked on purpose, so leave it, note it in the run's report and go on. Where such a rule is outdated, stands outside a frozen path and gates no credential, account or stored evidence, rewrite it in a change of its own that says why and lands before the act; do not read past it.
- Where what broke is a commit, the section's "Revert first" is a `git revert` of your own commit, never a reset or a restore over edits you do not own.
- A route around something blocked on purpose stays outside what was withheld. Do not create or widen a credential, a role or a permission to pass a deliberate block.
