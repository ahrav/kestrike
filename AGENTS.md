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
  option, record it and the reason as docs/DECISIONS.md directs, and keep going.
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
- Track what you provision and its running cost in your campaign's own record
  so the total is always known.

### Hard limits
There is one, and it holds in every situation:
- Do not destroy the project or the system it runs on. That covers deleting the
  repo or its history, wiping production data or backups, and tearing down the
  accounts or infrastructure the system depends on. Deleting or replacing
  individual parts as the design evolves is fine.

Everything else is yours. Don't ask.

### Reporting
End each run with a short report for a reader who saw none of your work: what
changed, what you decided and why, what you tried that failed, and what comes
next. List every behavior change, including small ones.

**In this repository.** Record decisions that change what this repository holds, each with its reason, as `docs/DECISIONS.md` directs.
A merge follows the decision under "Landing" in `docs/DECISIONS.md`, and that decision is what "CI is green" means here.
This repository is public, so no spend figure, account number, host name or credential is written into it.
The campaigns that work on this project record what they provision, and what it costs a day, in their own records, outside this repository, where the owner reads it.
An agent provisions only inside a campaign, through the role of that campaign that provisions.
Before it commits spend, that role writes the commitment into its campaign's record.
An entry whose provisioning did not complete stays in the record until that role has read that nothing was provisioned, and the role then takes it out.
An agent that works outside a campaign, or that cannot ask that role, provisions nothing that costs money.
The roadmap is kept in the tracker, as the parent specifications and their tickets.
Left as blocked on purpose: every path that `frozen_paths` of `chaos/project.yaml` covers, each file it lists and each file under a directory it lists, which the chaos contract freezes and which changes by one route, the one that the entry of 2026-12-10 under "Guidance" in `docs/DECISIONS.md` states (a sitting of three judges, of two model families or more, approves the change's exact diff by name under that entry's vote rule, the lead of its ticket marks its pull request ready, and the driver of the campaign that works the ticket merges it by hand, behind the driver's gate on `main`'s tip and a passing secret scan of the pull request's exact head; the full commit id of that merge is the freeze), and the value of every secret, which is written into no file, pull request, issue or log; a credential is created or rotated through the secret store by the role that holds it.
Where a provider stops a request by its content filter or cyber policy, send the same task, unchanged, at once to a different provider, never again to one that stopped it; never reword, split or disguise it. A request rejected without a named reason goes on the same way, once; if that ends without a reason too, reach the result another way. A stop or a model's refusal for any other named harm stays closed, and so does a refusal by our own guards: report it with the path of its record, and go on with other work.

Beside the section, three rules hold:

- The section lifts no narrower rule: those of this file, `docs/agents/` and contracts like `chaos/approval-policy.md` bind. A role decides only what its rule assigns; nobody approves their own change. While a stop binds, approval is missing or only the owner may act, keep the act blocked, note it in the run report, go on. The lead whose ticket needs it has an outdated rule rewritten in its own change that says who decides and why, is read outside its author's model family and lands before the act. This covers no rule under a frozen path and no gate on one, credentials, accounts or stored evidence.
- Where what broke is a commit, the section's "Revert first" is a `git revert` of your own commit, never a reset or a restore over edits you do not own.
- A route around something blocked on purpose stays outside what was withheld. Do not create or widen a credential, a role or a permission to pass a deliberate block.

## Rules for a change

- Never stash or discard working changes. Preserve concurrent user edits.
- Before updating, pushing or landing a PR, follow [Source pushes](docs/agents/ci.md#source-pushes).
- Before changing Rust code, read `docs/agents/code-style.md` and
  `docs/agents/design.md`. Search for existing functionality before
  adding types or helpers. Name the safety invariant each protocol change preserves.
- After Rust changes, run
  `git ls-files -z --deduplicate --cached --others --exclude-standard '*.rs' | xargs -0 -P 0 -n 64 rustfmt --config skip_children=true && cargo check --workspace && cargo clippy --workspace --all-targets -- -D warnings`,
  then only the tests for the changed code and `/doc-rigor`, the documentation
  step: a session with no skill of that name reads the change against
  `docs/agents/comments.md` and `docs/agents/writing.md`. Select tests by
  the crate and the top directory touched, for example
  `cargo test -p kestrike --lib -- storage::` and then
  `cargo test -p kestrike --test storage_unit -- storage::` for a change under
  `crates/kestrike/src/storage/` (a change under `net/` or `failover/` runs
  `--test net_unit` or `--test failover_unit` beside `--lib`, and a change
  under `host/` runs `--test failover_unit`, since the library's target builds no test of `host`; an edit of
  `host/gate.rs` or `host/mod.rs` adds `--lib -- gates_closed_tests::`; both commands hold their cases on
  64-bit Linux alone, so a writer on another host runs them on a Linux host on the same tree; an edit under
  `host/` that changes text a case of another target asserts runs that case too,
  so read [Cases that read the host sources](docs/agents/ci.md#cases-that-read-the-host-sources) before an edit under `host/`;
  and a change under the trees `batch`, `cell` or `gated` of
  `storage/device/spdk/hardware_tests/` runs `--test cell_unit` beside `--lib`), and add the tests of any module whose
  callers the change reaches. Read the count of each run: a file's cases often
  stand under another name, and a filter that matches none ends `ok` with
  `0 passed`. Run `cargo test --workspace` only when a change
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
  debugging needs full symbols. On Linux the tests need a C++ toolchain.
- Before pushing changes to the test inventory, test registry, test selector
  (`crates/kestrike-tools/src/selector/`), obligation catalog, its list of control-less records
  (`verification/control-less.json`), intake register (`verification/intake/`), or
  the receipt verifier (`crates/kestrike-tools/src/verify_receipts/`), run
  `bash scripts/tool.sh select-tests check` and
  `bash scripts/tool.sh verify-receipts admit`. Both must pass; Cargo checks do
  not exercise these contracts.
  Read
  [The test inventory and the obligation catalog](docs/agents/ci.md#the-test-inventory-and-the-obligation-catalog)
  before you edit or repair the catalog, `verification/obligations.json`,
  and when `check` refuses another change.
  After a
  change to the catalog, or a merge that touched it, run `check` on the
  changed file first.
  Run `check` as well before pushing a change
  to a case `id` or a package's `case` of `scripts/hardware-profiles.json`,
  or to a module of `storage`, `failover`, `host` or `net` that defines its own
  `unit_test!`, or to a `mod` item, an inner attribute or a `#[path]` of a
  file between the `mod.rs` of one of those four and such a module, or to a
  [`test_module!`](docs/agents/ci.md#test-wraps) call or definition (run
  `weaken-orderings check` too), or to
  a line of `scripts/rust-lane.sh` or a string of
  `crates/kestrike-tools/src/quint_check/keyops.rs` that names a test of
  `storage` or a path of `host`.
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
  state. After a change to an `invariant` of the catalog or to a contract
  under `failover/report/`, name the base:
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
  `bash scripts/tool.sh verify-receipts admit --base origin/main`.
  Read [Ledger admission](docs/agents/ci.md#ledger-admission) before such a
  change and when the admission refuses one.
  A run that names its ledgers reads those alone and holds the list to no
  base, and no run reads a ledger that neither the list nor the command
  names: a change that adds a ledger adds its path to the list in the same
  change, and the author's run for it is the one with no `--ledger`.
  The pre-push hook starts the
  admission for no change to a ledger or to the list alone, so run it
  yourself.
- Judge a row of a verification ledger with
  `bash scripts/tool.sh verify-receipts row`, the tree's one row judge, and
  add no second one: a further lane is one arm of that command.
  Read [The row judge](docs/agents/ci.md#the-row-judge) before you write or
  edit a row, start the command or cite a run's result, and when a run exits
  above 0 or is killed.
  `bash scripts/tool.sh verify-receipts -h` states the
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
  push on a Linux host. Set that hook path at the top of a repository: in a
  copy below another repository's top the command changes that repository's
  configuration.
- Before pushing a change under `chaos/`, the validator, harness or judge libraries
  (`crates/kestrike-tools/src/chaos_contract/`, `crates/kestrike-tools/src/chaos_judges/`,
  `crates/kestrike-tools/src/chaos_harness/`), or to an input of the harness or judge build digest, run
  `bash scripts/tool.sh chaos-validate-contract chaos/ledger.json --root . --project chaos/project.yaml --receipts chaos/receipts --check-claim chaos/READINESS.md`.
  A pass prints nothing and exits 0. How you read a finding of a run by hand stands under
  [The pre-push rows](docs/agents/chaos.md#the-pre-push-rows). At a tip with a contract, shared inputs are the
  tools crate's sources and build inputs and the files in the harness and judge digests, including the launcher, manifests, lockfile,
  Cargo configuration, toolchain file and workflow pin, the ledger and project, the checked claim `chaos/READINESS.md`, and
  run, receipt and fixture data under `chaos/runs/`, `chaos/receipts/`, `chaos/tests/`,
  `crates/kestrike-tools/tests/chaos_recorded/` and `crates/kestrike-tools/tests/chaos_contract_streams/`,
  the four supervisor tables below, and all paths covered by `frozen_paths` in that tip's `chaos/project.yaml`. After a change to
  any shared input, run the validator where the tip holds the ledger and
  `cargo test -p kestrike-tools --lib -- chaos_` where it holds the judges' library.
  For a change under `chaos/` at a tip that holds the ledger, also run `bash scripts/tool.sh chaos-receipt-replay`,
  as [the chaos guide](docs/agents/chaos.md#validate-the-contract) states.
  After a change to the ledger, the project file or a
  receipt, render the claim again as
  [the chaos guide](docs/agents/chaos.md#the-readiness-claim) shows.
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
  Read [The pre-push rows](docs/agents/chaos.md#the-pre-push-rows) when the
  pre-push hook selects, runs or refuses a chaos row, a row that it selects
  with no change of the listed paths among them, and where the
  delegated-scope case of `chaos_recorded::` fails.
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
- Before pushing a change to the TLC runner's or judge's Rust modules under
  `crates/kestrike-tools/src/tla_check/` and
  `crates/kestrike-tools/src/judge_tlc/`, their tool roots, their cases, a
  model or a base configuration under `tla/`, `verification/tlc/expected.json`
  or another file they read
  ([the pre-push checks](docs/agents/ci.md#pre-push-checks) list them), run
  `cargo test -p kestrike-tools --lib --test tools -- tla_check:: judge_tlc:: verify_tlc::`.
  The pre-push hook runs those cases on the pushed tips that need them.
- Before pushing a change to the host stop controller's Rust modules, its cases,
  a file under `scripts/host-stop-fixtures/` or `scripts/gameday-fixtures/`, or
  another file they read ([the pre-push checks](docs/agents/ci.md#pre-push-checks)
  list them), run
  `cargo test -p kestrike-tools --test tools -- host_stop_controller:: host_stop:: host_stop_checks:: host_stop_support::`.
  The pre-push hook runs those cases on the pushed tips that need them, and the
  `workspace` job runs them with every case of the crate.
- Before pushing a change under
  `crates/kestrike-tools/tests/cell_start_scan/` or
  `crates/kestrike/src/`, run
  `cargo test --locked -p kestrike-tools --test tools -- cell_start_scan:: reach_paths::`,
  and read [the cell start scan](docs/agents/ci.md#the-cell-start-scan)
  before you add a process start and when a case fails.
  The pre-push hook runs the `cell_start_scan::` cases on Linux for the cell's directory, the
  cases' and the spawner. Where it skips them, run the command on the
  same tree on Linux before pushing. On a host without `/proc`, macOS among
  them, the hook refuses the push, so run the command, and push, on a Linux
  host.
- Before pushing a change to the tool `suite-with-selection`, its cases or a
  file they read through the selection judge
  ([the pre-push checks](docs/agents/ci.md#pre-push-checks) list them), run
  `cargo test -p kestrike-tools --test tools -- suite_with_selection::`. The
  pre-push hook runs those cases on the pushed tips that need them.
- Before pushing changes to any path listed by `bash scripts/tool.sh end-to-end-inputs -h`, run
  `bash scripts/tool.sh end-to-end-inputs check`; the help states what a pass leaves unread.
- Before pushing a change under
  `crates/kestrike/src/storage/device/spdk/hardware_tests/io2/`, or to the
  overlay of that kind in the tool `baseline-executor`, run
  `bash scripts/tool.sh start-form-overlays io2`, which must exit 0. The
  baseline of the sealed `io2` workload is built from that directory laid over
  an older commit, and a name that the older commit lacks compiles at the head
  and breaks that build. The run needs Linux, a clone that holds the older
  commit and the SPDK install that its build asks for. An exit of 3 is no
  verdict and no pass. No hook row starts the command.
- Before pushing a change to the step-record checker under
  `crates/kestrike-tools/src/tools/activation_records/`, to its cases and
  fixtures under `crates/kestrike-tools/tests/activation_records/`, or to
  `docs/runbooks/failover/RB-activation.md`, run
  `cargo test -p kestrike-tools --lib --test tools -- activation_records::`.
  Its cases hold the tool `activation-records` to a table of fixture records,
  to a record an agent signed and to a record with a step ahead absent, and
  read the checkout's own runbook, which must mark one step by its Effect
  item and stand in the reader's one strict form
  (`bash scripts/tool.sh activation-records -h` states it as a table). After a change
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
  Linux alone: on another host, run both readings on a Linux host on the
  same tree. The `workspace` job's suite holds the case once that job's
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
  performance keeps its figure, baseline, host and workload in a private
  record; pull request, commit and document say "measured" with its SHA-256
  ([rule](docs/decisions/2026-12-31-0915-run-figures.md)). A recorded gain
  outranks a simpler form, a CPU-specific kernel included; one with no record is
  unverified. A warm-recovery change also
  needs the measurement frame's PASS receipt; see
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
  keep it with the reason recorded in `docs/DECISIONS.md`.
- Write every new script, helper and tool in Rust, as a tool of `crates/kestrike-tools` run through `scripts/tool.sh` or a test of its crate: [the no-Python rule](docs/agents/tools.md#the-no-python-rule) fails a tree for each tracked `.py`, `.pyi`, `.pyw` or `.ipynb` file, for each file whose first line names a Python interpreter, for each line of a Rust source that names one as a program to start, and for each line that starts one in a place that its guide names, as a `.sh` file, a YAML file under `.github/`, a Makefile or a Rust source, outside the lines its own source lists as left to port. A performance contract that the `campaign` binary reads, as `campaign-perf/` is, holds its benchmark driver and its correctness check as std-only Rust packages under its `bench/` directory, each with its own `[workspace]` and lock, or runs those of another contract; the entries of 2026-12-15 and 2026-12-27 on them under "What is committed" in `docs/DECISIONS.md` give the reasons.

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
its restart settings. The word table
`crates/kestrike-tools/tests/readiness_words/tables/reconciler-unit.json`
holds the unit's restart, stop and start lines beside the sentences of the two
runbooks and of `docs/agents/reconciler.md` that quote them, so change its
rows in the same change. The cases of
`crates/kestrike-reconciler/src/cli_tests.rs` and
`crates/kestrike-reconciler/src/state_tests.rs` read the unit as well, and
`crates/kestrike-tools/tests/readiness_words/tables/RB-census.json` pins one
line of it. When you change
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
