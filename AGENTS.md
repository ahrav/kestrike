# AGENTS.md

Rust workspace, edition 2024. The main crate, `crates/kestrike`, implements
Kestrike, a hardware-oriented cache whose objects live on an EBS-backed
block device.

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
- Keep the project's records current: DECISIONS.md, SPEND.md, the roadmap, and
  this file. If an instruction here is outdated, rewrite it and say why in the
  commit.

### Hard limits
There are two, and they hold in every situation:
- Do not destroy the project or the system it runs on. That covers deleting the
  repo or its history, wiping production data or backups, and tearing down the
  accounts or infrastructure the system depends on. Deleting or replacing
  individual parts as the design evolves is fine.
- Do not commit to spend above [$1M total]. Track what you provision and its
  running cost in docs/SPEND.md so the total is always known.

Everything else is yours. Don't ask.

### Reporting
End each run with a short report for a reader who saw none of your work: what
changed, what you decided and why, what you tried that failed, and what comes
next. List every behavior change, including small ones.

## Working rules

- The section above says who decides. It lifts no narrower rule: a rule of
  this file, a guide under `docs/agents/` or a contract such as
  `chaos/approval-policy.md` that names an approval, a stop or an act of the
  owner binds for the work it covers. Where such a rule is outdated, rewrite
  it in a change that says why; do not read past it.
- Record a decision as one new file,
  `docs/decisions/YYYY-MM-DD-HHMM-<slug>.md`, named by the decision's UTC
  time, and leave `docs/DECISIONS.md` as `main` holds it. The file holds the
  entry's text and no time: the decision, then `Reason:` and the reason, as
  one paragraph. A landing folds the entry files into the record, and a
  change that edits the record itself conflicts with every other open
  change. A landed entry file stays as it landed, also through a revert:
  correct or withdraw it with a new entry that names it. Where a rule of this
  file or of a guide has a change record something in `docs/DECISIONS.md`,
  the change does so with its entry file, and a citation of the entry names
  that file. Before pushing, run
  `python3 scripts/fold-decisions.py --base origin/main --head HEAD`, which
  exits 0 for a head that keeps this rule and names the file or line of one
  that breaks it. See
  [the decision record](docs/agents/ci.md#the-decision-record).
- Never stash or discard working changes. Preserve concurrent user edits. The
  section's "Revert first" is a `git revert` of your own commit, never a reset
  or a restore over edits you do not own.
- A route around something blocked on purpose stays outside what was
  withheld. Do not create or widen a credential, a role or a permission to
  pass a deliberate block.
- Before changing Rust code, read `docs/agents/code-style.md` and
  `docs/agents/design.md`. Search for existing functionality before
  adding types or helpers. Name the safety invariant each protocol change preserves.
- After Rust changes, run
  `git ls-files -z --cached --others --exclude-standard '*.rs' | xargs -0 rustfmt && cargo check --workspace && cargo clippy --workspace --all-targets -- -D warnings`,
  then only the tests for the changed code and `/doc-rigor`. Select tests by
  the crate and module touched, for example
  `cargo test -p kestrike --lib -- net::` and then
  `cargo test -p kestrike --test net_unit -- net::` for a change under
  `crates/kestrike/src/net/`, whose unit tests build in the library's
  target and in `net_unit`; a change under `crates/kestrike/src/failover/`
  takes `--lib -- failover::` and then `--test failover_unit -- failover::`
  the same way. Run the two as separate commands, one after the
  other: each target's compiler holds 6 to 10 GiB, and one Cargo command that
  names both targets starts the two compilers side by side. Add the tests of
  any module whose callers the change reaches. Run `cargo test --workspace`
  only when a change
  crosses crate boundaries, edits a trait, type or config that every module
  consumes, or alters the test harness itself, and state that reason before
  running it. Every other change, a merge that touches many files included,
  runs the selected modules' tests and leaves the full run to CI. For
  multi-file changes, run `cargo check --workspace` after each file edit.
- Prefix the `cargo check`, `cargo clippy` and `cargo test` commands of the
  rule above with
  `CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only`,
  the profile values `scripts/rust-lane.sh` gives the `workspace` lane; debug
  assertions and overflow checks stay on. The library and simulation tests
  then run several times faster, and a change of the values rebuilds the
  affected artifacts. Put the values on those commands only and do not export
  them for the shell: the hardware lane, `scripts/reproduce-test.py`,
  `scripts/scan-barriers.py` and `campaign sim archive` read or record the
  environment they are given. To reproduce a CI failure use the failing lane's
  own recipe (`docs/agents/ci.md`), and use the plain dev profile when
  debugging needs full symbols.
- Before pushing changes to the test inventory, test registry, test-selection
  scripts, obligation catalog, its list of control-less records
  (`verification/control-less.json`), intake register (`verification/intake/`), or
  receipt validation scripts, run
  `python3 scripts/test-select-tests.py` and
  `python3 scripts/verify-receipts.py admit`. Both must pass; Cargo checks do
  not exercise these Python contracts. While editing qualified inventory rows,
  get quick fixture-coverage feedback with
  `python3 scripts/test-select-tests.py SelectTests.test_every_qualified_test_row_has_exactly_one_witness_fixture`;
  this does not replace the full script before pushing. `admit` compares no
  base list, so review reports a pull request that adds an entry to
  `verification/control-less.json`, as
  [the lane evidence rules](docs/agents/ci.md#lane-evidence-and-flaky-tests)
  state. After a change to an `invariant` of the catalog, name the base:
  `python3 scripts/verify-receipts.py admit --base origin/main` refuses a
  changed `invariant` that no new `contract-change` row names, as
  [the intake rules](docs/agents/ci.md#intake) state.
- Before pushing changes to `verification/verus/inventory.json` or any source
  file it names, run `python3 scripts/judge-verus.py reconcile`. Resolve stale
  source digests or trust declarations before pushing; do not weaken the
  inventory to make reconciliation pass. With
  `git config --local core.hooksPath .githooks`, the pre-push hook runs these
  checks on the pushed commits; see
  [the pre-push checks](docs/agents/ci.md#pre-push-checks).
- Before pushing a change under `chaos/`, run
  `python3 -I chaos/tools/validate_contract.py chaos/ledger.json --root . --project chaos/project.yaml --receipts chaos/receipts --check-claim chaos/READINESS.md`.
  It must print nothing. Then run `python3 -I scripts/chaos-receipt-replay.py`,
  which runs each run receipt's judge again on its evidence, compares the
  receipt it writes with the stored one and must exit 0.
  After a change to the ledger, the project file or a
  receipt, render the claim again as
  [the chaos guide](docs/agents/chaos.md#the-readiness-claim) shows: into a
  new file that `mktemp` makes in `chaos/`, which `chmod 644` and
  `mv -T` then put in place of `chaos/READINESS.md` once the validator exits 0.
  After a change under `chaos/harness/`, `chaos/judges/`, `chaos/tests/`,
  `chaos/tools/` or `chaos/receipts/`, or to the ledger, `chaos/project.yaml`
  or `chaos/approval-policy.md`, also run `python3 -I chaos/tests/test_judges.py`.
  Run it too after a change to
  `crates/campaign-supervisor/src/campaign/calibration/controls.rs`,
  `crates/campaign-supervisor/src/campaign/seeds/required.rs`,
  `crates/campaign-supervisor/src/campaign/seeds.rs` or
  `crates/campaign-supervisor/src/protocol/summary.rs`. That run checks each
  of those files only where a test under `chaos/tests/` reads it; where none
  does, a pass says nothing about it.
  With `git config --local core.hooksPath .githooks`, the pre-push hook runs
  each of them on the pushed tips that need it; no CI job runs them. See
  [the pre-push checks](docs/agents/ci.md#pre-push-checks).
- Before pushing a change to `verification/models/links.json`, a model it
  enrolls, a file one of its rows names, `tla/check.py`, `quint/check.py`,
  `scripts/judge-verus.py`, `scripts/judge-rc11.py`, `scripts/model-links.py`
  or `scripts/test-model-links.py`, run `python3 scripts/model-links.py check`.
  Where the registry enrolls a model under `quint/`, run it too before pushing
  a change to a file under `quint/` or to a model trace (`*.itf.json`): the
  check holds the model's `step` to the traces the Quint runner declares for it.
  After a change to a script in that list, also run
  `python3 scripts/test-model-links.py`. The pre-push hook runs both on the
  pushed commits; in a clone without the hook, run them yourself. When the
  check reports a changed item, read the item and the row, update the row when
  the pairing changed, and only then record the digest it prints. Before you
  cite a pass as evidence, read the header of `scripts/model-links.py`, which
  states what a pass shows and what it leaves unchecked.
- Before pushing a change to `scripts/gameday-judge.py`, its self-test, a
  file under `scripts/gameday-fixtures/` or a file the self-test reads (the
  header of `scripts/pre-push-checks.py` lists them), run
  `python3 -I scripts/test-gameday-judge.py`. The pre-push hook runs it on the
  pushed tips that need it; no CI job runs it yet.
- Before pushing a change to `scripts/host-stop-controller.py`, its self-test,
  a file under `scripts/host-stop-fixtures/` or `scripts/gameday-fixtures/`, or
  a file the self-test reads (the header of `scripts/pre-push-checks.py` lists
  them), run `python3 -I scripts/test-host-stop-controller.py`. The pre-push
  hook runs it on the pushed tips that need it; no CI job runs it yet.
- Before pushing a change to `scripts/suite-with-selection.py`, its self-test
  or a file the self-test reads through the selection judge (the header of
  `scripts/pre-push-checks.py` lists them), run
  `python3 -I scripts/test-suite-with-selection.py`. The pre-push hook runs it
  on the pushed tips that need it; no CI job runs it yet.
- Run Miri only where a change touches `unsafe` code in a way the test suite
  cannot otherwise check, or where you judge its evidence worth its cost and
  record the reason in the pull request. A Miri pass over
  `kestrike` takes many minutes; when it is needed, run it after the push,
  not as a gate before it.
- Never append a comment-lint `allow(...)` override marker. Rewrite or delete
  the comment instead. `.githooks/pre-commit` checks staged additions with
  `scripts/forbid-comment-markers.sh --staged`.

## What gets committed

Apply these rules to every commit and PR.

- Commit only production code and tests that stay. Exploratory code,
  comparison arms and research plans run on a branch or in a temporary
  campaign outside the repo. A PR lands the selected implementation and its
  tests, not the candidates or the measurements that chose it.
- Commit no benchmark, profiling output, research notes, experiment log or
  other research artifact. A baseline, a file of figures and a tool that
  exists to trace or count for a measurement are research artifacts too. Keep
  them in the campaign's work directory, outside the repository, and state a
  change's figures as text in its pull request. A comparison of two commits
  runs from a harness kept there and laid over both. A microbenchmark, which
  times or counts one step or one path in isolation, stays outside whatever
  its form: a bench target, a test or a module. A case that asserts a stated
  bound on a deterministic count of the code's own work on a made input, with
  the counter in the test file and none in the code under test, no clock read
  and no figure printed or written but the message of a failed assertion, is
  a test of that code's cost and stays beside the function's other cases. An
  end-to-end benchmark is
  the one kind that may live in the tree, and only where the product needs it
  there. One that is a test cell a lane runs, as the open-loop hit gate is,
  stays as a harness. The change that adds one as a bench target names the
  bench target with that reason in `verification/end-to-end-benchmarks.json`,
  and so does a change that adds one at a path or with a line the scan below
  refuses. A test, a model, a harness that a gate or a lane runs, an expected
  list and an intake record are verification artifacts and stay. So do the
  chaos contract's records, which `docs/agents/chaos.md` lays out: each run's
  evidence under `chaos/runs/`, its receipts under `chaos/receipts/` and the
  loop's log, stop notes, findings, audit reports and final report under
  `chaos/loop/`. The entry of 2026-12-03 21:30 in `docs/DECISIONS.md` names
  the paths that the words on baselines, figures, measuring tools, research
  notes and experiment logs could be read on and that stay, each with its
  reason: `verification/measurement/`, `verification/reach/measure.sh` with
  the reach tool's `measure` and `compare` modes, `chaos/loop/` and the hit
  gate. The pre-push hook runs `scripts/scan-research-artifacts.py`, which
  refuses a bench target, a benchmark crate in a manifest's dependency
  tables, a path under a `benches` directory or with a component named
  `bench` or `benchmarks`, a Rust file with a `#[bench]` or
  `#![feature(test)]` line and a profiler's output file; see
  [the pre-push checks](docs/agents/ci.md#pre-push-checks) for what the scan
  cannot see, which this rule covers all the same.
- The root `Cargo.lock` is tracked. A change to a manifest's dependencies
  commits the lock file lines that follow from it and no others. A crate
  update, by `cargo update` or any other change of a locked version, is a
  pull request of its own that carries its figures.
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
- Before committing, check the diff for a benchmark, feature flag, or code
  path that exists only to compare or measure alternatives. Remove the
  benchmark. Remove the flag or the path too, or keep it with the reason
  recorded in `docs/DECISIONS.md`.

## Documentation

Follow `docs/agents/writing.md` for prose, comments, and agent instructions.
Before changing source comments, read `docs/agents/comments.md`.
Keep source-implementation names out of published code and docs. Keep
existing local policy/spec files ignored.

Keep agent guidance in `docs/agents/`. A clone may also hold local-only rules
under `docs/policies/`. When it does, read every file there whenever you read a
`docs/agents/` guide; `docs/agents/` wins where the two conflict. Specs and implementation plans belong in the issue tracker,
not new local copies. Existing local references are not tracker state. The
roadmap lives in the tracker too: the open specification issues, each with the
open tickets that name it under `## Parent Specification`.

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

Before you push a change to a plant under `verification/plants/`, to a file a
plant's record names, to a file under `crates/kestrike/src/`, to
`Cargo.lock`, or to `scripts/plant-runner.py`, a script it loads or one of
its self-tests, run
`bash scripts/rust-lane.sh plants-due` and then the lane command it prints, as
[the guide](docs/agents/simulation.md#score-the-planted-defects) states. CI
runs that lane at night and on dispatch alone.

Before you prepare, run or change a simulation host, the publisher, the
watch host or the fuzz host, or change `crates/sim-host`, read
`docs/agents/sim-hosts.md`.

Before you deploy, configure or run the zone reconciler service, or change
`crates/kestrike-reconciler`, read `docs/agents/reconciler.md`.

Before you read, change or validate a file under `chaos/`, or report what a
chaos campaign on the simulated Kestrike shows, read `docs/agents/chaos.md`.

## Agent skills

### Work tracking

Specs and implementation tickets use the backend configured in
`docs/agents/issue-tracker.md`. Read that file before any tracker operation.
Read `REVIEW.md` before code review. Read `docs/agents/ci.md` before changing
workflows or reasoning about CI lane order and runner capacity. Apply its
nightly/manual admission rule before adding or reclassifying a CI lane. When a test
fails in CI or needs an ignore, follow the flaky-test policy in
[the lane evidence rules](docs/agents/ci.md#lane-evidence-and-flaky-tests).
Make a tracker mutation only from an exact preview that its approver has
approved by its digest, with the approval on record ahead of the first write.
`docs/agents/issue-tracker.md` names the approver: the campaign's lead, or
another seat of the campaign where the lead writes; a run with no approver
makes none. Do not publish private source references in GitHub issues.
