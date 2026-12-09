# Decisions

One entry a decision: its time (UTC), the decision and the reason, newest
last. An agent that picks one of several reasonable options writes the entry in
the change that carries the choice, as
[the ownership section](../AGENTS.md#ownership-and-autonomy) of `AGENTS.md`
asks. An entry states a ruling, which the tree may not hold yet; the code and
its tests state what the tree does.

The file holds decisions on the product's design and on the project's way of
working. A decision about a host or an account stays out of it, and so does
every figure of spend.

- 2026-12-02 17:42. The fleet model follows the product where the two disagree
  on the gates of a reclaim, the step `reclaimStep` of the tenure model
  `quint/tenure.qnt`. Reason: the code's gates are gates of the volume's
  authority, and two reads found no safety ground for the other direction.
- 2026-12-02 21:50. A thread of a late review becomes work only as a defect:
  product or tool code that does the wrong thing, or a test that passes a wrong
  implementation of a stated obligation, shown by a run. Every other late row
  gets a reply and a record. Reason: of 253 pull requests merged since
  30 November, 205 were follow-ups to late rows, most of them test tidy-ups,
  and each follow-up brought follow-ups of its own.
- 2026-12-02 21:50. A claim that a test passes a wrong implementation is a
  candidate until its run: the wrong implementation runs first, and a candidate
  that a test on `main` already fails is recorded with that test's name.
  Reason: several such claims were refuted by a run.
- 2026-12-03 03:23, corrected 15:05. The review host's `workspace` lane and the jobs `rc11` and
  `rust-gate` of `.github/workflows/agent-checks.yml` stand outside a head's
  verdict. The landing's gate runs its own list on every joined tree. The
  pass text of the gate that landed at 10:21:06 on 3 December holds 46
  passing commands: `rustfmt --check` over the tracked Rust files,
  `cargo check --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace --no-fail-fast` and 42 script checks and
  self-tests, among them `python3 scripts/test-rust-lane.py`,
  `python3 scripts/verify-receipts.py admit`, `python3 scripts/scan-weakened-tests.py`,
  `python3 scripts/judge-verus.py reconcile` and `python3 scripts/test-judge-rc11.py`.
  No line of it runs `scripts/rust-lane.sh`. So the gate checks, lints and
  tests the workspace on a joined tree and reconciles the Verus inventory,
  and it judges there no contract case, receipt or peak figure of the
  workspace lane, no litmus test of the `rc11` lane and no receipt
  aggregation of `rust-gate`; those stay the review host's. The jobs
  `campaigns` and `search` need `workspace`: they stay queued until it ends,
  and a `workspace` run that does not succeed leaves both skipped, so their
  lane judges are unrun at a landing either way. A
  regression that only one of those catches is not held at a landing. It is
  read behind the landing: every two hours the campaign that lands the pull
  requests runs four lanes whole on the tip of `main`, on hosts of its own,
  each through `scripts/rust-lane.sh`: `rc11`, `workspace`, `campaigns` and
  `search`. A red line there gets its fix first. The receipt aggregation of
  `rust-gate` is in no such run. Reason: three landing gates passed and landed nothing behind a
  `workspace` run that its runner killed, and `rust-gate` needs `workspace`.
  For `rc11` one run was read: on the head of pull request #2881 the job
  ended at `bash scripts/rust-lane.sh herdtools`, its check of the runner's
  herdtools7, ahead of the litmus judge. The first form of this entry said
  that the run reads what the jobs outside the verdict judge. That was wrong
  for `rust-gate`: the run holds the four lanes and no step of that job.
  The runs that ended before pull request #2908 landed held the `workspace`
  lane in part: on their aarch64 hosts it stopped at the selection judge's
  listing check, and its remaining steps were run by hand behind that step.
  With #2908 that judge asks a host of either architecture for the same
  rows.
- 2026-12-03 04:44. `.gitignore` takes no line for `evidence/`. Reason: the
  hardware lane refuses a tree that holds a stray untracked file, and its list
  comes from `git status --porcelain --untracked-files=all` in
  `scripts/reproduce-test.py`, which leaves ignored paths out, so the line
  would hide a file the refusal exists to catch.
- 2026-12-03 05:59. The failover status moves to schema 2 with the label
  `foreign-volume`, and the deploy gate refuses a rollout or a rollback between
  a build of status schema 1 and a build of schema 2. `SCHEMA` in
  `crates/kestrike/src/failover/report/status/mod.rs` read 1 at this entry
  and reads 2 since pull request #2881, whose merge commit is dated 07:36 and
  which `main` took at 07:59. Reason: that
  form is right whether or not a deployed reconciler has sealed a status; a
  reader that accepts two schemas is a piece of its own when one is deployed.
- 2026-12-03 06:10. In the rollout gate's grading, `unhealthy` in
  `crates/kestrike/src/failover/rollout/grade.rs`, a renewed tenure whose
  warm load ended refused halts `load-damage`; the halt on omitted entries
  stays. Reason: the halt is the safe side while the rate of omitted entries
  on an ordinary restart is unmeasured.
- 2026-12-03 06:10. `AuthorityReport` in
  `crates/kestrike/src/storage/volume/authority.rs` states a refusal while
  the read gate refuses at the reading, and none while it admits. Reason: a
  report that keeps a past refusal after a renewal reads as damage to the
  rollout gate.
- 2026-12-03 06:37. The default tenures of the fleet world,
  `crates/kestrike/src/net/takeover_history_tests/fleet.rs`, hold a capture
  policy and a roll cap, as every deployed owner does; a named checkpoint with
  no entry owes an empty retained set. Reason: an owner with no capture policy
  is a composition of tests.
- 2026-12-03 06:39. A `contract-change` row of `verification/intake/` takes its
  pull request's number in its file name when the pull request opens, in one
  commit ahead of the ready mark. Reason: three pull requests took a hold and a
  push behind their ready mark for the row's name alone.
- 2026-12-03 07:20. `AGENTS.md` holds the owner's section "Ownership and
  autonomy" directly after its opening paragraph, byte for byte, and the rules
  that followed that paragraph take the heading "Working rules". Reason: an
  agent that reads the file from the top meets the section before any rule,
  and without a heading of their own those rules would read as part of the
  section's last subsection.
- 2026-12-03 07:40. The 28 runbooks under `docs/runbooks/failover/` and their
  README keep every sentence on who decides, who approves and where two people
  are required. Reason: they state how people on call operate the product, so
  a change to a runbook's decision authority is a design change of the
  product and takes the product's own path, a ticket, evidence and a review,
  one runbook at a time.
- 2026-12-03 08:11. `REVIEW.md` and five guides under `docs/agents/`
  (`writing.md`, `design.md`, `sim-hosts.md`, `simulation.md` and `ci.md`)
  say to decide, record the reason and go on where a sentence made an act
  wait for the owner. The sentences of `docs/agents/chaos.md` on what stops
  for the owner and the sentences of `docs/agents/ci.md` on a file under
  `.github/` stay, each blocked on purpose. Reason: each rewritten sentence
  made an act of a run wait for the owner's answer or approval, and the
  ownership section of `AGENTS.md` takes the owner out of a run ("Assume I am
  not available during a run"); a decision recorded with its reason keeps
  the sentence's rule and lets a reader of the change judge it. One sentence
  of `design.md` waited for no one: it said to report a pre-existing flake,
  an unrelated warning or a refactoring opportunity and leave it alone, and
  now says to fix it in a separate change, by the section's "Fix problems
  you find, including ones nobody asked about"; the entry of 2026-12-02
  21:50 on a thread of a late review stands beside it. The entry of
  15:52 states which approvals go to a second seat and which sentences keep
  the product's words.
- 2026-12-03 08:20. `AGENTS.md` runs Miri where a change touches `unsafe` code
  in a way the test suite cannot otherwise check, or where the agent judges
  the evidence worth its cost and records the reason in the pull request.
  Reason: the older sentence waited for the user to ask, and the ownership
  section gives that judgment to the agent. The cost rule stands: a pass over
  `kestrike` takes many minutes and runs after the push.
- 2026-12-03 08:20. The exception to one implementation per mechanism, a
  fallback, a second backend or a runtime switch, is a specific reason
  recorded in this file in the same change. Reason: the older sentence waited
  for the user's approval; a recorded reason keeps the rule and lets a reader
  of the change judge the exception.
- 2026-12-03 08:20. A benchmark, feature flag or code path that exists only to
  compare or measure alternatives is removed before the commit, or kept with
  the reason recorded in this file. Reason: the older sentence ended in "stop
  and ask", against the section's "Don't stop to offer options, ask whether to
  continue, or list what remains"; the check of the diff stands.
- 2026-12-03 08:20. A tracker mutation is made from an exact preview that its
  approver has approved by its digest, with the approval on record ahead of
  the first write. The approver is a seat other than the agent that writes:
  the campaign's lead, or, where the lead is the agent that writes, another
  seat of its campaign; with no such seat no mutation is made. Reason: the
  older sentence named its approver through the guide, the user, and the
  section's "Don't ask" took the owner out of a run; the exact preview and
  an approval by a second seat stay ahead of every mutation. The sentence of
  `AGENTS.md` and the guide keep `main`'s words until one change rewrites
  both. The ban on private source references in issues stands word for word.
- 2026-12-03 08:20. Exploratory code, comparison arms and research plans run
  on a branch or in a temporary campaign outside the repository; a benchmark
  that the project keeps measuring enters the repository with its baseline.
  Reason: the section counts adding benchmarks among the acts that need no
  approval, and a figure that is measured again is read against its baseline.
- 2026-12-03 08:20. The roadmap lives in the issue tracker: the open
  specification issues, each with the open tickets that name it under
  `## Parent Specification`. Reason: the section names the roadmap among the
  records to keep current, and the tree holds no roadmap file. At this entry
  227 of the tracker's 384 open issues name one of 55 specification issues,
  each of them open, and the tracker has no label for an epic.
- 2026-12-03 08:50. The ownership section lifts no narrower rule: a rule of
  `AGENTS.md`, a guide under `docs/agents/` or a contract such as
  `chaos/approval-policy.md` that names an approval, a stop or an act of the
  owner binds for the work it covers, and an outdated one is rewritten in a
  change that says why. Reason: two reviews showed that "Don't ask" beside an
  unedited approval rule lets one session act and another wait, each by a rule
  of the repository; the section itself says to rewrite an outdated
  instruction and say why in the commit.
- 2026-12-03 08:50. "Revert first" of the section is a `git revert` of the
  agent's own commit, and a route around a deliberate block creates or widens
  no credential, role or permission. Reason: read alone, the section's
  sentences allow a reset over edits the agent does not own and a new
  credential past a fence of `docs/agents/chaos.md`; the section keeps its
  bytes, so the two limits stand under "Working rules".
- 2026-12-03 09:08. The figure held against the spend limit is an upper
  reading over all campaigns and not the bill to date alone: it counts what
  is billed, what is provisioned and not billed yet, and what is committed
  and cannot be stopped. The factory watch reads it, tells the owner as it
  rises and has resources stopped before it reaches the limit. The figures
  and the rules for asks stand in the campaign's own record, outside this
  repository. Reason: `docs/SPEND.md` holds no figure, so the limit is
  checked where the figures are, and a bill to date alone reads provisioned
  resources as room.
- 2026-12-03 10:15. Spend that a campaign commits on its own word is bounded
  as one sum over all campaigns, and the check ahead of new spend covers
  every new charge and not provisioning alone. The figures and the rules for
  asks stand in the campaign's own record, outside this repository. Reason:
  a cap for each campaign grows with the number of campaigns, and a check
  that names resources alone lets any other purchase pass unread.
- 2026-12-03 10:15, corrected 10:50 and 12:20. A job inside a head's verdict
  that is queued, running or cancelled does not hold the head: the verdict
  passes it over and carries a flag for the owner that counts it. A job that
  ended failing holds the head. Reason: the owner's instruction to the campaign
  that lands the pull requests, "do not let CI be the bottleneck", and the
  landing's gate, which runs on the joined tree the list the entry of 03:23
  states. The rule file of the verdict, which lies outside this repository,
  carries the instruction as `wait` false under `ci` and names `workspace`,
  `rc11` and `rust-gate` as outside. The ownership section of `AGENTS.md`
  lists "merging once CI is green" among the acts that need no approval; a
  landing under this rule can come while a job is in flight. Both are the
  owner's words, and the landing follows the instruction. That list holds
  every check command of `comment-policy`:
  `bash scripts/forbid-comment-markers.sh`, the hook and review-workflow
  tests, its thirty script self-checks, the measurement-frame
  check among them with its base, and
  `python3 scripts/verify-receipts.py admit` and
  `python3 scripts/scan-weakened-tests.py`, each with its base. It holds the
  `rustfmt --check` of `rust-format` and the `python3 scripts/test-rust-lane.py`
  of `lane-script`. The cost is what the list lacks of the verdict's jobs:
  `bash scripts/rust-lane.sh preflight` of `preflight`;
  `bash scripts/rust-lane.sh fuzz-smoke` of `fuzz-smoke`;
  `bash scripts/rust-lane.sh campaigns` and `bash scripts/rust-lane.sh search`
  of `campaigns` and `search`, which stay queued until `workspace` ends and
  so are passed over at an ordinary landing; each of those lanes' summary and
  receipt credit; and the steps that install the pinned toolchain, where the
  pass text's lines name no toolchain. The run on `main` every two hours
  reads `campaigns` and `search` behind the landing, and neither `preflight`
  nor `fuzz-smoke`. The first form of this entry said that nothing at a
  landing runs the steps of `comment-policy`, `rust-format`, `preflight` and
  `fuzz-smoke`. That was wrong against the gate's pass text.
- 2026-12-03 12:40. This change is cut to what the owner asked for:
  `docs/SPEND.md` is the form of the record alone, `docs/agents/ci.md`,
  `docs/agents/issue-tracker.md` and the tracker sentence of `AGENTS.md` keep
  the bytes of `main`, the two entries above on spend keep what was decided
  and no rule for asks, and the entries on the landing rule and the
  tracker's approver state rulings that no guide carries yet. Reason: the
  owner asked for one section in `AGENTS.md`, which asks of `docs/SPEND.md`
  what is provisioned and its running cost, and the rules on asks,
  allowances, horizons and the watch were this change's own invention, in
  which each review round found the next hole.
- 2026-12-03 15:05, corrected 19:20. `docs/agents/ci.md` states the landing
  rule once, in its section on the landing gate: the verdict on a head, the
  gate's list on the joined tree, the run on the tip of `main` every two
  hours and what none of the three reads. `docs/agents/issue-tracker.md` and
  the tracker sentence of `AGENTS.md` name the approver of the entry of
  08:20 and the approval's record, in the one change that entry asks for.
  Reason: the entries of
  03:23, 08:20 and 10:15 stated rulings that no guide carried, so the guides
  still gave a merge rule that no landing follows and an approver that no
  run has. One text for each rule leaves a later correction one place to
  make. The guide's gate also binds a ticket that another guide has an agent
  draft, the debt ticket of `docs/agents/design.md` among them: that guide
  has the agent decide on the shortcut and name the debt in its entry of
  this file, the ticket is published only with the gate's approver, and a
  run with no approver reports the draft, with the entry saying that the
  ticket is owed. Reason: the two guides read together otherwise left an
  agent to choose between publishing on the user's word and making no
  mutation. The first form of this entry said that the design guide asks the
  user to approve the debt and that its sentence keeps its bytes, as that
  guide stood when the entry was written; the change that carries the entry
  of 08:11 rewrote the sentence. For an edit or a close of an issue by the
  chaos loop the owner stands in the approver's place, since
  `chaos/approval-policy.md` has that mutation wait for the owner's approval
  of the exact change: a mutation keeps one approver, and the narrower rule
  names it.
- 2026-12-03 15:52. In the seven sentences this entry lists, an approval
  that a text assigned to the owner in the development process goes to a
  seat other than the session that acts: the campaign's lead, or another
  seat of its campaign where the lead itself acts. The approver writes the
  approval with its name and its reason, and
  the acting session names it in its report. The session that decides to act
  approves nothing of its own, and a name it types is no approval: for a
  change of the repository the approver writes in the change's pull request,
  and the record of the act cites that text; for a host stop run and for a
  step on a host its own text is quoted in the report, and the operator file
  of a host stop run holds the four fields the controller checks, taken from
  that text. Seven sentences take the rule, each an
  approval of an act that stops an instance, removes a build or takes a
  check out of what the checks cover: the approval of a host stop run in
  `docs/agents/ci.md`, with the header of `scripts/host-stop-controller.py`
  in the same words; the operator step that removes a root past the
  suspect-list bound and its build in `docs/agents/sim-hosts.md`; an
  exclusion's `approval` in the intake rules of `docs/agents/ci.md`; a
  stand-in and a named skip beside the sanitizer's filters, and a stand-in
  in production code, in `docs/agents/ci.md`; and in
  `docs/agents/simulation.md` a row of the device differences whose
  treatment is `Outside` and a determinism-lint exception for a use with no
  confirmed seam. The choice between a refactor and a shortcut in
  `docs/agents/design.md` is no such act: it takes no check away, the
  session decides and records it, and the ticket for the debt goes through
  the issue workflow, whose mutation keeps its own approver. A text this
  entry does not list keeps its words: where it names the owner's approval,
  as `crates/campaign-supervisor/README.md` does for a required counter that
  becomes excused, it binds as written, by the entry of 08:50, until a
  change rewrites it and says why. Three sentences
  of `docs/agents/ci.md` name people or a policy of the product's operating
  procedure and keep `main`'s words: the named human who authorizes each
  writable wave, as the receipt of `scripts/readiness.py` prints; the
  platform owner who fills a platform row and sets `supported`, as each
  row's `owner` in `scripts/hardware-profiles.json`, the comment on the
  envelope in `scripts/hardware-lane.py` and the `platform-row` gate of
  `verification/readiness/failover.json` state; and the owner who sets a
  game-day budget, as the `budgets` gate of that record ("the owner's
  readiness policy") and `OWNER_INPUTS` of `scripts/readiness.py` state.
  Reason: the entry of 08:20 on a tracker mutation keeps an approver other
  than the agent that writes. The rewrite of 08:11 moved these seven
  approvals further, to the acting session itself, which removes the second
  pair of eyes from an act that stops an instance, removes a build, or
  excludes a check. No check
  enforces the rule yet: the controller reads the approver's shape and
  `admit` reads that an `approval` is nonblank. Nor can a review attribute
  an approval by its account: the sessions hold the owner's GitHub login, as
  the table "The rules assume" of `docs/agents/chaos.md` records, so a
  comment of the approver and a comment of the acting session come from one
  login, and a reader holds the approval to what its text states. The
  refusals of
  `scripts/verify-receipts.py` keep older words beside a sentence of the
  guide ("cites the owner's approval", "states the owner's answer").
- 2026-12-03 15:55. An escape row written for a defect that no finding of
  the register's first population reported takes a descriptive id, `escape-`
  and the defect in words, and names the pull request that fixed it in
  `fix.pull_request` alone. A bind escape recorded so joins the exclusion
  `bind-and-failover` while that exclusion awaits its approval. Reason: the
  47 escape rows of the register's first population keep the ids they came
  with, a prefix and a number, and a defect a pull request found and fixed
  in its own work comes with none; the row's gap is the one that exclusion
  states.
- 2026-12-03 16:20. The game-day judge's rule `one-owner-per-tenure` reads a
  second owner of the tenure `roles.json` pins as a contradiction wherever the
  row that names it stands, also where the file holds the version the read
  names and the second owner's row was committed before it. Five assertions of
  the judge's self-test stated `HELD` or unobserved for such a package and now
  state the contradiction, each beside a twin of an earlier generation that
  keeps the former reading. Reason: two rows that name two owners of one
  generation and one count of attempts both stand, and no row reconciles
  them. A judge that counted the second owner only where the file lacks the
  named version would read a pass on the same package with one more row.
- 2026-12-03 16:20. A job inside a head's verdict that ended failing does
  not hold the head where an entry of the campaign's aside file covers that
  check. The entry names the check, its failing run, a cause that lies
  outside the pull request's change, such as a runner that killed the job,
  and what shows that cause; the verdict flags the check with the cause. A
  seat other than the session that acts on the head writes and approves the
  entry: the campaign's lead, or another seat of the campaign where the lead
  acts. The entry lifts no step of the flaky-test rule of
  `docs/agents/ci.md`. Reason: a check that is red for a cause outside the
  head's change says nothing about the head, and the owner's instruction to
  the campaign is "do not let CI be the bottleneck"; the second seat keeps
  the session that wants a head landed from judging that head's red check.
  The entry of 10:15 stated the hold with no exception, while the verdict's
  programs, which lie outside this repository, already made this one. The
  cost: a failed job that an entry covers leaves unread what the same job
  leaves unread when the verdict passes it over, which neither the landing's
  gate nor the run on `main` every two hours reads: the `preflight` or
  `fuzz-smoke` lane, the receipt credit of `campaigns` or `search`, the 11
  cases of `lane-script` that run on x86_64 alone, and the pinned stable's
  rustfmt of `rust-format`. An entry with a wrong cause lets a regression
  that only that job catches reach `main`.
- 2026-12-03 16:36. The `spdk-sys` build skips its install only when
  `SPDK_SYS_BINDINGS_ONLY` names an install record of a target other than
  the build host; it then emits that record's generated output and a library
  that does not exist. Set aside: skipping whenever the target differs from
  the host. Reason: the records of one target can come to name different
  outputs, so the build is told which one it reads, and a cross build that
  has an install of its target keeps every check. The missing library makes
  the mode serve `cargo check` and `cargo clippy` alone: a build fails at
  it by name when it compiles the crate, ahead of a link's undefined symbols.
- 2026-12-03 17:50. The landing's gate runs the `rc11` job as a command of
  its list, with the job's credit, and `docs/agents/ci.md` names that as the
  lane's cover at every landing. The list holds the command since 16:36:44
  on 3 December, and it ran green in the landings of 17:05 and after, as the
  campaign's driver read the gate's lines to the change that wrote this
  entry. Reason: the entry of 03:23 left the litmus tests unjudged at a
  landing, and the lane asks of its host the pinned herd7 alone, which its
  first step checks. Not on record: a red run of the lane on the gate's
  host. The guide took this entry "once its host has run the lane green and
  red with its herd7"; the green half is on record and the red half
  remains, so the table's row says that no run has shown the list to stop a
  landing on this command's refusal.
- 2026-12-03 17:55. In `verification/artifact-maps.json` the statement ledger
  is the obligation catalog `verification/obligations.json`, and a tool is
  a program whose verdict decides a file the map holds under `maps`, or that
  runs or replays one: each checker's judge, the links, census and ordering
  checks, the model runners with their case modules and trace writers, the
  replay tests, the recipe of the patched GenMC checker, the lane and push
  drivers, `scripts/suite-with-selection.py`, which runs the workspace suite
  and hands its run to the selection judge, the workflow `.github/workflows/agent-checks.yml`, which starts
  each checker's lane, pins Kani, Loom and herdtools7 and holds the jobs
  that the catalog's judge admits a record against, and the catalog's judge
  `scripts/verify-receipts.py` with every script it loads. A program that reads a catalog record or a checker's
  declaration and decides a record of its own, as `scripts/readiness.py`
  and `scripts/measurement-frame.py` do, stays outside `tools`, and the
  lanes that sample (the workspace tests, Miri, the sanitizers, fuzz and
  the simulation campaigns) add no artifact kind. The map holds no hunt
  ledger. Reason: the map answers which files a proof, a model or a harness
  covers and which programs decide them. The catalog holds one record a
  statement with its job, its witnesses and its controls, which is what a
  statement ledger holds. The records on measurement and readiness under
  `verification/` stay selected as records, as the default map has them,
  and no file of the repository states the hypotheses of a hunt.
  A file the map moves from a record kind to `tools` changes the stage's
  duty with its class: a change to one shows the tool's verdicts equal on
  the stored evidence, which for a runner is its lane's cases.
- 2026-12-03 18:10. A bindings-only build of the record of an ASan install
  compiles with `cfg(spdk_sys_asan)` and the sanitizer's probe flag, read
  from the record's target line. Set aside: refusing a sanitized record.
  Reason: the build names the record so that it reads what that record's
  own build compiles, the four `cfg(spdk_sys_asan)` items of `shim_tests.rs`
  among it, and a refusal would leave no check of that configuration on a
  host without its install.
- 2026-12-03 19:40, second reason added 20:17. The repository tracks the
  root `Cargo.lock`. Builds, the
  landing's gate and the comparisons of a base with a head then hold one set
  of crate versions, the one the file names. A crate update is a change of
  its own: a pull request that changes the lock file's lines and carries its
  figures. A change to a manifest's dependencies commits the lock file lines
  that follow from it and no others. The file tracked first is what a build
  of `main`'s code resolved at 18:13 UTC on 3 December, SHA-256
  `bb3617889f447be3025b66aec66b1725e892fcd398c24629d6338ae2caeed757`.
  Reason: with the file ignored, each build resolved the newest versions its
  manifests allow at the minute it ran. `rustls` 0.23.48, published at
  18:59:39 UTC on 3 December, deprecates
  `rustls::crypto::ring::default_provider`, and from that minute
  `cargo clippy --workspace --all-targets -- -D warnings` failed at two lines
  of `crates/kestrike-aws/src/wire_tests.rs` on heads that change no
  manifest, so a gate run judged a crate release and no head. Second
  reason: the same release changed what a production client does, with no
  change in the repository. `rustls` 0.23.48 reorders the default key
  exchange groups of its ring provider, from X25519, P-256, P-384 to P-384,
  X25519, P-256. `ureq` 3.5.2 builds its provider from that default, and
  `kestrike-aws` and the reconciler service link it. One tree built with
  each lock file gave two TLS clients: at 0.23.47 the AWS client's
  ClientHello offers X25519 first and a local OpenSSL 3.5.8 server at its
  defaults settles on X25519; at 0.23.48 it offers P-384 first and that
  server settles on P-384, and a server that takes X25519 alone answers with
  a HelloRetryRequest, one round trip more. So each build of the two crates
  that resolved its crates from 18:59:39 on held another client than the
  build before it. The cost: a fix that a dependency publishes reaches the
  workspace through a crate update's pull request alone, and a Cargo command
  without `--locked` rewrites the tracked file where a manifest asks for
  more than the file holds, so a build can leave a checkout with a changed
  file. The fuzz package under
  `crates/kestrike/fuzz` keeps its own lock file ignored: the host that
  builds it resolves it.
- 2026-12-03 19:50. One case of `scripts/test-agent-hooks.py` checks
  `verification/artifact-maps.json` against the tree, and the
  `comment-policy` job runs that file on every pull request. The case
  requires a file for each pattern of the map, a `tools` entry for each
  `scripts/judge-*.py` and a `maps` entry for each
  `verification/*/expected.json` but the two of the barrier scan and the tag
  comparison, which it names and holds to the records. Reason: the map's
  reader stands outside the repository, so a stale pattern or a judge with
  no entry failed nothing, and `docs/agents/writing.md` puts a rule a check
  can enforce into CI or a hook. The two scans read the machine code of a
  linked test executable, where the map's artifacts are proofs, models,
  harnesses and the lists of what their checkers must reach, so the two
  declarations stay verification records, as the map had them, and the
  `judge` entry holds their scripts; a new checker's declaration fails the
  case until the map gives it a kind or the case names it a record. The
  check is a case of a file that CI already runs, so it needs no job, no
  rule of the pre-push hook and no file under `.github/`. The other form, a
  self-test of its own that the hook runs for a change to the map or a
  judge, misses a push that removes another file the map names. The case
  does not compute what an artifact names: a runner, a trace writer or a
  replay test outside the map's patterns stays a reviewer's finding.
- 2026-12-03 21:00. In `verification/artifact-maps.json` a tool's `judges`
  holds each kind that the tool's own commands decide, and a tool that
  starts each judging command of another tool, or loads it and calls the
  function that decides its verdict, holds each kind of that tool as well.
  By that rule the workflow, the lane driver, the suite script, the
  catalog's judge, the TLC and Quint judges, the push driver and the
  ordering check take the kinds of the tools they start, and the map's
  case in
  `scripts/test-agent-hooks.py` holds the table of who starts whom,
  `ARTIFACT_MAP_STARTS`, and fails a list that is short of it. Reason: the
  lists were written kind by kind, and each review round found a driver
  short of a kind that a judge it starts decides. A driver can enable, skip
  or replace that judge's run, so a change to the driver owes the proof for
  every verdict of the judge. A tool that starts one command of another, as
  the push hook starts `verify-receipts.py admit` and the suite script
  `select-tests.py run --cfg ordinary`, holds the kinds that command decides
  and has no row: the started tool's other kinds would be untrue of it.
  Neither has a load for a function that reads and decides nothing of the
  loaded tool's artifacts, as the judges take hashing and lexing from
  `scripts/judge-rc11.py`; the table's comment lists each such load. A file
  that a judge only hashes into a receipt's identity, as the Kani and Quint
  judges bind every tracked source of the compiled packages, gives the
  judge no kind either: the judge decides nothing of that file's own proof
  or model. Those lists stay a reader's trace.
- 2026-12-03 21:30, the hook's reach added 22:53, the paths that stay and the
  scan's three further clauses added 23:35. The repository takes no benchmark,
  profiling output, research notes, experiment log or other research artifact.
  A microbenchmark stays outside in every form, and an end-to-end benchmark
  may live in the tree only where the product needs it there; one that is a
  bench target, or that the scan refuses by its path or a line, is named with
  that reason in `verification/end-to-end-benchmarks.json`. A benchmark crate
  has no entry of its own: it is admitted only in the manifest of an admitted
  bench target or `benches/<name>` path, and a crate under
  `[workspace.dependencies]` has no admission.
  Measuring harnesses, baselines and figures stay in a campaign's work
  directory, and a pull request states its figures as text. This replaces two
  rulings of 08:20: a benchmark that the project keeps measuring no longer
  enters the repository with its baseline, and one that exists only to compare
  or measure alternatives is removed, with no reason that keeps it. Reason:
  the owner ruled so on 3 December, since benchmarks "are just going to add
  bloat" and a microbenchmark "will pollute the repo and codebase", and asked
  for a standing rule. `scripts/scan-research-artifacts.py` holds the part of
  it a program can read. The pre-push hook runs it on every commit a push
  sends and not on the tip alone. Reason: a commit that adds a profiler's
  output and a later one that removes it leave the file in the history of
  every clone, and a removing commit is the first repair a refused tip
  suggests. The cost: such a push passes only after its unpushed commits are
  rewritten. Four things that the rule's words could be read on stay, by the
  ruling of the campaign's lead on 3 December, and the scan refuses none of
  them, so none takes an entry of the list file. `verification/measurement/`,
  the warm-recovery measurement frame with its scripts and their self-tests,
  holds the predeclared outcomes, statistics and policy of an end-to-end
  measurement, and a CI gate runs it. `verification/reach/measure.sh`, its
  test and the reach tool's `measure` and `compare` modes write into the reach
  register which outcome variants a run constructed, so they are a
  verification tool for the register, which its maintainer runs. `chaos/loop/`
  holds records the chaos contract names, and `chaos/approval-policy.md`
  defines a stop as a file under it; the contract's run evidence under
  `chaos/runs/` and its receipts under `chaos/receipts/` stay with it, as
  `docs/agents/chaos.md` lays them out. The open-loop hit gate
  (`crates/kestrike/src/net/host_pair_tests/hit_gate.rs`, judged by
  `scripts/hit-gate.py`) is the product's acceptance measure for hit latency
  and a test cell of the hardware lane. One file left:
  `verification/plants/score.json` was the record of one hand run that no
  program read, and the plant runner now writes its score to
  `target/plants/score.json`, which the repository ignores. The scan also
  refuses a Rust file with a `#[bench]` or `#![feature(test)]` line, a
  benchmark crate in a manifest's dependency tables and a path with a
  component named `bench` or `benchmarks`. Reason: a benchmark module under
  `src/bench/` with its harness crate passed the first three clauses.
- 2026-12-03 22:00, corrected 2026-12-04 04:10. The deploy gate reads a hold
  of a shard's owner through
  the blocker of its view: `ZoneLoop::gate_view` names the hold from the
  survey's records (`plan::owner_hold`) ahead of the blocker the survey
  prints, and `ShardFact` gains no field for it. Reason: the plan names one
  blocker a shard and answers a volume state, `SelfSuspect` or
  `QuorumUnreachable` on a `Protected` shard whose lost owner's standby can
  gather no quorum, `StandbyUnknown`, `OwnerNotReady` or an enrollment
  blocker ahead of the owner's hold. Under those labels the gate read no
  hold of a watched transfer's outgoing owner and admitted until the
  progress bound: no held restart while the owner reads live, and no
  recorded-holder or device hold of the owner's last report under
  `OwnerNotReady` and the two `Protected` labels, where the owner reads
  other than live. The gate's rule already halts on the
  hold's label under any state, so the view is the one place that lacked the
  reading. A field of its own on the fact, read in `Gate::halt_input`, gives
  the same halts and adds a read for every shard on every gate tick, which
  the gate's tick measures show as a rise; the view's form leaves the gate's
  machine code as it was. The cost that remains is the view's read of the
  owner's entry, once a shard on each tick of an open deploy phase.
- 2026-12-03 22:50. `Gate::canary` recognizes the retry under check by the
  position of the row it replaces, which `Gate::retry` hands to the check,
  and derives a replaced row's retry identity only for a check of another
  action. Reason: the retry step derives that identity itself, and the canary
  rule derived it a second time on the same tick, one SHA-256 block more for
  each retry. Two other forms were weighed. Keeping the last derived identity
  in the gate spares the digest on every later check too, and grows the gate
  by 48 bytes. Finding the retry by its host, shard and kind derives nothing,
  and names another row than the identity names where a log holds two
  identities for one action. The cost that stays: while a replaced row leads
  its release, each check of another action derives that row's retry
  identity.
- 2026-12-03 22:50. No handle of a thread is dropped in product code: a
  handle is joined, or kept by a value that joins it later. The two helpers
  of `kestrike-aws`, the credential refresh and the name lookup, run on
  long-lived worker threads that their owner keeps (`workers::Workers`): at
  most two for a `Role` and four for a `Lookup`, started when a call finds
  none idle. A call that finds every worker busy is refused with
  `WouldBlock`. The owner's drop joins its idle workers and leaves a worker
  that is inside a request to a process list, which a later drop joins.
  Reason: a dropped `JoinHandle` calls `pthread_detach`, which in glibc 2.34
  to 2.42 reads the thread's descriptor after it has marked the thread
  detached, and a helper that exits in between has freed it; with a thread
  held there, both sites died by signal 11. Of the shapes that drop no
  handle, the workers read fastest on the measuring host, faster than
  `main` and than a thread created detached through `pthread_create`, and
  they need no `unsafe` code; the rule that a fix makes nothing slower
  decides for them. The cost: each client keeps its workers for its
  lifetime, one refresh worker and one lookup worker in the steady state,
  and a refresh that would have had a thread of its own on `main` is
  refused while both of its role's workers are still inside requests of
  earlier refreshes.
- 2026-12-03 23:15. `blotter`'s teardown and failure paths hand the handles
  of the threads they cannot wait for to one process list, `net::unjoined`,
  in place of dropping them: the shutdown coordinator's own handle, the
  error logger's, the gateway resolver's, a detached pool's workers, and
  the threads of an abandoned bus, connector chain, gateway and replica.
  The coordinator, the error logger and the resolver join the list's
  finished threads as their last act, after they have published what a
  caller waits for, and a list that reaches 256 handles starts a thread of
  its own to drain it. A pool whose worker cannot start joins the workers
  it started. Reason: those paths must not join where they stand, since
  the caller can be one of the threads and a join waits for thread-local
  destructors, which are caller code; a dropped handle detaches a thread
  that may be exiting, which is the fault of the entry of 22:50. The cost:
  a kept thread's stack stays allocated until a drain joins it, and each
  shutdown runs one join more on its coordinator. The last drop of a pool
  without `close` still drops its workers' handles: keeping them read
  slower in a loop that creates and drops a pool, so that change waits for
  the owner's word.
- 2026-12-04 00:27, the reason for the memo's owner restated 06:15. The
  store client keeps the decode of the last volume record its periodic read
  decoded and skips the decode where the stored bytes
  equal the kept ones (`Client::read_volume`, called by the serving owner's
  View and a waiting host's role read). The volume format stays 4. Reason: a
  record that names its shard and holds unbound events decodes more bytes at
  every periodic read, and the kept decode brings both reads under their cost
  before the record named its shard without a new stored format, which would
  take two releases and a step no rollback crosses. The skip is safe because
  the comparison covers the decode's whole input and the decode reads nothing
  else; one encoding a record only makes an unchanged record hit. The cost
  accepted: a read that finds the record changed pays for the failed
  comparison and the copy of the new value into the memo, and the record
  changes at an attach event, an enrollment and a pair drop while it is read
  once a period. The memo lives in the client and not in the two callers.
  The bytes do not decide that: `Client::read_census` applies a memo its
  caller holds at the decode, with no copy of the bytes and the same return
  type, and a volume read could take one the same way. The callers decide
  it. The View runs on the lane thread, which holds the client, so a memo of
  the serving loop would travel in `Job::View` and `Done::View` or stand in
  the lane thread's state, and a waiting host's memo would pass through
  `wait_with` to `survey`. The client is the one value both paths hold
  already, so the memo in it needs no second owner and no new parameter.
  A form that copies a changed value into the memo only at the first read
  that finds it standing was not built: it moves the copy and saves nothing
  where a record stands for two reads. The memo's record in
  `verification/obligations.json` cites #2588, the specification under
  which the volume record came to name its shard: the memo answers the read
  cost of that change, and no issue states the memo's own property. A
  specification of its own, once one exists, replaces that number.
- 2026-12-04 00:30. The fleet model takes the time of a capture from the
  media: the World samples the checkpoint slots after each turn of a tenure's
  serving duties, and a capture counts for a rule where the shard record stood
  below the store version of its Publish when the slot last took new bytes
  (`hosts::captured_by` in
  `crates/kestrike/src/net/takeover_history_tests/fleet/hosts.rs`). Reason:
  the World observes a capture only once the record names its checkpoint, so a
  time taken at that observation, or from the first version that names the
  checkpoint, holds for every run and judges no implementation; the media's
  bytes are the one source a Publish does not write. The time stands with the
  cut and not with a `Captured` row, since a cut of no entry has no such row.
- 2026-12-04 00:50. The worker sets of `kestrike-aws` hold four more
  rules. A lookup's timeout runs from its call, and a new worker's thread
  starts outside its set's lock, so no call lasts longer for another call's
  thread start. A call joins no thread: a worker whose thread has ended
  leaves its set for the process's orphans, and only the drop of a set and
  the making of one join. No set starts a worker while sixteen orphans are
  still inside their jobs (`workers::LIVE_ORPHANS`), so a process whose
  owners alive at one time hold `n` workers has at most `n + 15` worker
  threads. A join forgets the payload of the panic that ended its thread.
  Reason: three readers of the module's drop and exit paths found that a
  lookup could last its timeout plus the time of a thread start or a join;
  that a join, which waits for thread-local destructors that nothing
  bounds, ran on a call's path under the set's lock; that the cap of a set
  is of one owner, as the count of `Lookup` on `main` is, so owners made
  and dropped while their jobs hang kept a cap's worth of threads each; and
  that a payload whose drop panics unwound through the joining code and
  dropped the handles it held. The cost: a call that needs a new worker is
  refused with `WouldBlock` while sixteen orphans are in their jobs,
  whichever owners left them; a finished thread's stack stays allocated
  until a set is made or dropped; a forgotten payload's memory is not given
  back; and a worker whose job's payload panics as it drops still ends its
  thread, which its set replaces.
- 2026-12-04 00:58. Step K2 of `RB-attach-slots` starts the stopped process
  again at once whichever role the shard record read after the stop names
  its host in, and states by the host's latest entry on the volume record
  what the start brings; for an `Ended` entry the roll-forward ends at an
  escalation. The other option was to hold the start until the records
  change. Reason: a restart or a standby wait over an `Ended` entry issues no
  device command, so the start brings back no registration, while a standby's
  start that waits for the owner's pair drop waits for a write the owner
  withholds as long as the record names the host.
- 2026-12-04 01:10. The status builder keeps the runs of ENROLLING-PAST in a
  vector ascending by shard, and each tick's builder fills the list the last
  tick replaced. Its sibling memories (`since`, `held`, `stale`) stay maps
  that each tick builds anew. Reason: a zone whose shards enroll rebuilt the
  map on every tick, which cost one allocation and the map's insert and drop
  paths a tick; the reused vector allocates nothing once two ticks have run.
  The siblings hold an entry only for a shard with an exception row or a
  stale claim, which a settled zone does not have, so they keep the simpler
  form. A cursor that follows the feed's order was measured and left out: on
  a zone of eight shards with four enrolling it saved 24 instructions a tick
  more, for a field and two branches more in the builder and a compare more
  for each shard that holds no run.
- 2026-12-04 01:20. The selection judge counts a passing or ignored case
  whose outcome line another writer wrote into, and
  `scripts/suite-with-selection.py` keeps the suite's two streams one file.
  The judge counts the case where libtest's write of its name stands whole
  on a line of its target, the word stands behind the name ahead of
  libtest's next line, and the names that read plus the names found so
  equal the count of the target's summaries. Reason: libtest writes an
  outcome line in three writes, and a child of a case that writes on the
  standard error it inherits writes between them, so at the landing gate of
  00:17:30 on 4 December a suite that passed read one outcome short of its
  summary and was refused. The other cure, two files with standard output
  alone for the judge, was not taken: Cargo names each target on standard
  error and the target's binary prints on standard output, so standard
  output alone names no target, and two files do not keep the order of a
  header and the lines behind it. The lanes hand the judge a pipe with both
  streams, and a cure in the judge reads their runs the same way. The judge
  asks for the word beside the count, so that a name with nothing of the
  word behind it counts no case; and it asks for the count, so that a
  failed, skipped or filtered case is counted by no line that names it. The
  word is read by its letters, because another writer's text can stand
  against it on both sides, so the count is what holds a counted case to
  libtest. The cost: two judgments count no mixed line and refuse such a
  run as before. The qualified judgment's rows give a case the lines up to
  its outcome line, so a qualified lane with a writer that outlives its case
  is refused. The qemu judgment reads a guest console, where under
  `--nocapture` the case's own lines and the kernel's stand between a name
  and its word and the console can lose the word and keep the summary:
  letters behind a name there do not show the word, so a kernel line
  written into the outcome line refuses the run, and the control of a case
  whose outcome never arrived stays refused whatever the case printed. The
  first form of this change read the console too and credited that control
  where a line of the case held the letters `ok`; a review of pull request
  2946 found it. The gate's list holds the script as its suite
  command since 23:35 on 3 December, as the campaign's driver stated to the
  change that wrote this entry, and `docs/agents/ci.md` names that cover.
- 2026-12-04 01:25. The rollout gate keeps its reading of a zone host that
  holds an unreleased restart: the host is exempt from the unknown-build hold
  whatever its report reads, a fresh report that names no build as well as a
  missing one (`Gate::unknown_build`). A late review proposed the other
  reading, under which only a missing report is exempt, so a fresh report
  with no build on a restarting host holds the wave's next admission, a retry
  and every other restart's delivery `Stale`. A change that built the second
  reading stays unmerged. Three readers compared the two over the states in
  which they differ, each a host that holds an unreleased restart while its
  fresh report names no build. They found no state in which the second
  reading is safe and the first is not: under the first a restart's request
  still reaches a host only while that host names a build, the wave goes on
  inside the host cap, and a restart that cannot verify halts the gate
  `ProgressUnverified` on the same tick under both. They found states in
  which the second reading stops a wave the first finishes. A restart of a
  healthy host, admitted one tick ahead of the report while the reporting
  host's own restart had resumed in place, is never sent and halts the gate
  `ProgressUnverified`. A wait that outlasts the authorization leaves the
  wave to a new `Start`. And a host that stops reporting ends the wait with
  no build named. Reason: the second reading adds a halt on a healthy host
  and holds that end only by the controller's or an operator's act, and it
  takes no unsafe step away. The doc of `Gate::unknown_build` states the
  first reading's bounds and `rollout_tests/unknown_build.rs` holds them.
  Where the restart of a host that never names a build resumed in place,
  neither reading finishes the wave: the gate holds `Stale` under the hold
  alarm until a report of that host names a build. Unverified: that a shipped
  host process reports one build identity for one process life.
  `Agent::new` takes its `BuildIdentity` once and seals it into every report,
  and the workspace holds no production caller of `BuildIdentity::running`,
  so no code shows which process's executable a host's report names or when
  it is read. The comparison assumed that a process which names no build
  names none until another process replaces it.
- 2026-12-04 02:05. `failover::poll::own_ended` is `#[inline(always)]` and
  takes `own` by reference. Reason: the rule has two callers, `recorded` and
  the lineage arm's volume read of a restart, so the compiler kept it a
  function of its own, and `recorded`, which judges it for each volume
  record an owner's poll, a restart or a takeover reads at `E > 0`, paid a
  call for a rule that stood in its own body before the rule had a second
  caller. The attribute makes each caller hold the rule again. The
  reference keeps `recorded` from loading every field of `own` at its
  entry, ahead of the clauses that read them: with `own` by value, under
  `#[inline]` or `#[inline(always)]`, or as an `Option` of a reference,
  `recorded` ran one instruction a call more than it did with the rule
  written in its body. One text of the rule stays; a copy of it in
  `recorded` would be a second.
- 2026-12-04 02:30. `RecoveryTimes::of` is compiled as a function of its
  own (`#[inline(never)]`) and keeps its form: the retained time is the
  start of retained readiness where that equals the live time. Reason: its
  caller outside tests, `Owner::report_entry_at`, builds the whole entry in
  one function, and with this body inlined there the body's shape decided
  how the compiler assigned that function's registers. The form that dropped the
  retained time's order test after the load ran fewer instructions on its
  own lines and more in the entry as a whole, the added ones register
  copies on a line of the builder that no change touched. Out of line, one
  report entry takes fewer instructions and less time than with either form
  inlined, and the library's machine code stays as it was: a build that
  links the library already calls the function across the crate boundary.
  The other form tried takes the retained time from the live time where the
  two recorded ticks are equal. Inlined it took fewer instructions and more
  time for one entry; out of line it took a few instructions fewer and more
  time than the text that stands, so the conversion keeps the text its
  tests were written against.
- 2026-12-04 03:30. The last drop of a `blotter` pool without `close`
  keeps its workers' handles in `net::unjoined` too, and a worker that
  reads its queue disconnected drains that list as it leaves. This
  replaces the last sentence of the entry of 2026-12-03 23:15: the cost
  it names was ruled on in the owner's place, under the rule that a fix
  makes nothing slower. Reason: the site was the one place left in the
  crate that detached a thread which could be exiting, the fault of the
  entry of 22:50; the path runs once in a pool's life; and measured end
  to end the change read within a tenth of a percent of `main`. The cost:
  a loop that starts a pool, runs one task and drops the pool reads
  slower, because a kept thread's stack is not free for the next thread
  until a join. The pull request that made the change holds the figures.
- 2026-12-04 03:31. The drain that `net::unjoined` starts at 256 handles
  runs once and is not rescheduled for threads that finish after it. Such
  a thread stays in the list until the next drain: the next `keep` at the
  bound, or the last act of the coordinator, the error logger, the
  resolver or a pool's worker whose queue has disconnected. So the stacks
  the list holds between two drains are bounded by the threads that ran at
  the first and those kept since, not by 256. Two shapes were refused. A
  drain that stays scheduled must poll, since a kept thread tells nobody
  when it ends, and it would poll for as long as 256 handed-over threads
  run, which are the threads that may never end. A drain that blocks in a
  join hangs behind the first thread that never ends and holds off every
  later drain. The cost: a process that hands over many running threads
  and then never keeps a handle or runs one of the draining threads again
  holds those threads' stacks until it ends.
- 2026-12-04 03:58. The rule of 2026-12-03 22:50 holds on every return
  path of product code. It does not hold on four paths where a panic
  unwinds through code that holds handles, which drops them:
  `campaign-monitor`'s `parallel::each`, `campaign-supervisor`'s
  `campaign/threads.rs`, and `kestrike`'s `bind/rings.rs` with
  `bind/walk.rs` and `bind/identity.rs`. The three threads of
  `campaign-monitor`'s event loop keep their handles now, in the late list
  of `source`. Reason: the input reader ends at once when a read fails, so
  a handle dropped at its start could detach a thread that is exiting,
  which is the fault the rule exists for. The four panic paths are reached
  only by a panic of the thread that holds the handles, and the change
  that closed the return paths did not rework unwinding; they stay named
  here so that the rule is not read as wider than the code.
- 2026-12-04 04:20. `Zone::admit` judges a start's attach through one test
  that returns the start credit of an attach nothing stops, or the hold or
  window that stops it, takes the start's key by reference and reads the
  holds ahead of the start map. Reason: the test returned a pair, what stops
  the attach and its credit, and took the key by value, so the admitted path
  passed the test a copy of its key and carried both halves of the pair, and
  a held tick looked each new attach up in the start map before it read the
  hold. The pair came with pull request #2765 and added 102, 105 and 495
  instructions to a plan on the three plan measures of pull request #2949,
  which records the command, the host (an m8g.2xlarge, aarch64, release
  profile) and both commits. This form spares all of them: the three
  measures read 5, 17 and 4 instructions under the build without the pair.
  Two other forms were weighed, and each spares less. Passing the key by
  reference alone keeps the pair and spares a tenth of the instructions the
  pair added to a plan. Writing the admitted path's hold and window tests in
  line, with the shared test left to the waiting pass and to a start past
  the in-flight limit, spares three fifths of them and states the rule in
  two places. The plan is the same for every input.
- 2026-12-04 04:25. A volume counts the free commands of its read share,
  `read_free`, and no longer the held ones. Reason: the terminals call tests
  the share for full ahead of the terminals it takes, as the tick does, and a
  count that reaches zero reads one field where the comparison of the held
  count with the share's size read two. The turn's two tests then cost what
  the tick's one test cost, and each read submit's test costs less. The write
  share keeps its held count, which `write_room` adds to the metadata slots
  no command claims.
- 2026-12-04 05:05. The fleet model's capture bound reads the store version of
  the Publish and of no later version that names the checkpoint
  (`hosts::captured_by`). The other option was to keep the refusal of a
  naming version that holds no store version of its own, which the checkpoint
  rule made before the bound read the media. Reason: a later version stands
  behind its Publish by the order of the history, and a run's report holds one
  store version for each version of a history (`Cell::history` and
  `Cell::history_versions` read one list), so the refusal is a clause no run
  can fail, the kind the bound's change takes out. The intake row
  `contract-change-2947` states the refusal that left, and
  `a_replacement_s_first_tenure_rolls_at_its_fourth_capture_start_and_restarts_warm`
  holds the report it admits.
- 2026-12-04 05:13. `took_over` reads a wave restart's own host as it reads
  a transfer's target, and a restart's reading is the recovery kind
  `takeover` on a record above the admitted attempt count. Reason: a
  restart's record names its own host before and after, so a takeover of the
  shard by its standby and back that no tick read shows no owner change, and
  the gate released the restart. Three choices were weighed. The count bound
  is written for the restart's reading alone: a transfer's record names its
  target only above the admitted count, so the bound would change no
  reachable grade of a transfer, and leaving it out keeps the transfer's
  predicate as it was on every input. The bound is the admitted count and
  not one above it: no chain of legal writes puts a takeover by the
  restart's host on the count its own bump ends on, and a host that reports
  one there ran no restart of the gate's, so the gate halts there too. The
  reading stands ahead of the floor in `grade`, and a restart's floor
  compares the two counts without a checked addition: of the forms measured
  on the gate's ticks this one adds no instruction to the tick that reads a
  restart's evidence, where the reading behind the floor added four. The
  cost that stays: every grade of a restart's entry reads the recovery kind
  once.
- 2026-12-04 05:32. `parse_first` of `failover::restart` takes its parameters
  as the own pair, the Report, the limits, the bounds and the rows. Reason:
  the library exports the function for the instances of `Restart::run`, and
  in that order the Report, the limits and the rows arrive in the argument
  registers of the parse it calls, so the exported function moves none of
  them. The order is judged by the release library's text, the build that
  ships. Another order was weighed, the Report first and the bounds last. It
  reads eight instructions fewer a restart in the `cfg(test)` build, where
  the function is internal and the compiler gives it another calling
  convention, and five more in the release library, so it was not taken. No
  order is the shortest in both builds: the two conventions pass the return
  slot in different registers, and the Report stands in place in one of them
  alone.
- 2026-12-04 06:24. `routed` in `scripts/readiness.py` gets no path of the
  guide whose text it reads, and an investigation guide stands in
  `docs/runbooks/failover/` itself. `routed` reads a procedure's name as
  its path below that directory. `runbook_file` admits a runbook below a
  directory of it, and a link that a guide there writes from its own
  directory to a procedure beside it would reach no procedure, or the
  procedure of that name in `docs/runbooks/failover/` itself, so the gate
  would not hold the linked procedure to the isolated-live or game-day
  rung. Reason: no guide and no procedure stands below a directory, so
  `routed` reads every committed link at the file it names, and resolving
  links from a guide's directory would be code for a layout the tree does
  not hold. Two tests of `scripts/test-readiness.py`, which CI runs, guard
  it.
  `RouteGuides.test_every_committed_alarm_row_is_routed_and_every_paging_row_reaches_a_procedure`
  holds each guide's file to `RB-route-<route>.md` in the directory, so
  it fails on any guide that moves.
  `Runbooks.test_the_committed_guides_route_each_paging_alarm_to_the_procedures_its_decision_row_links`
  fails where `routed` differs from a paging row's links as resolved from
  the guide's own directory. A change that moves a guide below a
  directory gives `routed` the guide's path in the same change.
- 2026-12-04 06:26. RB-wave and RB-rollback keep each value of the deploy
  gate's reason as its label, the form the sealed status prints behind
  `zones.gate.reason`, and are not brought to the variant names that
  `gate.reason` of `status.json` prints. Reason: no step directs a wrong
  act by a label. RB-wave step 3 names both places to read the gate,
  states both forms and shows a pair, RB-rollback defers to it, and the
  `wave-halted` row of RB-route-deploy, which pages into RB-wave, states
  both forms as well. The label of each of the 36 reasons is its
  variant's name in kebab case, so the two forms name one reason. No
  sentence of a runbook gives a label as what `gate.reason` prints, and
  no command of one names that field. A reason is also the word of a
  command's decision, which no production surface prints, so under
  variant names the two files would write one reason two ways. A state
  reads otherwise, as `status.json` prints it, because the runbooks name
  the field `gate.state` beside its value.
- 2026-12-03 22:03. The bind walk's recheck makes no comparison of its own.
  `Walker::threads` notes whether `kcmp` placed the first listed thread on
  the leader's table, and the recheck of a closing pass reads the table
  under the process's ID once more where it did not and that thread remains
  as its witness. Reason: a comparison in the recheck added a `kcmp` call to
  every recheck of every process with a second thread, and a form that kept
  every thread's answer changed what the walk allocates and read slower
  than the base on the common walk. One flag adds no read and no allocation
  there. A process whose first listed thread holds a table of its own takes
  the read though a later thread shares the leader's table. A round makes
  no such read: a closing pass follows every round and compares the threads
  again.
- 2026-12-03 22:03. Over a process table whose IDs `kcmp` does not resolve, the recheck of a
  closing pass reads the table under the process's ID once more for every
  process with a second thread. Reason: no comparison names the tasks such a
  table lists, so nothing shows that a leader has not moved onto a table of
  its own by `unshare(CLONE_FILES)`; the ring pass reads that table twice a
  pass for the same reason.
- 2026-12-04 03:15. The loss model `quint/loss.qnt` starts one first volume
  provisioned and the other active: volume 1, shard 1's, holds the unused
  record `Reconciler::provision` leaves, and volume 2 stays a first volume in
  use. Its typed flip admits the other shard's first volume whatever its
  record reads. Reason: the product holds both records of a first volume, and
  the spare naming's refusal of an unused record that names no shard needs
  the first. Every root and nearly every recipe of the model works on shard
  1, so with volume 1 provisioned each flip the searches and the directed
  traces take displaces a provisioned record, and the flip's write that
  leaves it active is searched and replayed. With volume 2 provisioned no
  root reaches a flip that displaces it. With both provisioned no search
  holds an active first volume that names no shard, the record a retirement
  and a flip meet for a volume in use.
- 2026-12-04 03:30. A bind's early in-use check ends each reading of the
  process table with its rounds, and the check before the controller's
  move keeps the closing passes. Reason: a bind made six closing guards
  where the three before the move decide what the move may do, and each
  guard is a pass over every table and a wait. The early check gives up
  one refusal: a namespace held only in the copy of a table whose task the
  host has yet to enter passes it, and the bind is refused at the second
  capture, with its record removed, in place of ahead of its locks. The
  entry
  `docs/decisions/2026-12-03-2203-the-recheck-makes-no-comparison-of-its-own.md`
  says that a closing pass follows every round; that holds of the check
  before the move, and the early check leaves the read it names to that
  check. Other forms were weighed by measure and a panel: one check a bind,
  held by its claim, gives up a plain open made between the two captures,
  which the claim does not refuse; a shorter wait gives up a task the host
  counts later than the wait.
- 2026-12-04 03:30. The early check's form travels as one flag, `closing`,
  from `Binder::preflight` through `Host::check_unused_through` to
  `Host::opened_through` and `Host::registered_through`, and the walk's
  `ended` takes its guard as an option. Reason: the other shape, each
  reading split into its rounds and its closing guard as two calls that
  the check composes, moves the walk's state between two calls and
  touches every caller of the three readings; the flag touches four
  functions and one test call. The debt it leaves: two functions forward
  the flag without reading it. A form of the guard that shares one wait
  among the three readings needs the split and should take it then. No
  ticket is published for it: this run has no approver, and its report
  holds the draft.
- 2026-12-04 04:11. `Walker::threads` keeps comparing a process's threads in listing order, and
  the recheck of a closing pass reads the answer of the first listed thread
  alone. A copy that a leader installs between that comparison and a later
  thread's, in the last closing pass, is read by no pass, and the walk's
  documentation states that as part of its premise on an installed copy.
  Reason: comparing the first listed thread last would close that span at no
  further read, but it changes code that every process of every walk runs, and
  the walk's measured figures are those of the code as it stands. The span
  lies between two `kcmp` calls on one process, where the premise that stays
  either way, an install behind the last comparison, spans the rest of the
  pass and the wait of `ENTRY` behind it.
- 2026-12-04 04:13. The release profile builds each crate as one codegen unit
  (`codegen-units = 1` in the root manifest), and `cargo bench` and
  `cargo test --release` inherit the key. Reason: a change of production code
  is judged on a one-unit build, because under cargo's default of 16 units an
  edit moves the cut between a crate's units and with it the instruction
  counts of paths the edit never names. The build that shipped had 16 units,
  so a head could read no slower where it was judged and slower where it
  shipped. One build is now measured and shipped. The cost is the compile:
  a crate's code generation runs on one thread and the compiler holds the
  whole crate at once. LTO and `opt-level` stay cargo's defaults, and a build
  root outside the workspace (the fuzz package, the reach tool, the GenMC
  kernels) keeps its own profile.
- 2026-12-04 04:50. The binder's fault case `rollback/discard-failed`
  declares, beside the deadline every case shares for its steps, the waits
  its binds cannot run without: three waits of the entry span for each of
  its twelve binds. Reason: a deadline that a sound tree misses under load
  reads as missing evidence, and the case's floor of waits took most of
  the shared deadline. Giving every case its own count of waits was
  weighed and left: no other case waits more than a quarter of the shared
  deadline.
- 2026-12-04 04:55. In a closing pass of the bind walk, the first listed thread that `kcmp`
  placed on the leader's table shows which table the process's ID names when
  it started before the walk, whether or not the `task` directory lists it
  first. `Walker::threads` keeps that thread's ID in place of the flag of
  `docs/decisions/2026-12-03-2203-the-recheck-makes-no-comparison-of-its-own.md`,
  and the recheck reads its start tick where it is not the recheck's witness.
  This replaces that entry's sentence on a later thread that shares the
  leader's table. In
  `docs/decisions/2026-12-04-0411-the-walk-keeps-its-comparisons-in-listing-order.md`
  the one answer the recheck reads is then that thread's, where it was the
  first listed thread's, and the span that entry leaves to the walk's premise
  lies between that thread's comparison and a later thread's. Reason: the
  proof is the one the flag rested on, that two tasks from before the walk on
  one table have shared it since before the walk; one ID changes no
  allocation, and the common process makes the reads it made. A process with
  no thread on its leader's table still takes the read, as does every process
  with a second thread over a table whose IDs `kcmp` does not resolve: nothing
  a reader of procfs can ask tells the table the ID named at the walk's first
  read from a copy the leader installed since.
- 2026-12-04 04:55. The walker of a closing pass, and no longer the process it rechecks, carries
  that the pass is a closing pass. A process the pass walks from its leader's
  table, as one its listing reads under another start tick than the rounds
  read, or under none, is rechecked as the pass's other processes are. Reason:
  the read that begins such a walk precedes the pass's comparisons, so a copy
  the leader installed between the two was read by no pass.
- 2026-12-04 05:05. `Layout` is four-byte aligned
  (`#[repr(Rust, packed(4))]`), and a compile-time assertion holds
  `VolumeRecord` at 112 bytes. Reason: the
  record's shard, four bytes, took the record from 112 to 120 bytes, since
  `Layout` ended in four bytes of padding that no neighboring field can use.
  A zone observation holds three records a shard and the store client moves
  a record for each read, so every tick and every recovery paid for the
  eight bytes. Three other forms were weighed. A `VolumeId` without its
  `vol-` prefix saves four bytes and can no longer lend its name as a
  `&str`. One field for the record's four one-byte enums and its force mark
  changes every literal of the record. Boxed slices for the pairs and the
  events save sixteen bytes and take `push` from every writer. The cost that
  stays: code reads a field of a `Layout` by value, since a reference to
  `units` may be unaligned and the compiler refuses it.
- 2026-12-04 05:05. `Zone::choose` builds its two candidate lists through
  `presized`, which allocates once, at the first candidate, for the count that
  bounds the list. Reason: a list collected from a filter starts at four
  entries and doubles, so a choice among 32 hosts reallocated five times.
  The bound is the zone's host count for the eligible hosts, one where the
  caller fixes the host, and the count of eligible hosts for the attachable
  ones. The cost that stays: a zone where few of many hosts are eligible
  asks for more bytes in its one allocation than the collected list did,
  eight bytes a listed host against 32 bytes for up to four candidates.
- 2026-12-04 05:10. A retry that another unreleased action of the gate
  refuses `Busy` holds the zone. `Gate::retry` reads `Held` with `Busy` where
  another unreleased action holds the retry's host, or its transfer's target,
  as its own host or as its transfer's target, and waits in `Verifying`, as
  before, where the host's own report shows an exit or a roll in progress.
  Reason: a rebuilt log can leave two unreleased actions on one host, which
  no admission does. Where both resumed in place, each retry was refused for
  the other on every tick and the gate read `Verifying`: no admission, no
  halt and no hold alarm, for as long as both rows stood. Two other forms
  were weighed. A rebuild that refuses such a log stops a reconciler at its
  start. A hold only for a second restart of the retry's own host leaves the
  same wait where one of the two actions is a transfer from the host or onto
  it. The reason stays `Busy` and no reason is added: its text names a
  host's unverified action, nothing emitted `Held` with `Busy` before, and
  the status schema accepts the pair.
- 2026-12-04 05:20. The deploy gate may refuse to release a completed planned
  transfer. Its release waits on a reading a tick can miss, and that a
  completed transfer may never offer: the target's completed lineage recovery
  at exactly two attempts above the admitted count, read once and kept
  (`recovered` in `failover/rollout/grade.rs`). A transfer whose target
  reports no recovery kind, or whose record no tick read before the target
  bumped again, keeps its slot until an approved `Abandon`. So does one whose
  target's lineage arm held after its bump, with every tick read: the refusal
  consumed one attempt, or a bump of unknown outcome committed late, and the
  rerun completed the arm one attempt higher (`failover/restart.rs`). Reason:
  the record is the same after a completed transfer and after a takeover by
  the target that followed the owner's restart in place, and no wrong release
  outranks a refused legal act that an `Abandon` ends. While the former
  owner's host is live the runbook holds no target proof for that `Abandon`
  yet (RB-wave step 7), so the act then ends at an escalation. A lineage recovery one
  attempt higher is not accepted either: the target's restart leaves the same
  after the owner's restart in place and a takeover write of the target that
  ran no further. A stamp of the last
  owner change in the shard record would make the evidence a fact of the
  store and outlast a gate rebuild; it changes a persisted format and is not
  built. Without it a rebuilt gate holds no kept reading for a transfer it
  restores, and releases it only where it reads both readings itself.
- 2026-12-04 05:45. One workspace crate, `kept-threads`, holds the list of
  thread handles that are kept and joined once their threads have finished
  (`Kept<T>`), the worker sets on top of it (`Workers`), and what their
  tests share behind the feature `test-support`: the count of detached
  threads, the hold of a thread start, and the supervisor of a case that
  runs alone in a child process under a deadline. The five lists
  (`net::unjoined`, the worker sets' orphans, and the late threads of
  `sim-host`, `campaign-monitor` and `campaign-supervisor`) and the four
  copies of the detach counter stand on it. Reason: five copies of one loop
  and four of one file had begun to differ, and no test showed that no
  handle drops on every interleaving; one implementation is modelled once,
  by the Loom kernel `kept_model`. A join gives each thread's result to its
  caller, so each list keeps what it did with a panic's payload: two forget
  it and three drop it. Each list's bound stays at its site: the drain at
  256 handles in `net::unjoined`, the sixteen unfinished orphans in the
  worker sets. `Workers` left `kestrike-aws` because the kernel compiles
  it against stand-ins for a handle's `is_finished` and a channel's close,
  which Loom 0.7.2 lacks, and the stand-ins stay private only where the set
  and the list are one crate. The Loom lane takes a module's crate from the
  inventory's `target`. The cost: `blotter` has a path dependency inside
  the workspace; a test executable that links the feature defines
  `pthread_detach` and `pthread_create`; and the kernel's verdict rests on
  the stand-ins' account of a thread's end and a channel's close, and
  reaches no thread that panics.
- 2026-12-04 05:48. A decision is recorded as one new file,
  `docs/decisions/YYYY-MM-DD-HHMM-<slug>.md`, named by its UTC time, and a head
  leaves `docs/DECISIONS.md` as `main` holds it. `scripts/fold-decisions.py`
  writes the record at a landing: the text that stood ahead of the first fold,
  byte for byte, then one bullet for each entry file in the order of the file
  names, then a last line that counts the standing lines and gives their
  SHA-256. An entry file does not change after its landing; a correction is a
  new entry file that names the entry it corrects. Reason: every head appended
  to the one file, so each landing put every other open head in conflict with
  `main` and cost it a merge and a new review, while two heads that add two
  files merge clean. The bullets stand behind the standing text and not among
  its entries by time, so no fold moves a line that stood. The last line pins
  the standing text because the fold reads a work tree and no history: a record
  that a hand changed would otherwise fold without a word.
- 2026-12-04 06:00. The bind tool keeps the handles of the threads a call
  starts in an array of the call's frame, lends `joined` the slots it filled,
  and joins them under a guard that also joins when the call's own share
  panics. Reason: the `Vec` that held the handles asked the allocator for 96
  bytes a walk round and a write-combining check on one core, and up to four
  times and 768 bytes a round on 32 cores, and filling and draining it ran
  beside the allocator's own work. Two other forms were weighed. An array that
  `joined` takes whole and maps slot by slot asks the allocator for nothing
  too, and walks all 32 slots of a round's array for one walker. Joining each
  thread in the loop that starts them keeps no handle and runs the walkers
  one after another. The walk forgets its array behind the join, where every
  slot is empty, which spares the drop's look at 32 slots. The cost that
  stays is the join itself in place of the detach it replaces.
- 2026-12-04 07:35. `Directory::new` sorts a listing's hosts and shards with
  an unstable sort, and `ShardEntry` states an alignment of eight. Reason:
  with `Layout` four-byte aligned a shard entry's fields end at 28 bytes,
  and the stable sort's insertion step kept the entry it moves on the stack
  where it kept the wider entry in registers, a few instructions more for
  each entry moved. The order of equal keys decides nothing: a listing with
  two entries of one host or one shard is refused whatever their order. The
  entry's fields in another order under `repr(C)` were weighed and left the
  stable sort two instructions an entry moved above its former count.
- 2026-12-04 08:00. The in-use check before a controller's move ends each
  reading of the process table with one wait of the entry span and then
  one closing pass, read on as many threads as a round. A closing pass
  whose listing names a process its rounds lacked ends the reading with no
  answer, and the check reads no count of the tasks the host enters.
  Reason: the count-based guard refused
  every bind on a host where any process starts ten tasks a second, and
  against a holder that keeps handing its descriptor on it bought that
  same refusal, never a sighting. A panel of three readers named this
  form, 3 of 3, and the lead ruled that it keep the guard's refusal for a
  copy of a copy: a miss there lets the bind move the controller under a
  holder whose unwritten writes the kernel then drops. The form first
  compared the count across a pass that listed a new process and a second
  wait. The pass's own threads move that count, so over a host's process
  table the comparison refused every time, and the lead ruled that the
  form be stated as it runs: the refusal, without the comparison, its
  second wait and its read of `stat`. What it gives up,
  which the walk's documentation names: a copy of a copy whose first copy
  surfaces as a thread or by an `unshare`, or leaves under the closing
  pass's listing behind a sequence of IDs that turned back before the
  rounds last read the last task ID, and a first copy that surfaces
  later than the entry span, which the count caught for one pass's length
  more. It refuses a bind beside any process that starts behind a
  reading's rounds and is alive at its closing listing. What it gains: an answer on
  a busy host, and a copy that an `unshare` installs within the entry
  span, which the guard read only when a comparison fell behind the
  install. The check's three waits and the early check's readings of the
  process table stay in this change: the argument that lets the three
  readings share one wait has a step that fails for a copy an old task
  installs by `unshare`, and a check that refuses only behind the locks
  and the record has no test of that rollback. The flag `closing` of
  `docs/decisions/2026-12-04-0330-the-early-check-s-form-travels-as-one-flag.md`
  stays as it is. The second sentence of
  `docs/decisions/2026-12-04-0455-bind-walk-walker-carries-the-closing-pass.md`
  no longer holds: the closing pass walks no process from its leader's
  table, since its listing takes a process it reads under another start
  tick than the rounds read, or under none, for one the rounds lacked, and
  the walk then has no answer. That entry's first sentence stands: the
  walker carries that the pass is the closing pass.
- 2026-12-04 08:05. `scripts/fold-decisions.py` refuses an entry text that holds no `Reason:`, no
  decision ahead of it or no reason behind it, and one whose first line opens
  with a time. A rule of `AGENTS.md` or of a guide that has a change record
  something in `docs/DECISIONS.md` is kept by the change's entry file; the
  section "The decision record" of `docs/agents/ci.md` states that, with one
  sentence of the working rule in `AGENTS.md` beside it, and the sentences of
  the other guides stay as they stand. Reason: a landed entry file stays as it
  landed, so the check ahead of the landing is the one place that can hold an
  entry to its form, and the working rule already said the check names a head
  that breaks it. One statement in the rule's home covers every sentence that
  names the record, those written later included, where a rewording of each
  guide would repeat the rule in each of them.
- 2026-12-04 08:25. A join of a `Kept` list whose `outcome` panics puts the
  handles it has taken out and not yet joined back into the list, from a
  guard's drop, and the panic goes on to the caller. The other option was
  to join the rest inside the guard and drop their results. Reason: a
  join's result belongs to the caller's `outcome`, which has just
  panicked, and dropping a result during the unwind runs the thread's own
  destructors, where a second panic ends the process. Put back, each
  handle stands as before the call, and the next join gives its result to
  its caller. A join that ends normally forgets the guard, so it runs none
  of the guard's code: in the release library the join's instructions on
  that path are those of the loop without the guard. The loop dropped the handles behind a panic before, which
  detached their threads; review of pull request #2958 raised it.
- 2026-12-04 08:47. `Latched::read` of `failover/rollout/gate.rs`, which
  grades a transfer and sets its two kept readings, carries no `#[cold]`, so
  the compiler places it in `Gate::tick`'s path. The other form kept it cold,
  in a function outside that path. Reason: a transfer's own ticks are a path
  the product runs, and the cold form costs each of them a far call, where the
  inline form keeps the reading in the tick's own code. The inline form in
  turn changes how the compiler lays out `Gate::tick` for a wave's ticks,
  which grade restarts and run none of the reading. The tick that releases a
  transfer does more work than before the release rule of
  `docs/decisions/2026-12-04-0520-the-deploy-gate-may-leave-a-completed-transfer-unreleased.md`:
  it reads the lineage fact beside the owner's exit, which is the rule's own
  work. Pull request #2961 records the measures of both forms, with their
  command, host and commits.
- 2026-12-04 09:15. `kept-threads` has two test features: `child`, the
  supervisor of a case that runs alone in a child process, and
  `test-support`, which holds `child` and adds the count of detached
  threads and the hold of a thread start. `kestrike` takes `child`
  alone. Reason: the count and the hold define `pthread_detach` and
  `pthread_create` for the executable that links them, and the one feature
  of `docs/decisions/2026-12-04-0545-one-crate-keeps-the-thread-handles.md`
  put both into every test target of `kestrike`.
  Miri refuses a program that defines a symbol it has a shim for: the
  command of the `miri` and `sweep` lanes stopped at the first thread
  libtest started, with `found pthread_create symbol definition that
  clashes with a built-in shim`. On Linux a sanitizer runtime's
  interceptors are weak aliases, so the two definitions stand ahead of
  them and the runtime registers no thread that starts through them; the
  `asan` lane, the fuzz step's worker build and the TSan step build these
  targets. That part is read from the runtimes and was not run. Those
  lanes select `kestrike` alone, so no other member's `test-support`
  reaches their builds. The other option was `cfg(not(miri))` on the two
  definitions; it clears Miri and leaves the sanitizer lanes as they were.
  The four crates that read a count or hold a start keep `test-support`.
  Review of pull request #2958 raised it.
- 2026-12-04 09:20. The deploy phase names the owner's hold on the gate's view for the shards on
  which the gate can watch an action on the tick (`Gate::watchable`: an
  unreleased action, or a restart that holds basic evidence without full
  evidence), through `name_owner_holds` of `zone_loop::deploy`, and every other
  shard carries the survey's blocker while the gate's rows stay within the
  share that the entry in
  `docs/decisions/2026-12-04-1530-the-gate-s-view-reads-the-owner-s-hold-in-its-own-pass-above-a-share-of-its-shards.md`
  sets. The view read `plan::owner_hold` for every
  shard of the directory on every tick of an open deploy phase, the cost the
  entry of 2026-12-03 22:00 names in its last sentence, which this entry
  corrects. Reason: the gate reads the three labels of an owner's hold on the
  shard of a watched action alone, and the survey names a correlated hold only
  beside the state the gate reads by itself, so the narrower reading gives the
  gate the same answers at a cost that follows the gate's actions and not the
  zone's shards: a phase whose gate holds no action calls no reading. The step
  stands out of line and behind one test, since a walk of the shards inside
  `ZoneLoop::gate_view` moved the compiler's code for the loop's actuation
  also where it read nothing. Two options were set aside. A list that also
  holds the shard of each queued `Handoff` reads a shard whose `Protected` row
  already names the owner's hold, since the gate admits a handoff only under a
  fresh report of the owner, so the clause could fail no run. The gate reading
  the hold itself, through a field of its fact, adds a read to each gate tick,
  as that entry states. The zone-loop tests' tick helpers hold the equal
  answers on every tick they drive (`ZoneLoop::gate_answers`).
- 2026-12-04 09:40. The lanes and tools that make a release build of a test target holding the
  `kestrike` module tree build it at 16 codegen units, where the release
  profile builds one: the `loom` lane and the tag comparison, which build the
  library test target, and the `fuzz` and `fuzz-smoke` lanes, which build the
  instrumented worker (`LIBRARY_TEST_UNITS` of `scripts/rust-lane.sh`),
  `scripts/weaken-orderings.py`, and the `--release` forms of
  `scripts/reproduce-test.py` and `scripts/red-green.py`. Each sets
  `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16` itself, over the count its
  environment names, and records the count where its evidence stands: the
  loom and fuzz lanes in `pins.txt`, the tag comparison in its build identity,
  which its judgment refuses at another count, `weaken-orderings.py` in its
  report's pins and commands, `reproduce-test.py` in `artifact.json`, and
  `red-green.py` in each leg of its receipt. The loom commands that the
  manifests and the models' texts give carry the same variable. Reason: the
  library test target holds the crate's module tree and every unit test, and
  at one unit its compiler passed 23 GiB on an aarch64 host and did not finish
  inside 24 GiB, where at 16 units it peaks near 13 GiB, as it did before the
  profile named a count. The worker's target holds the same module tree,
  `fuzz-smoke` builds it on a runner whose step ends at 12288 MiB, and no
  one-unit build of it was measured, so it keeps the count it had before the
  profile named one; the instrumented worker ships nowhere, so the reason for
  one unit does not reach it. The cost: the loom models, the tag comparison
  and the worker's fuzz targets judge a 16-unit build of test code while a
  one-unit build ships. The tag comparison's procedure names the count, and
  its confirmation stays with the security and build owner. Tests of
  `scripts/test-rust-lane.py` hold the lane script, the judge and the two
  tools to one count, every function of the lane script that hands Cargo
  `--release` to that count, and every documented loom command to it.
- 2026-12-04 09:45. The child supervisor of `kept-threads` joins each of a child's two reader
  threads at the child's end, once the drain of its pipe finds the reader's
  sender gone, and keeps in its list only the handle of a reader whose pipe
  stayed open past the drain or whose child dropped before its end. The
  other option was to keep every reader's handle in the list and join it at
  a later child's start, as
  `docs/decisions/2026-12-04-0545-one-crate-keeps-the-thread-handles.md`
  left it. Reason: the readers
  of the last child a process starts then stayed finished and unjoined until
  the process exited, which ThreadSanitizer's exit check reports as a thread
  leak, and the TSan step runs cases of `kestrike` that start such
  children. A sender that is gone means the reader's closure has returned,
  so the join waits only for the thread's exit. Turning the exit check off
  in the lane was not taken: it removes a check from the lane. The TSan step
  was not run for this change; review of pull request #2958 raised it.
- 2026-12-04 10:13. `scripts/fold-decisions.py --joined` holds the commit at `HEAD` to the whole
  fold where it is a landing's merge: there an entry file with no bullet in the
  record is refused by name, and every other commit passes with its waiting
  files named. A landing's merge is a merge commit whose first parent is a
  commit of `origin/main`'s first-parent line or a merge commit whose first
  parents reach that line through merge commits alone; what either side changed
  plays no part, so the merge of a head that already held `main`'s tip is one,
  and so is the merge that `origin/main` itself names. A merge commit that
  stands on a head's own commit is the head's, of `main` or of another head, and
  its files wait. `scripts/test-agent-hooks.py` runs the mode on its checkout
  outside a `pull_request` run and writes the verdict into its log; in a
  `pull_request` run the checkout, the test merge, stays held to
  `--base HEAD^1`. Reason: `--check` passes a record that is the fold of a part
  of the entry files, since a head brings its files unfolded, so it passes a
  landing's merge whose fold was left out, and it was the one check that the
  gate of a landing ran on the record. The merge 4ff34363987e on `main` is such
  a merge: it holds three entry files with no bullet. A landing's merge and a
  pull request's test merge have one shape, and Git cannot tell an unfolded one
  from the other, so the run's event names the test merge. The first parent
  names the landing's merge and not the side merged in: the rule of `--landing`,
  a second parent that `origin/main` does not hold, passed the merge on `main`'s
  tip in the `push` run, where `origin/main` holds both parents, and refused a
  head that merges another head, which no fold of its own can satisfy beside
  `--base`. The rule reads `origin/main`'s first-parent line as `main`, which it
  is while each landing makes a merge commit, so a landing merges with
  `--no-ff`: where `main` moved forward to a head's merge of `main`, the head's
  commits stand on that line, the parents mirror those of a landing's merge,
  and the tip that passed the gate as a head's merge is refused in the `push`
  run until the next landing folds. The mode reads the commit and never the
  work tree, so an entry file that no commit holds yet fails no run on the tip
  of `main`.
- 2026-12-04 10:40. `Watermark` keeps its marks in one allocation in entry order, one mark an
  entry, and finds a mark by binary search, where it kept a B-tree map; a
  result of a held key is checked and raised with one search. Reason: a log
  that keeps the watermark it last recorded, as the simulated store's and
  every in-memory log does, copies the whole watermark once a record and
  drops the copy it held. A map's copy allocates and fills a node for every
  few marks and its drop visits every mark, so at 64 shards that copy and
  drop were more than a third of a reconciler step over such a log, and with the
  release profile at one codegen unit they read slower than at 16. One
  allocation makes the copy one allocation and one copy of the marks and
  the drop one release, at any unit count. The cost: a mark of a new entry
  moves the marks above it, where the map found a leaf, so the first mark of
  a record in a watermark of a hundred thousand marks moves megabytes; it
  comes once a record, beside the log write that makes it durable. The file
  format, the order of the encoded marks and every refusal of the decoder
  stay as they were, and the decoder sorts the marks of a file whose slots
  hold them in another order.
- 2026-12-04 10:45. `Volume::authority_report` is `#[inline(always)]`. Reason: the report is
  a value of twelve fields and 120 bytes that the function writes through a
  pointer, so a caller that keeps it copies it again, and beside the release
  profile's one codegen unit the read of a serving owner's report took more
  instructions than under 16 units, part of them in the function's own
  body, where the compiler read two of the authority's fields a second
  time. Inlined, each caller builds the report where it keeps it and reads
  only the fields it uses: the status read and the owner's report entry both
  take fewer instructions and less time than they did under 16 units. The
  cost is the body's text once for each of the owner's six reads of it.
- 2026-12-04 11:35. `step` of `scripts/rust-lane.sh` writes one line to the lane's output behind
  each step's command: the step's name, the whole seconds the command took and,
  for a command under `deadline`, its limit. The workspace lane's deadlines stay
  as they stand, and none is raised on a figure of another host. Reason: a
  deadline of a lane holds a multiple of its step's measured run on the runner
  class that runs the lane, and no job's log held a step's time, since a step's
  output goes to its evidence file. The scheduled workspace job whose listing
  compiled the test binaries until its 15 minutes passed therefore left no
  figure a deadline could be set from, and the figures the lane states for its
  build steps are an aarch64 host's under a runner service's limits, which a
  second aarch64 host repeats and no x86-64 runner has stated. With the line,
  the first job of each runner class states the measure the deadlines of its
  steps are judged against. A command the lane runs outside `step` writes no
  line: the suite that `judge` runs under its watchdog, 60 minutes in the
  workspace lane, and the 30-second probe of the suite's hold are two, so
  the line states no measure for their deadlines. The listing itself needed
  no further change: the lane builds the test binaries in three build steps
  ahead of the listings, and the lane-script tests hold a build longer than
  the listing's deadline and a listing that hangs.
- 2026-12-04 11:45. A Quint shard run outside GitHub names a host run of its own. The variable
  `QUINT_HOST_RUN` holds `host-YYYYMMDDTHHMMSSZ-XXXXXXXX`: the word `host`, the
  UTC second at which `python3 scripts/judge-quint.py host-run` minted the name,
  and eight hexadecimal digits from the system's random source. The name stands
  in the place of both `GITHUB_RUN_ID` and `GITHUB_RUN_ATTEMPT`: a host run has
  no attempt. The operator's rule is that `host-run` mints one name for a run and
  that a run started again takes a new name; the judge holds of that rule only
  what the window below refuses. `scripts/judge-quint.py` reads one run for a
  shard and for a join, either the two CI variables, each a positive number, or
  the host variable in that form. It refuses an environment that sets the host
  variable beside either CI variable, a host name in a CI variable, a number in
  the host variable, and an environment that names no run, the last with a line
  that names both ways to name one. A host shard's identity record holds the name
  under `host`, beside the digest of the registry its cases were selected under,
  where a CI shard's holds its run and attempt under `ci`. The runner's results
  record holds the host variable beside the two CI variables, a host shard's
  directory in a join is `quint-shard-INDEX-NAME`, and a host join's receipt
  holds a `host` member, which a GitHub join's receipt lacks, beside a `ci` of
  three nulls, whatever job name the environment holds. A receipt names one kind:
  the receipt shape check of `scripts/verify-receipts.py` refuses a `host` member
  beside a `ci` run, attempt or job that holds a value, since `credit --receipt`
  leaves `ci` out of its comparison with the derived receipt. A join requires
  both shards' directories, identity records and results records to name the one
  run it reads and no other, so a join of one host shard and one CI shard is
  refused under either run, also with a directory renamed or a record rewritten.
  Of a host shard the join also requires the registry digest of its own checkout
  and a runner start, the `date` of the results record, no earlier than 5 minutes
  ahead of the second the name states and no later than the lane's 360-minute
  runner deadline and those 5 minutes behind it; the 5 minutes are the slack for
  two hosts' clocks. With the revision that every shard's results must name, two
  shards of one name at two commits, under two registries or a day apart join
  nothing. A host join's receipt credits, through `scripts/verify-receipts.py
  credit --job quint --receipt` and the acceptance and readiness judges that call
  it, the Quint records that an unsharded host run's receipt credits there,
  judged again from both shards' raw evidence with `QUINT_HOST_RUN` set to the
  producing run. `verify-receipts.py aggregate` stays the workflow's alone: it
  credits a lane only from a receipt that records the run and attempt the
  workflow passes, and lists a host receipt as incomplete, with a reason that
  names the host run. `bash scripts/rust-lane.sh quint SHARD` takes the run from
  the environment alone, ends with the judge's line ahead of the tools where the
  environment names no one run, and prints the directory its evidence joins as.
  `bash scripts/rust-lane.sh quint join` judges the directory `EVIDENCE` whose
  `shards/` holds both shard directories. No file under `.github/` changes. The
  self-tests hold a join of two host shards credited, a join of one host and one
  CI shard refused, a host name typed into the CI variables refused, and each
  existing join case under both kinds of run. Reason: the unsharded lane cannot
  end inside its deadline and the scheduled workflow failed eight nights in a
  row, so the lane had no run anywhere, and GitHub's runners are never the one
  road for a check. A number typed into the CI variables names a run GitHub never
  made, which the binding exists to refuse, and the judge cannot tell such a
  number from GitHub's own. A name of another form, in a variable of its own,
  cannot pass for one, and the reader of a directory, a record or a receipt tells
  the two kinds apart by the word `host`. A host join credits what an unsharded
  host run's receipt credits already, so the name widens what a host can finish
  and leaves what a host can claim as it was. The judge checks the name's form,
  that every part of a join names the one run, and that each host shard's
  recorded start lies in the window of its name. It leaves unshown where and when
  a host run ran, since the name and the start are the producer's own statements;
  that its two shards ran in one attempt; and that a shard ran once, since a
  shard run again inside the window under a kept name reads as the first.
- 2026-12-04 11:46. `verification/artifact-maps.json` holds `scripts/fold-decisions.py` under
  `tools`, as the kind `decision fold check` with an empty `judges`, and its
  self-test is `scripts/test-agent-hooks.py`, which the map holds as a tool
  self-test. The map's case in that file refuses a map whose `tools` no longer
  match the fold. Reason: the entry of 2026-12-03 17:55 names a tool by the
  formal artifact its verdict decides, and the fold decides the decision record,
  which is none, so the map's reader passed over a change to it. A landing's
  gate runs the fold through that self-test, so the fold is a gate's command,
  and a change to a gate's command owes its self-test's run like a change to a
  judge. Its `judges` is empty by the entry of 2026-12-03 21:00: its commands
  decide no kind of `maps` or `records`. The push hook starts its `--base`
  alone and the workflow reaches it only through that self-test, and it has no
  kind to hand on, so `ARTIFACT_MAP_STARTS` takes no row.
- 2026-12-04 12:40. `Client::settle_one` of the store client carries `#[inline]`. Reason: every
  single-record read and write of the client ends in it, and whether the
  compiler inlines it into those callers moved with the size of unrelated
  code: beside the watermark's new form it became a function of its own, and
  a provisioning step took 68 instructions more than with it inlined, the
  call and the result's copy through memory. With the hint each of the six
  reconciler steps measured over the production library takes fewer
  instructions than it did before the watermark changed. The cost is the
  body's text at its six call sites, which it had there before.
- 2026-12-04 13:19. Step 9 of `docs/runbooks/failover/RB-activation.md` names `Duties::linked` as the fourth builder of serving
  duties in its action, its bullets, its invariant, its deviation and its evidence, and keeps its heading, "Serving
  duties hold a capture policy, a roll cap and the request intake". Reason: the heading's anchor is linked from
  `RB-wave.md`, `RB-route-deploy.md`, `RB-route-recovery.md` and step 3 of the runbook itself, so a renamed heading
  changes a line of each of them, and other open changes edit `RB-wave.md`. The heading stays true as it reads:
  the link is what delivers a request to the intake and carries the tenure's status out, and the step's body says
  so.
- 2026-12-04 13:47. The record of the portable sanitized SPDK install,
  `crates/spdk-sys/src/generated/installs/x86_64-unknown-linux-gnu-x86-64-v2-asan`,
  is committed with its target line, header digest and output and without
  the lineage that `crates/spdk-sys/native/install.sh record` wrote behind
  them on the host that built the install. The record of the native
  sanitized install stays beside it, and `scripts/rust-lane.sh asan`
  refuses a host other than x86-64. Reason: a lineage names the compiler,
  the build inputs and the sha256 of every archive of one build, and the
  build script and the lane's `native_identity` refuse an install that
  measures otherwise, so a record with a lineage serves the one install it
  was written from. A runner whose own build of the pinned commits
  measures another compiler or another archive would fail on it, as a
  native install fails on the header digest today, and the stub installs
  of `scripts/test-rust-lane.py`, which select the committed records by
  their flags, could not select the record the sanitized lane's tests now
  read: run against that stub, the record with its lineage ended at
  `records a lineage this install does not measure`. The five records
  before it carry no lineage. The three lines are the bytes
  `crates/spdk-sys/regenerate.sh` wrote, and `install.sh record` writes
  the lineage again on a host that holds the install. The cost is that the
  build and the lane check the headers and the generator of a portable
  sanitized install and not its archives, as for every other record.
  Whether two controlled builds of the pinned commits on equal hosts yield
  equal archives was not measured. The native record stays because no
  test forces it out, `scripts/test-verify-receipts.py` reads it as a
  committed record, and it serves the host whose `-march=native` headers
  it digests. The lane's refusal follows the ThreadSanitizer, litmus and
  barrier steps, which name the one architecture they run on: the lane
  builds for `x86_64-unknown-linux-gnu`, and both sanitized records are of
  x86-64 installs.
- 2026-12-04 14:51. The precondition of a bind of a volume, that no process holds the
  volume's namespace open, stands in a runbook of the bind itself,
  `docs/runbooks/failover/RB-bind-volume.md`, with the read that shows it
  and what a miss costs. Reason: the bind's in-use check can answer while
  a process holds the namespace, and no runbook, guide or game day named
  the bind. The tool's help text names it and is production code, which
  this change leaves as it is. The other place weighed, a prerequisite in
  the step of `RB-host-replacement.md` or `RB-zone-return.md` that adds or
  starts a host, is met ahead of two kinds of bind only, in procedures
  that end where a host's own setup begins, and the operators who run the
  tool on this tree, those of the hardware lane and of the host pair, open
  neither. The runbook lies with the failover runbooks because the
  readiness check reads that one directory and its index. The debt it
  leaves: the tool's help text sends no operator to the runbook.
- 2026-12-04 14:52. The bind's runbook classes its bind step IRREVERSIBLE and sets no
  two-person overlay on it. Reason: a release returns the controller to
  `nvme`, but where a process holds the namespace and the tool's check
  misses it, the writes that process loses do not return, and the
  runbooks' README has a header state the strongest class of any step.
  Under that class the readiness check holds the runbook to a live rung
  before it reads verified, and a tabletop cannot stand in for a driver
  move. The README asks two persons for destructive cleanup and for an
  irreversible hold release; a bind is neither, and an approver on every
  bind, a lane host's included, is the owner's to add.
- 2026-12-04 15:30. The gate's view names the owner's hold in one of two ways (PASS-SHARE in
  `zone_loop::deploy`). While the gate holds at most a sixty-fourth of the
  view's shards in rows, rounded up, the pass of `ZoneLoop::gate_view` reads no
  owner's hold and `name_owner_holds` finds each shard of `Gate::watchable` by
  two searches behind it, as the entry in
  `docs/decisions/2026-12-04-0920-the-deploy-phase-names-the-owner-s-hold-on-watchable-shards.md`
  states. Above that share the pass itself reads the owner's hold of every
  shard, with the lines the view held before that entry, and no step follows
  it, so the tick makes one pass of the view. The view takes the most shards
  the set can hold from the iterator's upper size bound, which for
  `Gate::watchable` is the gate's row count, and counts no shard. Reason:
  `Gate::watchable` grows through a wave, the search for one shard costs what
  the pass's reads of 35 to 50 shards' holds cost, and a fix may make no tick
  slower than `main`. One deploy phase over a view of 4096 shards on an
  m8g.4xlarge reads 390 microseconds on `main` and 376 here with 64 rows in the
  gate, where its view reads 181 on `main` and 177 here; from 65 rows on the
  view reads what `main`'s reads, 181, and the phase reads under `main`'s at
  every count measured up to 4096 rows. Two earlier forms of this change are
  withdrawn. With the searches kept up to an eighth of the view, and the pass
  as it stands now, the phase read 444 microseconds at 512 rows against 423 on
  `main`. With the hold named above the share in a second pass behind the
  view's own, the tick held two passes where `main`'s holds one; that form was
  not measured as a phase. Both ways give
  the gate the same answers (WATCHED-SHARDS), which the zone-loop tests' tick
  helpers hold on every tick, so the share moves cost alone: it is one
  mechanism at two costs, with no second backend and no switch a caller sets.
  A count of the watchable shards was set aside: it walks the gate's rows once
  more, where the upper bound costs nothing and errs toward the pass.
- 2026-12-04 15:55. The TLC lane's allowance and the Kani lane's `scheduled` total in
  `scripts/rust-lane.sh` each hold twice a measure the script declares beside
  its rule, `TLC_MEASURED_SECONDS` and `KANI_MEASURED_SECONDS`: the seconds of
  the profile's longest scheduled run on `kestrike-ci-heavy`, where a run that
  its limit stopped counts at that limit. The TLC run and each Kani batch
  write their seconds beside their limits to the lane's output, as a step
  does, the Kani lane writes the seconds of all batches beside the total, and
  the TLC lane writes its seconds from its start to the end of its judgment
  beside its allowance, so a scheduled job's log states the figure each
  measure is compared with, in the lines `kani-run took` and `tlc-lane took`.
  The other option for the limits was a tenth above the measure.
  Reason: both limits stood at their measures, the TLC allowance of 105
  minutes at scheduled runs of 101 to 105 and the Kani total of 210 minutes at
  runs of 187 to 210, so a night a few percent slower ended red with no defect
  in a model or a proof, and the lane credited nothing. Twice is the factor
  the workspace lane's build steps hold of their builds. A tenth was not
  taken: on that class one set of cases differs by more than a tenth from
  night to night, and both profiles grow, the TLC profile by twelve cases in
  three weeks, so a limit a tenth above a measure is reached again by the
  profile's own growth. The limit of the workflow's step and the job's
  `timeout-minutes` follow each allowance. The lane script's self-test holds
  each step to its lane's deadlines and five minutes and no more, so it fails
  a measure or a step that moves alone, up or down; it holds a job's
  `timeout-minutes` to ten minutes or more above the job's steps, so a job's
  limit raised alone passes it.
- 2026-12-04 17:15. The Kani lane runs its `scheduled` profile at four workers, where it ran at
  three, or at `CARGO_BUILD_JOBS` where that is lower; `pr` stays at two. The
  other options were to leave three and to raise the count past four with a
  higher `CARGO_BUILD_JOBS` for the job. Reason: the scheduled run sits at its
  total on the runner class, and a worker count is the one cure that shortens
  the run and not only lengthens its limit. Four is what a runner service
  gives: its quota is four CPUs and a worker is one single-threaded CBMC
  process, so a fifth worker shares a CPU, and the workflow's bound for a job
  is four. Memory allows it since the profile runs in batches: each proof the
  declaration weighs runs in a batch of its own, where a second worker has no
  harness to take, so the profile's peak, one of those proofs, is the same at
  any count, and the batches of several harnesses hold the proofs of weight 1,
  which under a runner service's limits on an aarch64 host, an m8g.2xlarge,
  peaked at 3.25 GiB at the most at four workers, one reading a batch, with
  no memory-high event; the threshold is 11 GiB. `docs/agents/ci.md` holds
  the figures. No run on the x86-64 runner has measured the profile at four
  workers. The scheduled total stays twice the measure of runs at three
  workers until a scheduled run at four states its own.
- 2026-12-04 17:31. A `bind` unit test whose fixture builds on a property of the host that the
  test process cannot set reads the property first and states it in a comment,
  and the export fixture of `bind::identity_tests` takes the first base
  directory that holds it: the temporary directory, then `/dev/shm` where that
  is a tmpfs. A base holds the fixture where its file system lists in an order
  the fixture can build on and, for an order by name, where the making finds
  enough other names between the namespace's and the partition's. Where
  neither base holds it, the two cases that run the fixture report that they
  did not run and assert nothing, as the walk's case of
  `bind::joined_threads_tests` does outside the initial user namespace. The
  other options were to try partition names until one lists after the
  namespace's, to place the fixture under `/dev/shm` on every host, and to
  fail the two cases at a premise where no base holds the fixture. Reason: on
  a file system that lists by a hash of the name keyed per file system, as
  ext4, the order of the fixture's names is fixed for that file system, one
  seed in seventeen lists the namespace's name behind all sixteen partitions',
  and a second premise of the same branch, enough other names between the two,
  fails on further seeds whatever partition is taken, so more names move the
  failure and do not end it. A tmpfs lists by the order of creation, which the
  fixture sets; on Linux 6.18, where this was run, the newest entry lists
  first. A tmpfs of Linux 6.6 to 6.13 is understood to list the oldest entry
  first and to give a new entry no earlier place, which the fixture cannot
  build on; that was not run, and it is the reason a host whose temporary
  directory passes today keeps it. The fixture reads that order apart from the
  one it builds on by slots, which a small directory does not show: among two
  thousand entries it removes the first-listed and finds whether a new entry
  comes to list first. Each order that no build exists on is fixed for the
  host, so a case that failed on it would fail on every run there and say
  nothing of the check it tests; the release kernel of Ubuntu 24.04 is 6.8, so
  a host of that release whose temporary directory has one of those seeds has
  no base. A case that reports and asserts nothing can pass where a fault of
  the fixture's own readings hides both bases, which is the cost taken: the
  readings are of the listing alone, and a host that holds the fixture under
  either base still runs the case. The by-name branch was not run on a real
  file system for this change: the host that made it has no ext4, and the
  change was shown with the fixture's own listing sorted as such a file system
  sorts it.
- 2026-12-04 18:48. The deploy gate's cap and exclusion check, `failover::rollout::room`,
  takes the shard records' `(owner, standby)` pairs as
  `impl IntoIterator<Item: Borrow<(Host, Option<Host>)>>`, and
  `Observation::pairs` returns an iterator over the observation's records
  where it collected a `Vec`. A caller that makes one check, the handoff's
  admission, `Gate::deliverable` or `Gate::retry`, hands `room` that
  iterator, so its check reads the pairs in place. `Gate::tick` hands its
  candidates' checks a `Collected`: the first candidate that reaches the
  pair loop of `room` collects the pairs once, into a `Vec` sized by the
  observation's shards, and each later candidate of the tick reads that
  slice. `Gate::check` and `Gate::check_in_place` keep a `pairs`
  parameter, now the source of the pairs, and pass it on. The planted
  branch `Plant::BothInFlight` stands at the refusal of a pair, where it
  ran `room` a second time ahead of the pairs. Reason: `room` alone read
  the `Vec` of the pairs, in order. Each handoff's admission, delivery
  check and retry built a `Vec` for its one check, and paid an allocation,
  a reallocation at each doubling past four records and a free for a walk
  the records already allow; read in place, such a check allocates nothing
  for the pairs. A wave tick built one `Vec` ahead of its candidates,
  whose checks shared it, and built it also where every candidate stops
  ahead of the pairs, as one does that waits on the canary or is refused
  at a cap. With the pairs read in place by a tick's candidates too, each
  candidate that came to the pairs walked the records, and that walk costs
  more than the walk of the slice did: the measure read a tick of many
  such candidates over many records slower than before the change. A
  change made for speed does not stand where it slows a path, so the tick
  keeps a `Vec` for its candidates and builds it when the first of them
  comes to the pairs, in one allocation. A tick whose candidates stop
  ahead of the pairs builds none, and no tick walks the records more often
  or allocates more than it did. The observation is borrowed unchanged for
  the whole tick, so either source yields the pairs the `Vec` held, in
  shard order, and `room` answers the first refused pair as before, with
  the caps read ahead of the pairs. Four other forms were weighed. Pairs
  read in place by a wave tick's candidates as well give `room` one source
  and take the parameter off the two functions between; that form was not
  kept, for the slower tick named above. A slice kept in the observation
  moves the allocation into the zone loop's tick and keeps it. A fixed
  array needs a bound on a zone's records on the stack and still copies
  each pair. An item type of `(Host, Option<Host>)` by value alone is the
  plainer bound; it was not taken because the tick's `Collected` and the
  Kani harness of `room` (`failover/rollout_kani.rs`) pass references, and
  the harness, which compiles only under the prover's build, would rewrite
  its call. With `Borrow` the harness stands as it is and proves the same
  loop over a slice; the cost is a wider bound, under which the tests pass
  their arrays by value, since a borrow of a value that itself meets the
  bound is one clippy refuses. The planted branch moved because an
  iterator is read once: it now reads the rule's refusal where the rule
  finds it, which also takes a thread-local read off every unplanted call
  in test builds. Pull request #2983 records the measures, with their
  command, host and commits.
- 2026-12-04 19:02. The address-sanitized lane (`scripts/rust-lane.sh asan`) exports
  `ASAN_OPTIONS=detect_leaks=0:allocator_may_return_null=1`, builds its two
  targets on two Cargo jobs of its own (`ASAN_BUILD_JOBS`, which each build
  step names as `--jobs` on every host), and takes its deadlines from a
  measurement at that count: 63 minutes for each build step, 119 for the
  run and two for each listing, 249 in sum, so the workflow's step needs
  254 and its job 274 or more. `verification/asan/measurement.json` holds that
  measurement, of 4 December 2026 on an x86-64 host against the portable
  sanitized install, with the job count as its field `build_jobs`, which
  the lane's self-test holds equal to the lane's. Reason: on its first
  run to its tests the lane failed in two ways that no code under test
  caused. The sanitizer's allocator ended the library's test process at a
  reservation the test requires the allocator to refuse; under
  `allocator_may_return_null=1`, which the ThreadSanitizer step already
  sets, it returns null as the system allocator does and the test passes.
  On the four jobs the workflow gives every job, the process tree of the
  first build step peaked at 13,066 MiB, above a runner's 12,288 MiB; on
  two it peaked at 11,377 MiB and the second step at 10,715 MiB. The count
  is the lane's and holds on every host, not one chosen by a host's
  memory: the peak and the deadlines rest on one measurement at one count,
  and a count per host would be a second path that needs a record of its
  own and that no run on a larger runner would exercise. The count stands
  on the command line of the two steps that compile, where it shows in
  each step's command and outranks `CARGO_BUILD_JOBS`; the listings and
  the run compile nothing. The minutes are the least the lane's rule
  admits, four times the longer build step's 931 s and ten times the run's
  713 s, each rounded up; the rule's factors serve the guest lane too and
  stay. The cost is time: a pass of the measured shape takes about 39
  minutes where the record of 16 October read four, and a build or a run
  that hangs now holds its runner until 63 or 119 minutes pass. The margin
  under the runner's memory is 911 MiB, and one job was not measured. The
  measured run ended with status 101 on six of the library's tests, which
  failed on premises of the host and printed no sanitizer report; the
  record's caveats say so, and its figures are of a run that executed
  every test. The hardware cases of `native::chain_tests::real` assert the
  lane's options in their child word for word and follow the new value;
  they were not run, since they need root, hugepages and a VFIO device
  under the sanitized install.
- 2026-12-04 19:19. The read ahead of a bind of a volume is one command,
  `scripts/bind-holders.sh`: step 2 of
  `docs/runbooks/failover/RB-bind-volume.md` names it and no longer
  carries its scans, it reads the host's own `/proc` and `/sys` and takes
  no other root, and its cases stand in `scripts/test-readiness.py`. The
  hardware lane starts no bind, so the test files that have an operator
  bind a volume name the script ahead of `kestrike-bind`, and a sweep
  says in its first line that the bind and its read are the operator's
  and that the lane checks neither. `scripts/guest-binder.py` does not
  call the script. Reason: a caller can refuse a bind on an exit status
  and cannot on a block of a runbook, and two copies of the scans would
  drift. An option or a variable that pointed the read at another tree
  could turn a read for a bind away from the host, so the self-test
  rewrites the two paths in the text it runs instead. The cases stand in
  a self-test the workflow already runs, since a self-test file of their
  own runs nowhere until a workflow names it. A sweep reads mappings
  files that a bind wrote ahead of it, and once a controller is on
  `vfio-pci` the kernel has no namespace left to read, so the lane can
  state the duty and cannot check it. The guest harness binds through a
  library test inside a guest whose initrd the repository does not build,
  on a backing file the harness creates for that run and removes after
  it, and that test opens a partition of the namespace itself to see the
  bind refuse: a read there has no holder's writes to guard and would
  print the test's own holder. The debt it leaves: an operator on a host
  with no checkout has the runbook's description of the read and not its
  commands, the tool's help text still sends no operator to the read,
  and the registry's copies of the ignore reasons were made by one
  substitution over the source attributes and the registry, since the
  repository holds no generator of the registry.
- 2026-12-04 20:44. The readiness check counts a `]:` inside a code span, where no unescaped
  `[` of that span stands ahead of it, beside the `]:` it reads on a line
  without its code spans, and keeps that second reading. Reason: the page
  reads a link definition ahead of the code spans of its line, so a label
  that opens ahead of a span can end inside it, and a dead link to a source
  file then read as plain text. Reading `]:` on the line as written alone
  would close that too, and would also admit a line whose `]:` stands only
  once a span between the bracket and the colon is taken out, which the
  check refuses today. No page reads a definition there, but the change
  corrects one missed form and widens no admission.
- 2026-12-04 20:55. `scripts/bind-holders.sh` exits 2, ahead of every read of sysfs, unless
  `id -u` prints 0, `readlink /proc/self/ns/pid` reads `pid:[4026531836]`,
  `readlink /proc/self/ns/user` reads `user:[4026531837]` and the `CapEff`
  of `/proc/self/status` holds `CAP_SYS_PTRACE`, and exits 2 ahead of its
  headings where the device numbers it read are fewer than the names it
  looks for. A change of the script revises
  `docs/runbooks/failover/RB-bind-volume.md` and raises its revision in
  the same change, by a rule in `AGENTS.md` and in the runbooks' README.
  Reason: a caller refuses a bind on the read's status, and a status 0
  must rest on a read of every process of the host and of every device
  number of the namespace. In another PID namespace the kernel lists that
  namespace's processes alone, and on a `/proc` mounted to hide processes
  it lists no entry for a process the caller may not trace, which another
  user than root, a user of another user namespace and a root without
  `CAP_SYS_PTRACE` may not; a holder that is not listed gives no error; a
  node whose `dev` could not be read was looked for by name alone, and a
  descriptor on it printed no line. The two numbers are the inodes
  `kestrike-bind` compares and the capability is the one it tests
  (`in_initial_pid_namespace` in `bind/host.rs`, `traces_every_process` in
  `bind/walk.rs`), so the read and the tool refuse the same views. The
  script takes no input for the reads of its access, for the reason it
  takes no root: an input that answered them would be a way around the
  refusal. The self-test answers `id` by a shell function ahead of the
  text it runs and has the script read a directory of the test's in place
  of `/proc/self`. The rule on the runbook stands in prose because
  `readiness.py check` anchors Rust and Python sources alone, as it does
  for the reconciler's unit file; a digest of a cited shell script in
  `check` would be a new kind of anchor and is not part of this change.
  What the script still does not close is what its scans cannot see at
  their moment, which its header and step 2 of the runbook list; for one
  of them, a ring that is submitting and prints its count alone,
  `kestrike-bind` reads the listing again up to 8 times and binds
  nothing where it stays short.
- 2026-12-04 21:10. `oracles::successive_verdict` of the fleet's test oracles keeps its three
  reads of the taken shard's row by index, and `oracles::successive_witnesses`
  alone reads that row with `get`. The other option was a guard at each read
  of the judgment that fails the seeded rule where the row is absent. Reason:
  no report reaches such a guard, so no control could fail it. The judgment's
  seeded rule holds each shard row to the placement its layout gives its
  index, so a row of the taken shard stands at that shard's place or nowhere,
  and its minted rule returns ahead of the first read where `seeded_boot`
  finds no row of the shard. The witnesses are built ahead of the judgment
  (`hosts::outcome`) with no rule in front of them, so their read is the one a
  report of two shards and two rows reached, and a panic is no verdict. The
  test
  `a_successive_report_that_places_no_taken_shard_fails_the_minted_rule_ahead_of_that_shard_s_row`
  holds the order: with the minted rule's return taken out it panics at the
  judgment's first read.
- 2026-12-04 23:13. The unit tests of `failover` build in a test target of their own,
  `failover_unit`, by the form `net_unit` has: `failover/mod.rs` defines a
  `unit_test!` ahead of its first `mod` line that hands its tests to
  `failover_unit_test!`, the new root `crates/kestrike/src/failover_unit.rs`
  keeps that group, and the library's root and `net_unit`'s drop it. Seven
  test modules of `failover` define their own `unit_test!` and stay in the
  library's target: the five Quint replay modules, whose checks run a test
  there by exact name with `--lib`, and `report::sha256_tests` and
  `planned::request::tests`, which the `isa-aarch64` lane runs in the one
  target its entry names. The workspace lane builds the target in a step of
  its own, `build-failover`, under the compiler bound; the lane and the credit
  of its receipt hold the target's test process to the bound on a test
  process by a row of its own; the ASan lane builds, lists and runs it; and
  the mutation runner's default names it. Reason: the compiler of the
  library's test target stood at 10,817 MiB of the 11,264 MiB a build step
  may hold, on two Cargo jobs, and the bound is the runner service's
  memory-high threshold, so the next tests would have stopped the lane. With
  the tests of `failover` out, that compiler reads 9,394 MiB and the new
  target's 6,078 MiB. `storage` holds more tests and would take 2,210 MiB off
  where `failover` takes 1,525 MiB, but Miri and its sweep, Loom,
  ThreadSanitizer, litmus, the barrier and tag comparison scans, the hardware
  lane and the ISA lanes run its tests in the library's target by name, by
  filter or by the executable's symbols, and each would need a second target
  that compiles the whole module tree; of the lanes, the workspace lane, the
  ASan lane and the mutation runner reach a moved test of `failover`. The
  plant runner reaches one by name, the proof of plant r12 in
  `failover::reconcile_tests`: a plant's record names the test target of its
  proof where that is not the library's, and the runner reruns the proof
  there. The
  cost is a fourth compile of the module tree, 185 s on two jobs, and that a
  record of the `workspace` job that cites a test of `failover_unit` adds the
  test's name to the target's entry in `scripts/test-inventory.json`, which
  `scripts/test-select-tests.py` holds.
- 2026-12-05 00:40. The cases of the readiness self-test stand in files by subject under
  `scripts/readiness_tests/`, and `scripts/test-readiness.py` stays as the
  one command that runs them: it names each case file in `PARTS`, imports
  it and hands its cases to unittest. `support.py` in that directory holds
  every fixture and helper the files share and no case, and each case file
  takes its names with one star import, so a case reads what it read in
  the one file and moves between files with no change to its text. A test
  class keeps its name; `Runbooks` stands in four files over one base
  class. Two cases of the runner hold the set: no file of the self-test
  holds more than half of the bytes `scripts/readiness.py` reads of a
  source, and every `.py` file of the directory but `__init__.py` and
  `support.py` gives the run a case. This corrects one clause of
  `docs/decisions/2026-12-04-1919-the-read-ahead-of-a-bind-is-one-script.md`:
  the cases of the bind read stand in
  `scripts/readiness_tests/runbook_bind_wave.py`, and the command that
  runs them is the one that entry names. Reason: the one file had passed
  the bytes the check reads of a source, so a case that named it as a
  source could only fail, and every change of a runbook step added cases
  to it, so two changes that each stood under the bound passed it
  together and met in the file as text. A runner under the old name keeps
  every caller's command, where files a workflow had to name would have
  waited on a workflow change. A directory whose name ends in `_tests`
  reads as test code to the check, and its files import each other by
  name, which files named `test-readiness-<subject>.py` cannot. Half of
  the bound leaves a file that fails the size case room to be cut before
  any source rule can refuse it. The debt it leaves: the short selection by
  class name, as `Runbooks.test_...`, no longer resolves, since the
  runner's namespace holds no case class and four files hold a class of
  that name, and a case is selected with `-k` or by its full name; the
  star import hides from a reader of one case file where a name comes
  from, and the repository runs no linter over its Python that would
  check it. `docs/runbooks/failover/RB-bind-volume.md` and one row of
  `verification/obligations.json` name `scripts/test-readiness.py` for
  cases it runs, and both stay as they read: the runner's name is the one
  that stays, and the files beneath it are cut again when one grows.
- 2026-12-05 01:22. Where no line of a text counts as fenced, the readiness check ends the
  wrap of a code span at a line that a fence run leads and keeps, over
  that line, what it holds of the text above: a code span behind the line
  still stands behind a tag or a comment opener of the lines above it,
  back to the last blank line. The cost is a refusal the page gives no
  cause for: under a line with a tag, a fenced block and then a line with
  a code span that names a source file, with no blank line between them,
  the check refuses that line, where the page ends the paragraph at the
  fence. Reason: in such a text the scan cannot tell a fence from a line
  of a raw HTML block or of a comment block, where the page opens no fence
  and pairs no backtick. There the page showed whole a path that the scan
  read as code a tag splits, and the entry was asked for no anchor. A
  refusal that a blank line cures is the cheaper error of the two, and
  telling the two cases apart needs the page's raw HTML blocks, which the
  scan does not model. No committed runbook holds such a line.
- 2026-12-05 01:34. The text the readiness check holds to plain form (`unspanned` in
  `scripts/readiness.py`) carries the letter `x` in place of each code
  span, where it joined the texts on the two sides of a span with nothing
  between them. An anchor behind a span that leads its line now leads
  nothing: in the README's form, in the text of a runbook with a mild
  header and on a line that names a source file. The texts on the two
  sides of a span also form no link and end no label together, so a line
  whose `][`, `](`, `![` or `]:` stands only once a span is taken out is
  read, where it was refused. This corrects one clause of
  `docs/decisions/2026-12-04-2044-a-label-end-inside-a-code-span-counts-beside-one-outside.md`,
  which kept that refusal for `]:`; the reading of `]:` outside the spans
  stays beside the one inside a span. Reason: the page shows a span as
  code between the two texts, so an anchor behind it leads no line and
  the brackets on its two sides do not meet. The join read a class name
  that such an anchor splits as mild, and held the README in its form over
  an anchor the scan does not record. Taking the anchor alone out of the
  join would keep the other false joins, each a refusal the page gives no
  cause for, and one letter gives every user of the text the page's
  reading. The admission it widens is of lines on which no page reads a
  link or a definition, as the entry it corrects states.
- 2026-12-05 01:40. The readiness check reads the own text of a comment or a tag that holds
  a line end, `decoded` with its line ends dropped, and holds the line it
  opens on as unread where that text names a source file. It reads that
  text one way, where the gate of a line reads three: a name that stands
  whole in the tag, as written or decoded, stands whole in that reading
  too, and a reading that keeps the line ends adds a name only where a tag
  inside a quoted value splits it, on a line the check already refuses,
  for its `<` or for a code span behind the line the tag opens on. A
  comment over several lines is read like a tag, so one that
  names a source file is refused where it read as a citation, as a comment
  on one line already was. A `<` inside a code span of a line whose spans
  the scan can tell opens no tag. Reason: the lines of a tag behind its
  first hold no `<` and passed as plain text, so an address in an `href`
  there, or one with the line end inside it, linked a source file with no
  anchor asked and no broken link listed. Without the rule for code spans
  the check would refuse two commands on two lines that the page shows as
  code, a redirect `<` in the first and a redirect `>` in the second. The
  cost that stays: the check reads a tag from a `<` to the next `>`,
  whatever stands between, so where no line of a text counts as fenced a
  redirect `<` outside a code span and a redirect `>` on a later line,
  with a source file named between them, are refused, inside a fenced
  block too. Such a text already holds each line of a fenced block to
  plain text, and no committed runbook holds a `<` and a `>` so placed.
- 2026-12-05 02:34. The address-sanitized lane (`scripts/rust-lane.sh asan`) holds no constant
  for the deadline of its third build step, `build-failover`, which builds
  `failover_unit`. It reads the step's minutes from
  `verification/asan/measurement.json` ahead of its envelope, by
  `python3 scripts/qualified-envelope.py minutes asan build-failover`: four
  times the record's field `build_failover_seconds`, the factor every
  measured build takes, rounded up to whole minutes. While the record lacks
  the field the command refuses, and the lane fails there, before its
  envelope and before any build, naming the field. The two build steps the
  record holds keep `ASAN_BUILD_MINUTES`, and the envelope and the receipt
  bind the build's and the run's deadlines as before. The lane's self-test
  reads the third step's minutes by the same rule for the workflow step's
  budget, and that case fails while the field is missing. Reason: the record
  was taken while the unit tests of `failover` built in the library's target,
  so no sanitized build of `failover_unit` stands behind any figure, and the
  63 minutes of the measured steps derive from a compile of the whole
  library target with those tests in it; the unsanitized `failover_unit`
  built in 185 s where the library's target took 817 s. A deadline taken
  from the other steps would hold a runner for 63 minutes on a hung build
  and raise the step's and the job's limits by a figure with no measure
  behind it. A constant in the lane would have needed a number before any
  measure, and the one honest number was none. The lane therefore did not
  run between the join and its measure, and the self-test's failing case
  kept that state from passing for a finished one. The measure is in the
  record: on 5 December 2026 the lane's three build commands, in the lane's
  order from an empty target directory on an x86-64 host with the portable
  sanitized install at two Cargo jobs, read 935 s, 818 s and 312 s, beside a
  Quint run on the host's other cores (load 9.7 at the start), so
  `build_failover_seconds` is 312 and the step has 21 minutes. The 312 s are
  of a build behind the two steps that built the standard library,
  `spdk-sys` and every dependency in the same directory; they are the
  step's figure in this lane and no figure for a build of `failover_unit`
  from an empty directory, which a job that built that target alone would
  need measured. The record sets the workflow step's and the job's minutes
  by the self-test's arithmetic: the six deadlines sum to 270 minutes, the
  step holds 275 and the job 295. The third build stays in the `asan` job at
  those minutes, 21 more of limit than the job held for two builds. The rule,
  which `docs/agents/ci.md` states: a build step stays in the job while each
  of the lane's deadlines is its factor times a measured figure and the job's
  limit holds their sum with its margins, and a build moves to a job of its
  own only with that job's own measure, a sanitized build of its target from
  an empty directory and a run of its tests alone. A job that built
  `failover_unit` alone would build the standard library, `spdk-sys` and
  every dependency again on each scheduled run, would need a receipt path of
  its own, and would stand on no figure the record holds; staying costs 21
  minutes of an advisory job's limit and about five of its run.
- 2026-12-05 03:01. A retirement request reads ahead of the correlated hold's latch, and the
  plan keeps its bytes. While a shard's owner requests its volume's
  retirement, `Zone::assess` in
  `crates/kestrike/src/failover/zone_loop/plan.rs` returns
  `RetirementRequested` ahead of the shard's receipt and of its volume's
  health, and `Zone::replacements` gives a shard in that state no `Replace`
  step. So the loop writes no version of a receipt that stands behind the
  request, the latch of the correlated hold included, also on a tick whose
  records meet `plan::hold_due` beside another impaired or lost volume of
  the zone. The record `zone-loop-volume-replacement-actuation` of
  `verification/obligations.json` states this behind "also under the zone
  holds", with the two cases that run it:
  `failover::zone_loop::tests::replace::a_retirement_request_over_a_created_receipt_writes_no_hold_beside_an_impaired_volume`
  and its control
  `failover::zone_loop::tests::replace::without_the_request_the_impairment_latches_the_created_receipt_until_the_release`.
  `verification/intake/disagreement-a-loss-beside-an-impaired-volume-behind-a-retirement-request.json`
  names the reading this decides. Read by its letter, that record's
  sentence that a loss beside another impaired volume latches a held
  receipt stood against the clause of `zone-loop-deploy-phase-requests`
  that a shard whose owner requests retirement while its records meet
  `hold_due` keeps the survey's blocker; the second holds, and the first
  now names the request. The cost: a request that ends by itself after the
  other volume recovered leaves nothing that carries the impairment
  forward, and the loop's own step flips the shard with no release. Step 3
  of `docs/runbooks/failover/RB-retirement.md` has the operator read, for
  a request that ended by itself, whether another volume of the zone read
  impaired or lost while the request stood, and treat the shard's flip
  behind such a span as a flip made with no release. The change that
  brings this entry holds no line of production code. A run that shows a
  production owner raising the request over a receipt in flight reopens
  this decision. Reason: three agreed places state the behavior and one
  model admits it. The `hold_due` clause of
  `zone-loop-deploy-phase-requests` has its test,
  `failover::zone_loop::tests::deploy::a_due_hold_on_a_shard_that_requests_retirement_latches_nothing_and_halts_no_gate`.
  `zone-loop-volume-replacement-actuation` states that "a lost owner host
  and a retirement request write no receipt, call no provider and flip
  nothing". ONE-STATE in
  `crates/kestrike/src/failover/zone_loop/status.rs` orders
  `RetirementRequested` ahead of a receipt of a later generation. And
  `quint/loss.qnt`, which models no request, admits the history the case
  runs behind the request's end: a loss, its create, the other shard's
  impairment and recovery with no step of the lost shard between them, and
  the flip. The pull request that brings this entry states a directed run
  of that history under the model's `safety`. It was a host run on tools
  of another architecture than the Quint lane pins, with the run added to
  the runner in memory, and it is no lane result and no receipt. The flip
  behind the request's end puts no published data at risk: it starts the
  shard cold on a new volume, which a release would also do. The request
  is an operator's page of its own, `retirement-requested`, and step 3 of
  RB-retirement makes the zone's diagnosis while it stands. The other
  course, a latch behind the request, changes production code on the
  tick's path and two runbooks for a history that needs four conditions at
  once: a lost volume, a retirement request of its owner over it, another
  volume of the zone that reads impaired and then in use again inside the
  request, and a request that ends with no exit of the operator. The
  harness limit: the fleet world has no action for a loss that the listing
  alone shows, and none for a request that starts behind a receipt and
  ends by itself. Its `Action::LoseVolume` loses the volume's data with
  the listing, and its `Action::Retire` serves a request through exit B of
  RB-retirement. So the two cases run on the zone loop's doubles, where
  the test sets the owner's entry and clears its flip request by hand.
  What stays unknown: whether a production owner raises a retirement
  request over a receipt in flight; what ends such a request in production
  with no exit taken; and what the loop does behind the request's end over
  a receipt at `Issued`, which no run covered. The committed case runs a
  receipt at `Created`. A run of the same history on the same doubles that
  was not committed ended the same way with no receipt and with a receipt
  at `Open`: an unheld receipt and a flip with no release.
- 2026-12-05 03:36. Step A1 of `docs/runbooks/failover/RB-correlated-hold.md` escalates a
  `Replacing` row at `Open` or `Issued` whose loss is confirmed to
  `{escalation_provider}` with the zone's volumes under a hold as under
  none. Under a hold `{escalation_owner}` also gets the hold, and the
  record holds both readings: the stall as hold-driven, and the confirmed
  loss whose replacement has not completed. The step's hold check sends a
  row under a hold to that one case and keeps the other `Replacing` cases
  for three holds that read false, and the `LossUnconfirmed` case
  escalates its own reading alone. Reason: `assess` in
  `crates/kestrike/src/failover/zone_loop/plan.rs` gives a confirmed
  lone loss the row `Replacing` at `Open` with no read of a hold, and
  under each of the three holds the plan gives that row no create, so an
  operator meets the row under a hold. Step 5's hold check escalates a
  stall to the owner alone, which fits there because step 3 opened the
  provider case ahead of the release; a volume lost alone passes no step
  3, so under a hold the procedure opened no provider case for it, and
  the hold stops the create and not the loss. On this tree the service runs the survey
  alone, so the end of a hold issues no create, and the warm-up hold
  stays on for a run whose every admitted directory listed a host in the
  zone: a rule that waited for the hold's end would leave a lost volume
  with no provider case for the whole run. The choice left aside is a provider case with
  all three holds false alone. It keeps the escalation short under a hold
  an operator set for a zone event, and it leaves the lost volume
  unreported in the usual run of this tree; the two sentences that open
  "With a hold true" are the ones a ruling for it would change. The
  runbook's index entry and the readiness record's pin stay as they read:
  the new sentences cite `failover/zone_loop/plan.rs`, which the entry
  anchors, and a change of a runbook's text moves no pin. The campaign's
  lead ruled this choice on 5 December: a confirmed lone loss gets its
  provider case under a hold too.
- 2026-12-05 04:28. Step D1 of `docs/runbooks/failover/RB-hold-device.md` routes an owner's
  entry beside another host's device hold by its phase: an entry that reads
  `entries.phase` held keeps the step's own routes, and one that reads
  withdrawn or parked goes through the reads of RB-blocker step 2 to the
  rows of step 3, which match on each of the fields step 2 reads. The step lists
  no label of its own for those two phases. The runbook's new sentences cite
  only source files its index entry already anchors, so the index and the
  pin of `verification/readiness/failover.json` stay as they are, and the
  readiness self-test holds the sentences to the code they are written
  from. Reason: the review that found the step ending for an owner
  withdrawn on a recorded holder proposed a list of four states in the
  step, three withdrawal labels and the recovery check `unheld`. The host
  code gives a fifth, a restart parked on a coverage page (`restart_exit`
  in `host/recover.rs`), and RB-blocker step 3 is the one table that
  matches all of them, with an escalation for an entry no row matches. A
  second list in step D1 would have to follow each row added to that
  table, and a state it missed would end the procedure at the other
  host's escalation as before. The rule of each state stays cited where
  RB-blocker states it, which is why no source file is cited anew here.
  The debt it leaves: an owner's entry that reads withdrawn on a label no
  row matches, as a planned transfer still outstanding does, now ends at
  step 3's escalation with the entry where it ended at the other host's
  escalation alone.
- 2026-12-05 10:19. Step 3 of `docs/runbooks/failover/RB-retirement.md` defines the foreign
  registrant by the volume record's class and gives it no label, and holds
  a request under `foreign-registrant`, as one under `foreign-holder`, to
  its label alone where step 2's reads do not show the case. The rule
  states what the registrant label reads: a registrant outside the set the
  serving authority recorded, or a Report the parser refuses for one key
  under two host IDs or for an identity outside the codec. It cites
  `Volume::authority_terminal` in
  `crates/kestrike/src/storage/volume/authority.rs` by path, so the
  runbook's index entry anchors that function and `runbooks_sha256` of
  `verification/readiness/failover.json` is the index's digest again.
  Reason: the review that found the label tied to the unknown class named
  one state in which the authority asks for the flip with no read of the
  volume record, a full list of deferrals. The parser's refusal is a
  second (`ReportError::refusal` in
  `crates/kestrike/src/storage/device/reservation.rs`), and a text that
  named the first alone would again be narrower than the code. Within the
  bound of deferrals the authority asks for no flip on such a registrant
  and the owner's poll does, over a volume record that classes the
  registrant unknown, so the rule states both sides and a reader does not
  take every such request for a stale judgment. The path is cited because
  the sentences state what one function does, and three other runbooks
  cite the file the same way. The debt it leaves: the rule names no field
  of the entry that tells the three states apart, so a
  `foreign-registrant` request goes to the escalation with its label alone
  until step 2's reads can show its registrant's class.
- 2026-12-05 12:19. `Client::read_volume` returns the volume record in an `Arc` it shares
  with the client's memo, and the serving owner's View (`Done::View`) and a
  waiting host's role read (`Surveyed`) carry that shared record where they
  carried a copy. A read that finds the record changed keeps the new value
  in a new allocation unless the memo is the old one's only holder, so a
  record a caller holds never changes (SHARED-IS-FIXED of
  `storage/store/client/volume_memo.rs`). The owner's pair drop, the one
  caller that writes over a View's read, takes a record of its own at that
  View (`Read::unshared`). The memo stays one pointer of the client: its
  first fill makes two allocations, the box of the kept bytes' handle and
  the shared record. Reason: the memo's hit copied the kept record, two
  allocations a read, so a takeover with the Views of its tenure read three
  allocations above a client without the memo at every span. A shared
  record makes a hit allocate nothing, which repays the fill at the first
  View and saves two allocations at each later read. Two other designs
  were set aside. A fill at the second sighting moves the fill's cost into
  the tenure's first View and repays nothing. Storage allocated at
  `Client::open` charges every client, the reconciler's too, which never
  reads through the memo, and its first read still copies the value. A
  third form was built and measured: the kept bytes' handle held in the
  client itself makes the first fill one allocation, and makes every client
  16 bytes larger, which read two instructions more on the restart
  sequence, whose span moves a client once. It is not taken, since it makes
  a path that never reads through the memo slower. `Arc<Read<VolumeRecord>>`,
  the form a coverage page's basis has, was not taken either: a volume read
  takes its version from the store's reply at every read, so the version
  belongs to the read and not to the kept value. The sharing adds one
  step across threads: the owner thread drops a View's record while the
  lane thread reads the memo. The same change holds it with a Loom case,
  `volume_memo_model`, and opens no ticket for it: the case runs the
  production `VolumeMemo::decoded` over loom's `Arc` against a holder that
  copies and drops its handle on another thread, and its control is a memo
  that writes over a held record. For that build the shared pointer is
  named once, `SharedVolume`, and the Loom lane switches it there. The
  debt: the pair drop copies the record once where a `Client::replace`
  over a shared base read
  would copy nothing; that would change the signature every exact-version
  write shares for one caller that runs a handful of times in a tenure.
- 2026-12-05 13:25. `items` of `quint/standbys_check.py`, which splits `quint/standbys.qnt`
  and `quint/tenure.qnt` into the items a case's instance keeps or drops,
  refuses a model that holds a string or a block comment with no end, and
  one whose string or block comment continues onto any nonblank line that
  is not indented past two spaces. That covers more than the lines that
  gave a wrong instance: a closing line, an unindented line and a line
  before the module's first item refuse too, as does a block comment
  above the `module` line that runs over unindented lines.
  Reason: a string or a comment that reached a doc comment or an item's
  opening line was split between two items, so an instance could keep
  its opening and drop its end and no longer parse; only those two kinds
  of line gave that fault. The rule names every line outside a body
  because one sentence then holds for the whole text: no doc comment,
  opening line or closing line begins inside a string or a comment, and
  the line that starts with `  }` closes its item's brace as the layout
  rule says. The narrower rule would keep a second reading of the
  closing line, whose leading `}` is text when a comment reaches it. The
  cost is a refusal, by name and with the line, of layouts that Quint
  accepts and that sliced right, such as `  } */ }` behind `    1 /* one`;
  a line comment or a comment that ends on its own line writes the same.
  The two committed models hold no block comment and no string over two
  lines, and every case's instance is byte for byte what it was.
- 2026-12-05 14:20. The five places that send a registrant cause to the requester's own next
  tenure name two more conditions: the Report shows a type-2 reservation,
  and no key stands under two host IDs. The places are step 2, step 4's
  first case and step 5's Precondition of
  `docs/runbooks/failover/RB-retirement.md`, and the section on a full
  registrant table and step F2's Deviation of
  `docs/runbooks/failover/RB-hold-device.md`. Each says where a Report that
  fails either goes: the restart refuses it at its Report #1, ahead of its
  bump, and the request stands at step 3's escalation. Step 5 cites
  `ReportError` in `crates/kestrike/src/storage/device/reservation.rs`
  by path, so RB-retirement's index entry anchors that declaration and
  `runbooks_sha256` of `verification/readiness/failover.json` is the
  index's digest again. Reason: the restart's parse refuses both Reports,
  and the volume record's own tests admit a table with one key under two
  host IDs where the record lists one of the pairs and classes the other
  `Registration::Ended`. The conditions as they stood sent that table to
  an irreversible restart, which asked for the retirement again and sent
  the operator back to reads that held as before. The sentence on refused
  Reports names types 1 and 3 to 6 alone, the types whose refusal asks for
  the retirement again. Under type 0 nobody holds, so the condition on the
  holder excludes it and step 5's Deviation routes its `unheld` refusal; a
  type byte NVMe reserves reads as an unreadable Report, which holds with
  no flip (`ReportError::refusal`). The rows
  `Report #1 two host IDs under an ended key` and `Report #1 rtype 1` to
  `Report #1 rtype 6` of
  `crates/kestrike/src/failover/restart_tests.rs` run the two refusals.
  Each row of `REGISTRANT_EDITS` there names the volume record it runs
  over: over the record that lists the own pair alone, the two rows under
  one key are unrecorded registrants, which the verdict refuses whatever
  the parse does, so that row would not show the parse's refusal.
- 2026-12-05 15:41. The five places that send a registrant cause to the requester's own next
  tenure name a third condition: no row of the Report carries an all-zero
  host ID or a key whose epoch or incarnation is 0 or `0xFFFF_FFFF`. The
  places are those of the entry
  `docs/decisions/2026-12-05-1420-the-owner-s-next-tenure-starts-only-over-a-type-2-report-with-one-host-id-a-key.md`,
  which this entry adds to and does not correct: step 2, step 4's first
  case and step 5's Precondition of
  `docs/runbooks/failover/RB-retirement.md`, and the section on a full
  registrant table and step F2's Deviation of
  `docs/runbooks/failover/RB-hold-device.md`. Step 5's sentence on refused
  Reports names `ReportError::Identity` beside the two errors it named and
  says which bits of a key hold each field. It cites `Key::decode` in
  `crates/kestrike/src/failover/identity.rs` by path, so RB-retirement's
  index entry anchors that declaration and `runbooks_sha256` of
  `verification/readiness/failover.json` is the index's digest again.
  Reason: the restart's parse refuses a row outside the identity codec at
  its Report #1, ahead of its bump, and the restart asks for the retirement
  again, since `ReportError::refusal` reads that refusal as
  `NotSole::ForeignRegistrant`. Test 4 of RB-hold-device step F1 classes a
  registrant by its key and never reads its host ID, so a row with an
  all-zero host ID that stands alone under an ended attach's key read
  `Registration::Ended` and passed the conditions as they stood: they sent
  that table to an irreversible restart, which asked for the retirement
  again. A key with a field at 0 or `0xFFFF_FFFF` is the key of no entry
  number (`attachment_key`), so test 4 already classed such a row unknown;
  the condition names it so that the text states each identity value the
  parse refuses with the flip. The rows of `OUTSIDE_THE_CODEC` in
  `crates/kestrike/src/failover/restart_tests.rs` run the five values at
  the restart. No typed host ID or key holds one of them, so each row edits
  the bytes of an encoded Report, and
  `each_row_outside_the_codec_refuses_the_parse_with_its_identity_error`
  ties each row to its error.
- 2026-12-05 16:01. `scripts/test-red-green.py` holds the check that every `plant.patch` under
  `verification/plants/` applies to the checkout's files: its class
  `StoredPlants` runs `git apply --check` on each, under the plant runner's
  Git settings, and a second case shows the check refusing a patch whose
  context a change rewrote. The plant runner keeps `does not apply` as a
  result with exit 3 and gains no refusal, and no lane or job runs it.
  Reason: a stored patch names lines of the planted file as context, and
  nothing read the store when such a line changed: the runner is run by
  hand, and its own self-test works on a fixture and reads no stored plant.
  The plant `r12-standby-recheck` did not apply from the change that gave
  `record_standby` its instance binding until its patch was made anew, and
  its proof ran on no planted tree in between. The red-green self-test is
  the one script check that already loads the plant runner and that CI's
  `comment-policy` job runs on every pull request, on the request's merge
  with `main`, so the change that rewrites a context line fails there and
  makes the patch anew in the same pull request. A run of the runner in CI
  would give the same verdict at the cost of two builds of the library's
  tests and an archive for each plant.
- 2026-12-05 16:50. `verification/artifact-maps.json` holds the key `rust_imports` on no entry.
  Its `Kani harness` and `Loom model` entries name the lists
  `verification/kani/subjects.json` and `verification/loom/subjects.json`
  under `listed_in`, each list is an artifact of a kind of its own
  (`Kani subjects`, `Loom subjects`), and `scripts/subject-lists.py write`
  makes both from the map and from each file's imports. A case of
  `scripts/test-agent-hooks.py` refuses a list that differs from what `write`
  gives. The program stands under `tools` as `subject list check`, and the
  workflow, whose job is that check's one caller, holds the two kinds and a
  row of `ARTIFACT_MAP_STARTS`. Reason: the map's reader takes the files that
  a harness proves from a list of the repository and refuses a map with the
  key, so the key left both entries; with a list on the harness entry alone, a
  file that only a Loom model imports would stand in no class. A list written
  by hand goes stale with the first import that changes, and nothing would
  fail, so a program writes the lists and CI holds them to it. The check is a
  case of a file that the `comment-policy` job already runs, as the entry of
  2026-12-03 19:50 chose for the map's own check, so it needs no rule of the
  pre-push hook, and `AGENTS.md` gains no line: the refusal names the command.
  The program applies the rule by which the reader named a harness's files
  before: the module files that the imports resolve to, and the files below a
  module whose item is imported. That rule reads text, so it names more files
  than a harness proves and misses a path that a macro builds; it is kept so
  that the change moves no file out of its class. In these shapes the
  program reads a file otherwise than the reader did, and a case of
  `SubjectLists` holds each. A declaration below a comment that holds the
  word `use` gives its paths, which the reader lost. One `super` in the
  `mod verification` block of `src/lib.rs` or `src/main.rs` names a module of
  the crate's root, which the reader looked up below a module `lib` or
  `main`; beside that, every run of `super` in a root file, in its block
  or read whole, is counted as the reader counted it, so two `super` in the
  block still name a module of the root. A
  module written as a raw identifier, `crate::r#type::go()`, gives `type.rs`,
  and `r.rs`, which the reader took for the path cut at the mark, leaves the
  row. A block ends at the brace that closes it, not at a brace in a comment
  or a literal, so it holds the paths behind a brace that ended the reader's
  block too early and lacks those the reader took where its block ran on. A
  module whose name starts with the word `verification`, and the words
  `mod verification` in a comment or a literal, are no block: where the block
  stands behind them the file is read from the block, and a file with no
  other such words is read whole and gives more paths than the reader's
  block. No harness and no model of the tree has one of these shapes, so the
  lists equal what the reader's rule gives on every row. The lists stay as the
  imports give them. Eight files that a harness's or a model's row named by a
  path in its own text, and by no import, stand in no list:
  `crates/kestrike/src/failover/fixtures/volume-v2.rec`,
  `crates/kestrike/src/failover/fixtures/volume-v3.rec`,
  `crates/kestrike/src/failover/fixtures/volume-v4.rec`,
  `verification/kani/expected.json`, `scripts/test-judge-kani.py`,
  `tla/Identity.tla`, `verification/genmc/expected.json` and
  `verification/rc11/expected.json`. Each of the eight stays selected by the
  harness's own row in the class `named by`, no file leaves its class, and a
  second source in `scripts/subject-lists.py` would repeat that row. The Loom
  list stands in a directory of its own, `verification/loom/`, since each
  checker's declarations stand under its own directory and
  `verification/kani/` is the Kani checker's.
- 2026-12-05 17:21. The whole-store run of `scripts/plant-runner.py` is the lane `plants` of
  `scripts/rust-lane.sh`, run by hand: on the lead's word and for each
  change that `rust-lane.sh plants-due` names. An author runs that command
  for a change of a plant, of a file a plant's record names, of a file under
  `crates/kestrike/src/`, of the runner, of a script it loads or copies,
  or of one of its self-tests. No workflow job and no hook
  runs the lane, and `docs/agents/simulation.md` says so. This entry corrects
  `docs/decisions/2026-12-05-1601-a-stored-plant-that-does-not-apply-fails-the-red-green-self-test.md`
  where that entry says of the plant runner that "no lane or job runs it": a
  lane runs it, by hand, and no job does. The rest of that entry stands. The
  lane judges
  the score against Git and the store and credits no record of
  `verification/obligations.json`; a plant missed with the cause its record
  declares keeps it green. The selection rule is a command of the lane and
  not a row of the test inventory or a check of the pre-push hook.
  Reason: the self-test that keeps a stored patch applying reads no proof,
  so only the runner's own run shows a proof still red on its plant, and
  nothing gave that run. The run builds the library's tests twice and an
  archive for each plant, a long test by the lane admission rule, so it
  enters no pull-request or push path, and a nightly job is a workflow
  change the owner merges in a pull request of its own. The test inventory
  credits a run against declared tests and states no rule from changed
  files to a lane, and the pre-push hook runs short checks in a worktree of
  the pushed tip, so neither is the place for a rule that asks for a long
  run; as a command with self-test cases the rule is still checked code,
  which a sentence of the guide alone would not be. A miss stays green
  because the store declares it with its cause: the lane exists to show
  each plant applied and each proof live, and a sweep's miss is one sample
  of one archive's seeds.
- 2026-12-05 20:02. `scripts/subject-lists.py` reads a Rust file as code. One pass sets aside
  each comment and each literal: a line comment, a block comment with the
  comments nested in it, a string, a byte string, a C string, the raw form
  of each and a character literal, with a lifetime's quote left as code. The
  `use` declarations, the split of a `use` tree, the item of the block
  `mod verification` and the block's end are read over what is left. A
  qualified path counts in the code, past comments between its segments, and
  as written in a comment or a literal. A file that a `mod` item names by a
  `path` attribute, plain or inside `cfg_attr`, is the module of that item
  and not the module of its name, found as rustc finds it, and a file that
  such a file declares is a module below it; an item under `cfg(any())` or
  `cfg(false)` names no file. Seven shapes that review found in this read
  are read as rustc reads them, each with a case of the small tree that
  failed first. A `path` value written as a raw string names its file. The
  two conditions drop an item as an attribute of their own and not as words
  inside a `cfg_attr`. A segment of a qualified path runs to the end of its
  word, a letter outside ASCII included. A harness that shares its module
  with another file names that file. A file that a path-named file declares
  by name is followed from the module of that chain alone, with the files
  that its own values name. A file that a value names and that an item
  without a value declares by its name is both modules. An item whose
  values all stand inside `cfg_attr` names its default file as well, as the
  module of the item. This entry corrects one sentence of
  `docs/decisions/2026-12-05-1650-a-harness-s-and-a-model-s-subjects-stand-in-lists-that-a-program-writes.md`:
  the lists no longer equal the reader's rule on every row. Three rows of
  `verification/loom/subjects.json` differ. `kept_model.rs` gains
  `workers.rs`, which declares it. `net/client/route_model.rs`, which
  `route.rs` declares, loses `client.rs` and `client/early_retire.rs`, the
  parent and the sibling that its name gave it. `volume_memo_model.rs` loses
  `failover/takeover.rs`, since its import `takeover::tests::with_c_and_b`
  is of the test module in `takeover_tests.rs`. No row of the Kani list
  moves. Reason: the program read Rust by patterns over the raw text, so
  each review found one more shape in which a comment changed a row. A brace
  in a comment inside a `use` group dropped the group's files, and a
  semicolon in a comment between a block's name and its brace had the file
  read whole, with imports from outside the block in its row. No tracked
  Rust file holds either shape, so the pass moves no row and is for texts to
  come: with it a comment or a literal adds a path to a row where it writes
  one, as the rule states, and neither hides nor cuts a path of the code. A
  file's name is its module only where no `path` attribute places it, and
  the three rows above were counted from a parent that the file does not
  have or stopped short of a module that an item places. The condition of a
  `cfg` is not weighed but for the two forms that no build meets:
  `crates/kestrike/src/lib.rs` declares its tree a second time under
  `cfg(any())` for `cargo fmt`, and that item read as a declaration makes
  every file of the crate a module below `tree`. Four reads stay as they
  were. A file under a crate's `src/` is a module by its name whether or not
  a `mod` item without a value declares it: the program looks for such an
  item only to keep the name of a file that a value also names. The `holds` pattern of a map's entry says which file is a harness
  over raw lines, as the map's reader does. A `path` value that a macro
  builds names no file. A binary's root below `src/bin/` is read as a module
  of the library, by its name. The count of `super` in a root file is the
  one that the entry of 16:50 states, unchanged.
- 2026-12-05 21:26. `admit --base` of `scripts/verify-receipts.py` lists the merge base with
  `--full-tree`, and `GIT_WORK_TREE` stays outside `GIT_PLACES`, the variables
  that `git_read` removes. Reason: under a work tree above the checkout Git
  read the two pathspecs of the listing below the checkout's place in that
  work tree, listed nothing and exited 0, so the command admitted a changed
  `invariant` with no row. A work tree is named by the caller's
  `GIT_WORK_TREE` and by the repository's `core.worktree` alike. Removing the
  variable cures the first alone and `--full-tree` cures both, so it is the
  one mechanism. `GIT_PLACES` holds the variables that name another
  repository, and a work tree names none: each call of `git_read` names a
  commit or a path from the root of a commit's tree and reads no work tree,
  so the variable changes no answer. A value that names no directory stops
  Git, and the command then crashes and admits nothing, as it does for such a
  `core.worktree`, which no change of the environment reaches. The case
  `test_the_base_is_read_from_the_checkouts_own_repository_whatever_repository_the_caller_names`
  of `scripts/test-verify-receipts.py` holds the three names by its equality
  on `GIT_PLACES`.
- 2026-12-05 22:21. A sweep judges a ready fill's publication on a lost volume through four scripted histories of
  `crates/kestrike/src/net/world_tests/histories/lost_publications.rs` and one new rule text, "a ready fill
  was published on a lost volume": `lp1-ready-fill-on-a-lost-volume` makes a local fill ready, unwinds a
  second fill's write submit in the driver, which loses the volume, and asks the owner to publish the ready
  fill; `lp1-ready-fill-on-a-live-volume` runs the same fills with no unwind and reads the published object
  exactly; `lp1-ready-fill-judged-as-published` is the control, whose judgment is handed a publication; and
  `lp1-ready-fill-on-a-live-volume-judged-as-lost` is the falsifier of the loss premise, which ends
  unsuccessful under it. The stored plant `r06-lost-publication` names the first history in `expected` and its `miss_cause` is null. The
  judgment has one clause, a publication breaks the rule, and any refusal leaves the judged mark; the loss
  premise is read after the owner's answer; the histories publish through `Owner::publish_fill`, the local
  path, and not through a client's upload. Reason: the property is the module documentation of
  `crates/kestrike/src/storage/publication.rs`, which the check ahead of the authority check in
  `WritableFill::publish` enforces, and no profile, control or history published a fill after a loss, so no
  sweep ran the refusal. A refusal other than `Lost` publishes nothing and answers no client falsely, so it is
  outside this rule, and a second clause for it would need a second text and control. The premise's place
  decides nothing the judged call meets: the unwound submit withdrew the storage's readiness attempt as it
  unwound, a withdrawal by `Volume::is_lost` leaves a withheld attempt as it is, and a publication does not
  read the readiness word. The premise is read once, after the answer. The head publishes nothing on a lost
  volume, so the control cannot reach a real publication
  there without a change of production code and takes the planted answer, as the control of the old-right
  family takes a planted ending. The judgment counts only on a lost volume, so the premise has a case of its
  own: with the premise always formed, the falsifier's publication on a live volume would read as the
  rule's violation. The local path runs the same check as the wire path with five steps; the
  put service's record of the loss from a `Lost` refusal stays without a history of its own, and the unit
  test `net::put_tests::an_owner_loss_before_the_last_write_terminal_publishes_nothing` holds it.
- 2026-12-05 22:34. The plant `r02-cancel-fresh` is caught by a scripted history, and its record names that history in `expected` with a
  `miss_cause` of `null`. The family `ca1` of `net/world_tests/histories/cancelled_first.rs` delays a GET toward the
  owner past its own CANCEL and judges the owner's wire slot of that identity through the existing rule "a settled
  GET's row held an admitted request", while the device still holds every read, so an admitted GET binds its request
  there whatever the owner does once its read ends; its sibling delays nothing, and five controls hold the judgment,
  its place ahead of the release and its three premises. No rule text is added and the cluster checker is left as it
  is. Reason: the plant's record declared the
  cause `property`: the cluster profiles execute the defect and no rule of the boundary and cluster checks judges an
  admitted GET that its CANCEL preceded. The obligation record `an-ended-or-answered-wire-identity-is-never-admitted`
  states the property, and the single-owner world can form its trigger with one link rule, so a history that reads
  the owner's wire slot judges it with a rule the catalog already holds. A custody check in the cluster checker would
  make `cluster-broad` and `cluster-swarm` catch the plant in the runs that reorder a cancel, but it needs a new rule
  text, a planted control in the cluster world and a row in the supervisor's control table, and it must tell an
  admission behind a CANCEL from the owner's inside or from the link's audit of each cell; the history is the
  smaller change and reaches the same verdict of the runner. The runner counts a catch only for a suspect of a name
  `expected` holds, so the history stands there beside the two cluster profiles, which still run the planted lines
  and still judge nothing of them. The `miss_cause` is `null` because the record's cause described a miss that no
  longer happens; a later run that misses the plant then exits 1 for a miss without its cause, which is the signal
  wanted. `docs/agents/simulation.md` states the rule for a history in `expected`.
- 2026-12-05 23:32. The fleet catalog gains the legal scenario `standby-across-flip`, which judges a standby's attach record whose
  volume write commits across a flip by the verdict of the zone loop's `RecordAttach` step: the step returns no
  witness, so its row waits `OwnerNotReady`, and a row that advances fails the run under the rule text "a standby's
  attach record returned its witness on a volume a flip displaced". The flip is the operator's exit B of
  RB-retirement for a shard whose owner parked on a volume of an earlier format and whose record names no standby,
  and the flip's shard write is parked in the store double (`Arm::Hold`) and released by a write hook ahead of the
  step's volume write. Reason: the obligation record `admitted-set-enrollment-is-not-ownership` states that a
  standby's step returns no witness when a flip's shard write lands between its reads and its volume write, and one
  library test held that clause; the fleet ran both standby steps over the production zone loop and host wait and
  judged neither. Three options were weighed. The outcome the ticket named, no attach request and no Register on the
  displaced volume, holds with and without the read after the write, since `host::stand_by` discards the result of
  `enroll_standby` and the loop's `Attach` step reads the shard record itself, so it cannot separate the two and
  stays an assertion of the scenario's test. A judgment by the count of store reads of the enrolling host's view
  period would separate them and would judge a request count where the property is about the witness. The step's
  verdict is the witness as the loop receives it, so the scenario judges that. The flip is the operator's and not the
  loop's own: a shard whose volume reads lost or whose record holds a pending receipt plans `Replace` steps and no
  standby step (`assess` in `failover/zone_loop/plan.rs`), so the loop's flip never meets its own attach record,
  while a bring-up that parked with a retirement request carries no serving state and the loop reads no request for
  its shard. A delayed write (`Arm::Delay`) cannot form the order, because the store applies it at the next request,
  which is the step's first read; the parked write and its release ahead of the step's one volume write form it on
  every root tried, 1 to 40. The scenario judges the attach record alone: the enrollment's result reaches no caller,
  so no fleet verdict can read it, and the library test stays its one witness.
- 2026-12-05 23:34. On a path that loses long datagrams after their send call returned, the
  transport keeps the datagram sizes its frames give: a poll's GET frames pack
  up to eight to a 1,536-byte datagram, GETs that retry in one poll pack again,
  and DATA stays one 8,192-byte fragment in an 8,384-byte datagram. Neither
  end probes the path, splits a packed retry or shortens a fragment.
  `crates/kestrike/src/net/path_limit_tests.rs` holds a real client and a
  real owner to a safe end and a recovery on such a path, at a limit of 1,472
  bytes, the UDP payload of a 1,500-byte IPv4 path. Eight GETs admitted in one
  poll are lost on every retry and each ends `Failed(OwnerUnavailable)` when
  its retries run out, where seven complete. A GET whose DATA the path stops
  carrying ends `Incomplete(TimedOut)` at its deadline with a prefix of the
  object handed out. An upload whose DATA the path stops carrying ends by its
  deadline, settles as `Failed(TimedOut)` and leaves its key absent. A
  one-fragment GET and a one-fragment upload finish under the limit, a limit
  on the direction in which a transfer sends only short datagrams leaves it to
  finish, and a fresh transfer succeeds once the path carries every length.
  Reason: the module documentation of `crates/kestrike/src/net/mod.rs`
  makes the path MTU part of the security gate, which the security and
  deployment owners resolve before production use of the transport, so a path
  that carries less than a datagram lies outside the contract. What the
  endpoints owe on it is a typed end inside each request's deadline, no
  partial object reported complete or published, and a recovery, and the tests
  show each. By the class table of `docs/agents/simulation.md` the behavior is
  an availability observation: every agreed property holds, and the cache
  spends more than it could. Its cost under the fixture's 3 ms retry interval
  is on record here. The eight GETs leave 31 times in the same datagram and
  end 693 ms after their admission with no frame at the owner. The stalled
  upload's two undelivered fragments leave 134 times each, 268 datagrams in
  the 400 ms to its deadline, as the client resends them on its retry timer
  while the owner's ACKs arrive. A packed retry that splits, a probe of the
  path and a backoff of the DATA resends would each change what a client
  sends, and each is a design decision of its own that this change leaves
  open. The tests assert the frames those datagrams carry and their count,
  the upload's count under the listed round order, so a change that takes one
  of those decisions changes them with it. The tests model the path with `Net::retain` in the action of each
  sender's poll, which the link documents as a path that drops one kind of
  traffic, so the link gains no fault and the audit no reason.
- 2026-12-06 00:08. The simulation worker lists the sweep profile `fleet-standby-across-flip`, whose run is one run of the fleet
  scenario `standby-across-flip` under the manifest's root, with its control
  `fleet-standby-across-flip-advanced`, and the plant `r12-standby-recheck` names the profile in `expected` with no
  miss cause. The fleet's report maps to the bundle's terminal: credit pass with the flip formed is a complete pass,
  a failure of the scenario's witness rule is a violation under that rule's text, and every other failed fleet rule
  or missed witness is unsuccessful under its text. The bundle's chooser makes one decision, the fleet's root, so
  the tape names the run and a counting bundle holds a decision, which the supervisor requires of one. The rule text
  enters the worker's catalog under a new scope,
  `fleet`, which the supervisor's catalog parser reads, and the supervisor declares the control beside the profile.
  The catalog's version stays 1. A supervisor built ahead of this change refuses a catalog that holds the scope
  `fleet`, as a rule line whose scope is outside its words (`Rules::parse` in `protocol/rules.rs`), and holds its
  sweep of an archive of this change at the catalog's read. A sweep host takes supervisor and archive from one head:
  the publisher builds `campaign` from the archive's commit, and the runner takes it from each build it fetches.
  Reason: the plant was missed with the cause `environment`, since no sweep profile ran the planted file, and the
  fleet scenario that judges its order ran in the long-run lane alone, so the plant score could not count it. Three
  choices were made. The violation names the Contain obligation, because a bundle's violation carries one of the
  oracle's eight obligations and the property is a case of that one's rule, an unauthorized state produces the
  typed rejection before a prohibited effect; the agreed property stays the obligation record
  `admitted-set-enrollment-is-not-ownership`. The profile raises a violation for its own rule alone and ends
  unsuccessful under any other failed fleet rule, because the worker's rule catalog holds each text a violation can
  carry and the fleet's other rules are judged by the fleet's own rows; the cost is that a sweep reports such a
  run as uncredited and not as a suspect, which `docs/agents/simulation.md` tells a reader to classify from the
  fleet's report. The control replaces the step's verdict in the report and plants nothing in the fleet's run, so it
  shows that the profile's rule reads the step's row, and the plant itself shows that the scenario reaches the
  production code. The scope `fleet` is listed in no row of the supervisor's texts a sweep may leave uncaught: a
  sweep that names no fleet profile lists the text under `unlisted_uncaught`, which carries no verdict and says what
  is true of that sweep. One limit is stated with the second choice: the profile raises a violation for its own
  rule alone, so a fleet run that fails another rule is no suspect of the sweep. Two endings outside the fleet's
  report were ruled in review. A run for which the fleet returned no report ends unsuccessful under the text of its
  stop, a wait that passed its turn budget under a text of its own with the wait's round as the run's turns,
  because a stall is a liveness result of the fleet and a refusal of the run's shape is a harness defect, and one
  key for both hid the first. A run whose fleet rounds pass the manifest's turn limit ends inconclusive at that
  limit, with no credit, because a bundle that counts turns past its declared bound breaks what the limit states
  for every other profile; the fleet takes no bound of rounds from outside, so the limit is applied to the run's
  count and the fleet's own wait budget bounds its time.
- 2026-12-06 00:45. `scripts/subject-lists.py` holds no lexer and no reading of a `mod` item of
  its own. It loads `scripts/verify-receipts.py`, as `scripts/rust-lane.sh`
  loads `scripts/select-tests.py`, and takes from it the code of each text
  (`rust_views`) and each step from a `mod` item to the files that the item
  names (`module_names` and `module_steps`, on which `module_walk` now stands).
  The program keeps what the walk does not answer: which modules a file is, for
  a harness that no root reaches too, the `mod verification` block, the `use`
  trees, the qualified paths, the count of `super`, the files below a module
  and the test modules. Four reads change in the walk itself, and so for
  `regression_gap` of the intake as well, each with a case that failed first in
  `scripts/test-verify-receipts.py` and in `scripts/test-agent-hooks.py`.
  A name is read as rustc reads an identifier, a combining mark included, and
  compared in NFC. A `mod` item in a fn body, a `macro_rules!` arm or any brace
  block that is no inline module declares no module. A block or a file that
  opens with `#![cfg(any())]` or `#![cfg(false)]` declares nothing. Two items
  of one name under two conditions each name their files. The walk also reads
  a `path` value as a raw string, inside `cfg_attr` and on an inline block,
  which the lists' reading did and the walk did not, and the lists follow an
  `include!` of a file, which the walk did and the lists' reading did not. One
  read changes in the program's own rule: a file that the by-name role of a
  twice-named file reaches is weighed in turn for a module of its own name,
  until a round adds none. This entry amends
  `docs/decisions/2026-12-05-2002-the-subject-lists-read-a-file-as-code-and-take-a-file-s-module-from-its-mod-item.md`
  in three sentences: the pass over comments and literals is the shared one, a
  segment of a path runs past a combining mark too, and an item is read where it
  opens a line behind its attribute lines, as rustfmt writes it and as the
  `rust-format` job holds every tracked Rust file. No row of
  `verification/kani/subjects.json` or `verification/loom/subjects.json` moves,
  and the small tree of `SubjectLists` keeps its 42 rows. The map's `judge`
  entry gains no list kind: the load is one for a reader of code, as the loads
  of the lexer of `scripts/judge-rc11.py` are, and the `comment-policy` job
  holds both lists to the program on every pull request, so a change to the
  walk that moves a row fails there. Reason: the repository stated three times
  how rustc takes a `mod` item to its file, and each review of the lists found
  one more shape in which the third statement and its lexer differed from
  rustc. Four of the five shapes were faults of the shared walk as well, where
  a test ID of an intake row is taken to its file, so the cure belongs there
  and the lists follow it. `item_index` read a file in time square in each run
  of blank lines, which a walk of every crate could not afford; `item_matches`
  gives the same matches in the same order, and the check of the lists takes
  the time it took.
- 2026-12-06 00:46. The plant `r03-grant-refusal` is caught by a scripted history, and its record names that history in `expected` with
  a `miss_cause` of `null`. The family `gr1` of `net/world_tests/histories/grant_refused.rs` sends the owner a GET whose
  grant is the session's window plus one, waits for the refusal, sends the same request ID with a grant equal to the
  window, and hands the owner's wire slot of that identity to `judge_row` of `histories/refused.rs`, which judges it
  through the existing rules "a settled GET's row held an admitted request" and "a refused GET's wire identity stayed
  unsettled"; its sibling's first GET asks for the window and is admitted, two controls hold the two rules and three
  hold the three premises. No rule text is added. The frames are the script's own, built from the header of the GET the
  scene's setup issued and sealed under the client's key, and no client holds a request of their identity. Reason: the
  plant's record declared the cause `workload`: every profile runs the planted check and no simulated client asks
  above its session's window, because the product's client takes the smaller of its own window and the session's, so
  the refusal is reached only by a peer of another build, whose frame a scripted history can send. The obligation
  record `an-ended-or-answered-wire-identity-is-never-admitted` states the property, and the refused-GET histories
  already judge the same slot for a pressure refusal, so the judgment is shared and not written a second time. A
  request of the product's client under the forged identity would add that client's retransmissions and its own
  sequence numbers to the history and would end at the refusal, where the judged state is the owner's slot alone; the
  cost of leaving it out is that the sibling's admitted GET has no client to acknowledge it and ends at the wait it
  asked for, so the sibling shows an admission and not a completed read. The answer premises read the owner's counts
  of GETs refused `InvalidRequest` and of GETs admitted, which a refusal that settles nothing moves as the head's does.
  The runner counts a catch only for a suspect of a name `expected` holds, so the history stands there beside the
  five profiles, which still run the planted check and judge nothing of it, and the `miss_cause` is `null` because a
  later run that misses the plant should exit 1 for a miss without its cause. `cluster-long` stays out of `expected`
  as before: the record's earlier evidence sentence stated that the planted grant check fired in all 247,397
  `cluster-long` runs of one 60 s sweep at commit 3a9e2b08d and that the profile has no passing run on the unpatched
  head at the default counts, so it gives no verdict, and with the `miss_cause` now `null` this entry holds that reason.
- 2026-12-06 00:56. A case of `scripts/test-rust-lane.py` that judges what a stop leaves waits
  for the event and then reads the state. `cancel` sends the runner's SIGINT,
  waits for the step to end at the stop handler's 143 and then for every
  process of the step to leave, and `await_untracked` waits the same way for
  the other cases. `HANG`, 120 seconds, bounds each wait, and no case passes
  or fails by the seconds an event took within it. Each long command of a
  cancel case records the stop signal it handles, and `cancel` requires that
  record of every one. The case of a stopped suite's tail takes its watchdog's
  timer and its copier from stand-ins that wait for the suite's line and for
  the stop's exit record. `deadline` of `scripts/rust-lane.sh` sets `STARTING`
  while it starts its command and its timer, `on_signal` puts a stop off while
  it is set, `deadline` runs the stop once `CHILD` and `TIMER` name both, and
  the handler waits for the timer it ends. `stop_group` sends its TERM to the
  leader's own process ID where the leader leads no group yet. Reason: two
  cases failed once each. The case of a stopped suite's tail failed by load
  with a correct lane: it rested on five seconds for a line to reach a pipe.
  The other, a cancel case that listed its stub Cargo behind the step's exit,
  failed by the start window of `deadline` and by no load: starvation of eight
  kinds did not bring the failure back, and a sleep planted between
  `setsid "$@" &` and `CHILD=$!` brought it in 3 runs of 3. Bash runs a trap
  between two commands, so a stop in that window found no command to stop and
  left it running behind the lane's exit, and one line lower the timer for its
  whole limit. The process that `setsid "$@" &` forks leads no group until the
  `setsid` program has called setsid(), so a TERM to the group alone reached
  no process there, and the command started behind it and ran until the KILL
  that follows 30 seconds of grace. A process that was sent KILL shows in
  `/proc` until the host has run it, so a case waits for it to leave where it
  read `/proc` once; no run of the cancel case showed that read fail it. The
  runner kills a step's shell 10 seconds behind its SIGINT, so a stop that
  reaches a command by that KILL alone leaves the command running, while a
  wait of 120 seconds sees the step end at 143 with no process left: the
  record of the signal tells the two apart on any host. The runner's 7.5
  seconds stay in the two cases that judge how long a stop itself takes, a
  stop while a finished batch drains and a stop right behind a leader's reap.
  A wait of 120 seconds would hide a survivor that ends by itself sooner, so
  the case of a drained deadline gives its timer a limit above the wait, and
  the case of a stop in the window reads the timer when the shell has exited.
- 2026-12-06 01:24. A chunk recompute of the extent allocator reads the first free run inside each
  bitmap word ahead of any loop test, in `longest_partial` of
  `crates/kestrike/src/storage/extent/bitmap.rs`, and reads the runs above
  it with `longest`. Two other forms of that read are left out: the pair mask
  `1 + longest(x & x >> 1)`, and a skip of the inside read once the chunk's
  running maximum is 62. Reason: in a SIEVE fill-and-evict replay on a 64 GiB
  volume, 81% to 98% of the words a recompute reads hold at most one inside
  run, so the read's cost is its branches and not its loop iterations. On a
  c7g.16xlarge the first-run form takes 6% to 16% fewer cycles per recompute
  than the loop alone across four object-size mixes. The pair mask takes 15% to
  19% more in three of the four and 0.5% fewer in the fourth, because a one-run
  word then runs the loop zero times or once by the run's length. The skip
  takes 1.2% to 1.6% more in all four: it applies to 0.25% of the words read
  and adds a test to the rest. The pair mask wins on chunks whose words hold
  many one-unit runs, 100 cycles against 1,644 for eight words of 31 such runs,
  and no replay produced such a chunk. A workload that does is ground for a new
  entry.
- 2026-12-06 02:40. `ZoneLoop::stuck` ends the sighting of a live, unenrolled entry at a survey that reads the entry's shard and
  finds it waiting for its first attach request: the census slot on the entry's own host at the record's target,
  `Attach::of` not `Closed`, a volume record for which the attach step would send the request of the instance
  the directory lists for the host (`requestable`), and a listing of the volume, read whole as the plan reads it,
  that omits that instance. A survey that cannot read the listing, or that fails to read the shard, keeps the
  sighting, and so does one that finds the slot at an earlier target than the record's or a record the attach
  step refuses: one that accepts no census reservation, an entry bound to no instance or to another one, or
  bindings that do not hold of the record as a whole. A survey that finds the entry waiting
  under a listing that cannot tell, whatever a single row of it shows, also leaves the sighting unjudged: the
  entry stays out of that survey's stuck set. Reason: a sighting stood until the entry left the record, so one made
  while a shard had no census entry aged past `attach_stuck_us` and still counted as stuck on the tick after the
  reservation. `Zone::holds_slot` then read no in-flight unit for a named standby's slot, the plan admitted another
  shard's reservation, and the first attach request took the entry out of the stuck set again: two units in
  flight at `enroll_inflight_max` 1. The other cures leave the stale reading in place for another reader of the
  set: an exemption in `Zone::holds_slot` would keep `Zone::ends` ending a slot host whose slot returned to it,
  and a drop at the reservation's write would miss a slot another loop moved. Ending the sighting where its
  condition ends gives it the rule the displacement and listing clocks already keep, a run of surveys, and the
  record `zone-loop-attach-reclaim` already states that such an entry waits for its first attach request. The
  listing clause keeps a survey with no listing from ending a sighting it cannot judge. Such a survey judges the
  entry stuck by that sighting no more than it ends it: with the listing of a named standby's volume unreadable
  on the one survey behind its reservation, the aged sighting kept the entry in the stuck set, the slot returned
  its unit, another shard started, and the next readable listing ended the sighting, the same two units by
  another road. The unjudged sighting keeps the unit with the slot until a listing reads, which ends the sighting
  or shows the instance; it stands in the sighting's own value, so the survey allocates nothing for it. The
  survey asks the listing as the plan does, whole: a row that shows the instance beside an identifier that does
  not parse, or in one of two rows that disagree, is a listing the plan cannot act on, and reading that row as a
  show judged the sighting and returned the unit on the same road. The binding clause keeps the sighting of an
  entry the loop will not request: the plan requests the instance the directory lists for the host, and the
  attach step refuses an entry bound to no instance or to another one with no request time, so ending that
  sighting, or leaving it unjudged, left a named standby's slot its unit for ever and a slot host outside the
  record's roles no clock; such a standby now returns its unit at the bound, as before the rule. The survey
  does not restate the attach step's conditions: each restatement came short of the step by one clause, the last
  by the record-wide binding check. The step's preconditions for a request, as far as the volume record decides
  them, stand in one function, `requestable`, which the step calls for its refusals and the survey for the
  waiting state, and a test walks every refusal of its type. A table of the function's states, written from the
  code by a seat that wrote none of its forms, holds each of these as a row with its test. The target clause keeps
  the sighting where the plan requests no attach on the slot: an owner bump leaves the slot at the earlier target,
  `Zone::enroll` then starts the shard anew through `Zone::choose` with the slot host as its one candidate, and
  while `choose` refuses that host its entry gets no request time, so the sighting is the one clock that ends it;
  the reservation writes the record's target ahead of the survey that ends the sighting, so the limit holds as
  before. With the slot at the record's target the plan's next step for the entry is its attach request, and a
  hold of the slot host that withholds the step, `DeviceFailureHold`, leaves the sighting ended with no request:
  the entry waits for the hold's length, as an entry does there that no survey sighted. That is kept, because a
  sighting left to age under the hold would return a named standby's in-flight unit and the request behind the
  hold would take it back, which is the fault above. A slot host that is no named standby and whose slot returns
  to it at the record's target after `attach_stuck_us` on another host now takes its attach request where the
  plan ended its attach on the next tick.
- 2026-12-06 02:46. A sweep judges a CANCEL queued under a session whose owner restarted through seven scripted histories of
  `crates/kestrike/src/net/world_tests/histories/restarted_owners.rs`, one new rule text, "a lost session's CANCEL
  was sent under its successor", and one new part of the single-owner world, `Mixed::relaunch_under_client`: a cold
  relaunch that keeps client 0, with its session, its requests and its route, as the next incarnation's client 0.
  `ro1-cancel-across-an-owner-restart` closes the owner, has the client admit a GET under the session it holds,
  restarts the owner under the client and, in one step, has the client open a session, carries the handshake until
  the restarted owner's READY waits at the client, and has the client cancel the GET and poll; a CANCEL the link
  carries toward the owner from that poll on breaks the rule. `ro1-cancel-across-a-renumbered-restart` is the sibling
  whose lost session carries another epoch number, `ro1-cancel-across-an-owner-restart-judged-as-sent` is the
  control, and four falsifiers each leave one premise of the judgment unformed. The stored plant
  `r04-session-generation` names the first history in `expected` and its `miss_cause` is null. The relaunch keeps the
  client and not its link's state: once the dead incarnation's link state is judged and cleared, the state the next
  incarnation's link 0 starts with takes its place behind the end the kept client holds, and the next owner starts on
  a far end of that link. The handshake and the cancel run inside one step, with the world's bookkeeping for each
  owner turn. Reason: the property is the obligation record `a-frame-of-an-ended-session-goes-unsent`, and no sweep
  world kept a client across its owner's boot, so no run offered the client's send filter a frame of the active epoch
  from before the session's first wire generation and the plant was missed with the cause `workload`. A link's
  records are one incarnation's: the owner's datagram accounts are judged against its links' deliveries, and the link
  audit and the capture cursors start empty at a relaunch, so a link that carried its state across two owners would
  fail the accounts rule at the next boundary or need a baseline in each of those judgments; with the state replaced
  only the client crosses, and every existing relaunch, history and profile runs the lines it ran. Moving the client
  onto the next incarnation's link by replacing its transport would need a new accessor in `net/client.rs`, a
  production file, and node lifecycle for a cell of the cluster world is a new capability of that world with its
  generator and checker; both are larger. The frame needs the cancel between the READY's arrival and the poll that
  takes it. A step that waited for the READY would race the controller's own poll of the client, and the run's
  ending would change with the root, so the step that opens the session also carries the handshake and cancels, as
  the regression's one caller does. The judgment has one clause, a CANCEL toward the owner from the cancel's poll on,
  and three premises read from the client's activation count, its session table and the poll's own counts; the
  premise that the poll activated a session keeps a CANCEL that left lawfully under the session the client still
  held from reading as the violation. The family stands among the scenario histories, in the middle of each list,
  so a history family added at a list's end joins as text.
  `cluster-long` stays out of `expected` as before: the record's earlier evidence sentence stated that every traced
  run of six profiles, the five expected and `cluster-long`, calls the planted `of_session` (a scratch trace there
  panicked in all 454,807 `cluster-long` runs on the code of commit c6a14e9f1) and that the profile has no passing
  run at the default counts. Such a profile gives no verdict, and with the `miss_cause` now null this entry holds
  that reason. No sweep ran for these sentences: their figures are the record's earlier ones.
- 2026-12-06 03:32. A change of the `Cargo.lock` at the checkout's top makes the whole plant
  store due: `rust-lane.sh plants-due` prints the lane's whole-store run for
  it, and the trigger sentence of `AGENTS.md` names the lock. This entry adds
  the lock to the list of
  `docs/decisions/2026-12-05-1721-the-plant-store-s-run-is-a-lane-run-by-hand-on-no-job.md`,
  which names the changes an author runs that command for; the rest of that
  entry stands. The lock stands in a list of its own beside the runner's files
  (`PLANTS_STORE_FILES` of `scripts/rust-lane.sh`), and `PLANTS_RUNNER_FILES`
  stays the runner, the scripts it loads or copies and their self-tests.
  Reason: every tree the runner reruns a proof or builds an archive in is a
  worktree of the head, which tracks the lock, and the runner gives no
  verdict in a tree that holds another lock than the checkout's. So a change
  of the lock alone changes the dependencies each plant's proof and archive
  build with, no plant's record names the lock, and the command read
  `not due` for it. A proof that no longer fails on its
  plant under the new resolution shows in the lane's run and nowhere else.
  The rule reads the file whole and no build graph, so the whole-store run,
  52 minutes on 8 processors by the lane's figure, falls on every pull request
  that changes a line of the lock. That is a change of a locked version,
  which is a pull request of its own by `AGENTS.md`, and it is each ordinary
  pull request whose change of a manifest commits the lock lines that follow
  from it: a dependency of any crate of the workspace added or removed, and a
  crate of the workspace added, removed, renamed or given another version. A
  lock line of a package outside the builds of `kestrike` and
  `campaign` changes no plant's build and makes the store due all the same.
  The root `Cargo.toml`, `.cargo/config.toml` and the manifest and build
  script of `kestrike` reach every plant's build in the same way, as files
  of the head's tree that no plant's record names, and they stay outside the
  list. That is a limit of the rule and rests on no difference between those
  four and the lock: a change of one of them alone reads `not due`, and a proof it
  keeps from failing on its plant shows in the next run of the store. The
  limit is taken for the run's cost. Of the commits of `main` at
  `16074fac14ad`, 11 change the lock and 60 change one of the four and not the
  lock, so a list that held the four would make the store due, and ask for
  the 52-minute run by hand, for 71 of those commits where this one does for
  11. The lock is no file of the runner: a rule keyed to
  the runner's files, as the guide's rule for the runner's self-test is, has
  nothing to read in a change of dependencies, so the two lists stay apart.
- 2026-12-06 03:50. The lane `plants` of `scripts/rust-lane.sh` runs in CI in the job `plants`
  of `.github/workflows/agent-checks.yml`: over the whole store, on the
  schedule and on dispatch, behind `preflight` and `workspace` and outside
  `rust-gate`. The job's `Plant store` step names two Cargo jobs, and a
  failed run uploads the runner's logs from its work directory. The job
  `plant-runner` runs `scripts/test-plant-runner.py` on the same events,
  behind `workspace` and outside `rust-gate`, and no job runs that self-test
  on a pull request or on a push. This entry corrects
  `docs/decisions/2026-12-05-1721-the-plant-store-s-run-is-a-lane-run-by-hand-on-no-job.md`
  where that entry says that no workflow job runs the lane: a job runs it at
  night and on dispatch, and none on a pull request or on a push, where an
  author still runs the lane command that `rust-lane.sh plants-due` prints.
  The rest of that entry stands.
  Reason: that entry left the nightly job to a workflow change the owner
  merges, and this is that change. The run is a long test by the lane
  admission rule, 52 minutes for nine plants on a worker of 8 processors, so
  it stays off the pull-request and push paths and outside the gate, where a
  red run holds back no other lane. Two Cargo jobs are
  the count at which the workspace job builds the `kestrike` library test
  target on the same runner class, the target a proof's rerun builds, and no
  run of the lane on that class has measured four. The runner's work
  directory lies in the runner's temporary directory, which goes with the
  job, and the runner's reasons name logs there, so a red run keeps them. The
  self-test took 1 minute 51 seconds on an aarch64 host of 8 processors and
  has no measured time on a runner; the three newest green runs of
  `comment-policy` took 25 minutes 51 seconds to 26 minutes 23 seconds of
  that job's 30, and the lane admission rule puts nothing long on a
  pull-request or push path without the owner's approval, which no record
  holds for this self-test. So it runs at night in a job of its own, as the
  FIS controller suite does, and an author runs it before a push as
  `docs/agents/simulation.md` says.
- 2026-12-06 05:00. The workspace lane holds its run of the case that mounts, which runs outside
  the hold, to every regular file that stood under the evidence ahead of it,
  less `unheld.txt`, the file the run's step writes: `unheld_case` of
  `scripts/rust-lane.sh` fails with the names of the files the run changed,
  removed or replaced, and a file the run makes at a new name fails nothing.
  The lane holds no other step to the files that stand: the listings and the
  protocol contract step start test binaries outside the hold as well, with no
  such comparison.
  `scripts/peak-rss.py holds` makes its probe file under a name of the call's
  own. `unheld_gap` of `scripts/verify-receipts.py` takes a case's line by
  `STARTED` of `scripts/select-tests.py`. `stop_group` reads `kill -0` on the
  leader ahead of its `wait -n` and keeps the wait and the 30-second grace: it
  does not poll.
  Reason: the guard named three listings, and `pins.txt`, which the receipt
  binds, stood beside them unguarded; a list with that name added would leave
  out the next file a step writes ahead of the run, and the whole directory
  needs no later entry. A new name is left alone because the suite and the
  contract step write their own files over what stands at their names and the
  credit of a workspace receipt reads no other file, so a refusal there would
  fail a lane for bytes no receipt binds. The hold is the suite's, and the
  comparison answers for the one case of the suite that the hold puts outside
  it, so that the cases of a held suite, that one among them, leave the
  evidence as it stood. The listings run no case, and the contract step runs
  one case from a build of its own behind the suite. Both are steps of the
  lane, as `check`, `clippy` and the builds are, which run the workspace's
  build scripts while `pins.txt` stands, and as the census is, which runs a
  script behind the suite's evidence. None of those
  steps is held, and a comparison around the two that start a test binary
  would leave the others as they are: to hold every step behind `pins.txt` is
  a change to the lane of its own. With one fixed probe name an entry at
  it turns the kernel's answer into the name-exists error, which says nothing
  of the hold, and the suite then ran unheld on a kernel that offers the
  domain. The credit's own pattern for a case's line took no name with a mode
  behind it and no line without an outcome, both of which libtest writes, so
  the credit reads by the pattern the selection judge reads a run by. Bash
  drops a finished background job from its table when it next reads a command
  string, and `wait -n` on the process ID of such a job waits for the grace
  alone. The lane reads no command string between the TERM and the wait, so
  the read ahead of the wait is exact there. A DEBUG trap, which the lane's
  self-test uses to send a stop, has the shell read one ahead of every
  command, and leaves a window between the read and the wait that a poll of
  `kill -0` in place of the wait would close. The poll would add a tenth of a
  second to every stop and take away the `sleep 30` that the self-test's case
  of a stop in `deadline`'s start window keys its stand-in on, and no lane
  runs under a DEBUG trap.
- 2026-12-06 05:40. The reason `cluster-long` stays out of `expected` for two plants that a scripted history catches stands in this entry,
  which completes
  `docs/decisions/2026-12-05-2221-a-ready-fill-s-publication-on-a-lost-volume-is-judged-by-a-scripted-history-under-its-own-rule.md`
  for `r06-lost-publication` and
  `docs/decisions/2026-12-05-2234-a-scripted-history-catches-the-plant-of-a-get-admitted-behind-its-cancel.md` for
  `r02-cancel-fresh`. Each of the two belongs to the change that set its plant's `miss_cause` to `null` and so removed the
  evidence sentence that held the reason, and neither names `cluster-long`. The reason is one for the two plants, as their
  records stated it: `cluster-long` has no passing run on the unpatched head at the default counts. A catch needs a
  suspect whose seed passes on the unpatched head, as the header of `scripts/plant-runner.py` states, so the profile can
  give none, and by the guide its `no_pass` in a planted sweep blocks a miss; each plant keeps other expected profiles.
  Each record's last evidence sentence stated the reason beside the trace that showed the profile's runs execute planted
  code. For `r02-cancel-fresh`: "a trace at the entry of the planted `ServeCore::cancel` fired in all 170,539
  `cluster-long` runs swept, each of them a call to `cancel`, and `cluster-long` stays out of `expected` because the
  profile has no passing run at the default counts". For `r06-lost-publication`: a scratch trace ahead of the planted
  `is_lost` check of `WritableFill::publish` panicked in all 493,086 `cluster-long` runs on the code of commit c6a14e9f1,
  and "`cluster-long` stays out of `expected`, although each of its traced runs reaches the planted check, because the
  profile has no passing run at the default counts". `r03-grant-refusal` needs nothing here:
  `docs/decisions/2026-12-06-0046-a-scripted-history-catches-the-plant-of-a-get-admitted-after-its-grant-refusal.md` holds
  its reason. Reason: `docs/agents/simulation.md` puts the reason for a left-out profile in the plant's evidence sentence
  or, where the plant's `miss_cause` is `null`, in the decision entry of the change that made it so, and a landed entry
  stays as it landed, so what the two entries lack stands in a new entry that names them. One entry holds the two because
  the reason is one rule applied twice. Without it, no committed text says for these two plants why a profile whose every
  traced run executes the planted code is absent from `expected`, and the next scratch trace at a planted line would bring
  the question back.
- 2026-12-06 05:52. The shared walk of `scripts/verify-receipts.py` and the lists of
  `scripts/subject-lists.py` read six more shapes of Rust source as rustc 1.99.0
  reads them, each with a case that failed first in
  `scripts/test-verify-receipts.py` or in `scripts/test-agent-hooks.py`. An
  `include!` of a file that cannot be read adds no item and takes none from the
  scope that holds the call, where one such file ended the read of the scope. An
  included file owns its directory: an item of it has its file there, a block of
  it its directory there, and a `path` value of it is relative to it, where the
  walk took all three from the scope that includes. A file that a `path` value
  inside `cfg_attr` and the item's name both give is walked once as an owner of
  its directory and once as none. A shebang line is passed over ahead of a
  file's inner attributes. In the words of a comment or a literal the lists read
  a character outside ASCII that continues no identifier as a blank, so a path
  starts behind a quotation mark and a dash between two paths leaves two. The
  lists load the lexer of `scripts/judge-rc11.py` behind the script when they
  start, and a fault of either load ends the program with 2. This entry amends
  `docs/decisions/2026-12-06-0045-the-subject-lists-take-their-code-and-their-mod-items-from-the-walk-of-verify-receipts.md`
  in one sentence: an item of an included file is an item of the place that
  includes it, and its file is looked up from the directory of the included
  file. No row of `verification/kani/subjects.json` or
  `verification/loom/subjects.json` moves, and `admit` credits the regression
  tests it credited. The walk weighs no `cfg` on the way to a test but
  `cfg(any())` and `cfg(false)`, as before: it credits a test under conditions
  that no build meets together. Reason: none of the six shapes stands in the
  tree, so no verdict moves, and each cure closes a place where a later file
  would be read otherwise than the compiler reads it, with a subject dropped
  from a list without a word or a regression test credited at a file that rustc
  does not compile as that module. An `include!` target that cannot be read is
  passed over and not refused because rustc refuses a build that compiles the
  call, so a tree that builds holds it behind a condition, and the refusal took
  the items beside the call from the lists. The lexer's fault names the lexer
  and not the script, since the line is what an operator acts on.
- 2026-12-06 06:40. `history_names` of `scripts/verify-receipts.py` reads the parameter list of a
  history constructor to the parenthesis that closes it, counted over the
  masked code, and takes the fn for a constructor where `-> History` follows
  that parenthesis. The pattern before ended the list at its first closing
  parenthesis, so a constructor with a tuple parameter, or with a parameter of
  a fn pointer's type, was none, and none of the histories that it builds
  resolved by name; a fn with `-> History` inside its list that returns another
  type was read as one. No constructor of the tree holds a parenthesis in its
  list, and `admit` resolves the 553 names it resolved. Reason: an intake row
  names a history by its quoted name, and a name that does not resolve refuses
  the row, so a constructor written with a tuple parameter refused every row
  of its histories and failed the count of the self-test, where the cure
  belongs in the reader and not in the constructor's signature.
- 2026-12-06 08:05. `regression_gap` of `scripts/verify-receipts.py` credits a test ID of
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
- 2026-12-06 08:30. The shared walk of `scripts/verify-receipts.py` follows no `include!` call
  that has `#[cfg(any())]` or `#[cfg(false)]` among the attributes above it:
  rustc takes such a call out of every build, as it takes an item, so the
  file adds no item to the scope that holds the call, in `regression_gap` and
  in the lists of `scripts/subject-lists.py` alike. The walk followed the call
  before and credited a test that came in through it alone. `crate_roots` of
  the same script, which splices each sibling file that a crate's root
  includes into the root's text, reads that file with `crate_source`, the
  walk's own reader, and keeps the line of a call whose file that reader
  cannot read: one that is absent, no regular file of the crate, no UTF-8,
  over the byte bound or cut inside a block comment. The read of an absent
  file ended `admit` with a traceback before, and a comment that never closes
  took each item behind the call out of the root. A test that only such a
  file could declare has no witness. `history_names`
  reads the header of a history constructor, its parameter list and its
  return type in the masked code alone, where it searched the header in the
  view that keeps the words of a literal, and it reads a constructor's name
  with its `r#`, keeps the constructor by its word and finds a call by that
  word with or without the `r#`. `scripts/subject-lists.py` ends with 2 and
  the line that names the file where the script it loads, or that script's
  lexer, ends its own load with an exit. None of the five shapes stands in
  the tree, so no verdict and no row of a list moves. This entry extends
  `docs/decisions/2026-12-06-0552-the-shared-walk-and-the-subject-lists-read-six-more-shapes-as-rustc-does.md`,
  whose sentence that the walk weighs `cfg(any())` and `cfg(false)` on the way
  to a test now holds for a call as for an item, whose rule for an `include!`
  of a file that cannot be read now holds in both readers of the call, and
  whose status 2 for a load that fails now holds for a load that exits, and
  `docs/decisions/2026-12-06-0640-a-history-constructor-s-parameter-list-runs-to-the-parenthesis-that-closes-it.md`,
  whose constructor may now have a raw name. An `include!` of a file that
  cannot be read is still passed over whatever stands above the call: the
  walk cannot prove that a build compiles a call, since the condition can
  stand on the block or on the `mod` item around it, and a crate that no
  configuration compiles fails the `workspace` lane. Reason: the first
  reading credited a regression test that no build compiles, the kind of
  credit the walk exists to refuse, and the cure is the test that
  `direct_matches` applies to an item. The second reader crashed on the input
  the first passes over, so a tree that builds could not be judged at all,
  and one rule for both readers is the smaller contract. A header found in
  one view and closed in another paired the words of a string with the
  parentheses of code, and a name that stops at `#` refused every row of a
  constructor that rustc accepts. An exit of a loaded file gave the program a
  status of that file's choosing, 1 among them, which is the status of a list
  that differs.
- 2026-12-06 10:15. `regression_gap` of `scripts/verify-receipts.py` weighs the ways of each
  root of a test's target, the library's and the binary's, where it weighed
  those of the first root that has one: cargo builds each root with its
  harness, so a test that the library's item rules out and the binary's item
  brings in has an ID. A predicate that does not parse on a way to a
  declaration of the test in the regression file refuses the ID also where a
  build meets another declaration of the name, ahead of it or behind it,
  and it does so also on a declaration of the test and on a `mod` item of a
  name on the way that stands under `#[cfg(any())]` or `#[cfg(false)]`,
  which gives no way to the test: the walk refuses an ID where a predicate
  on its way fails the walk's own reader, wherever the attribute stands.
  rustc 1.99.0 refuses the file for a fault of its lexer anywhere, as a
  delimiter that does not match, and for a malformed predicate that it
  evaluates; it evaluates an item's `cfg` attributes in source order and
  reads none behind the first false one, so behind a false `cfg` the refusal
  of a predicate with matched delimiters, as `not(a, b)`, is the walk's own
  rule, stricter than the compiler and toward refusal. The walk reads no
  other attribute of a file for a parse failure, since a macro's body may
  hold the words of a `cfg` that are no predicate yet. A way that
  the walk cannot weigh for a bound of its own, and one whose conditions no
  build meets, refuse the ID only where no build meets another. `cfg_formula`
  refuses a keyword and a reserved word of edition 2024 as the name of an
  option, and the raw identifier of `crate`, `self`, `super`, `Self` and `_`,
  as rustc 1.99.0 does, and it refuses by its text a predicate that nests
  deeper than 64 parentheses, where its recursion ended `admit` with a
  traceback near a thousand. `crate_source`, the reader of the shared walk,
  gives a file's text as rustc gives it to its lexer, without a byte-order
  mark at its first character and with a line feed for each carriage return
  that a line feed follows, and `cfg_value` refuses a carriage return that
  stands alone in a value. No tracked Rust file holds the mark or a carriage
  return, and no predicate of the tree holds a keyword or nests past a few
  levels, so no verdict of the tree moves. This entry extends
  `docs/decisions/2026-12-06-0805-a-regression-test-counts-where-some-test-build-meets-every-condition-on-a-way-to-it.md`,
  whose sentence that a predicate that does not parse refuses the ID now
  holds beside a met declaration, and whose bound of 16 names now stands
  beside a bound of 64 parentheses. Reason: each of the six is a place where
  the walk read otherwise than rustc and cargo do, five of them toward credit
  for a test that no build compiles and one toward the refusal of a test
  that cargo runs. The bound stands in place of a second parser because the
  evaluation recurses as the parse does and no source nests that deep. The
  reader normalizes the text in one place because the mark and the pair
  change what an attribute line, an inner attribute and a shebang are for
  each reader behind it. A source on a later root's way that cannot be read
  now refuses the ID also where an earlier way is met, which is the cost of
  reading each way for a predicate that does not parse.
- 2026-12-06 10:50. A census slot takes an in-flight unit of `enroll_inflight_max` in two ways only: by its reservation, which
  `Zone::admit` admits under the limit, and by asking. The loop keeps the slots that held a unit behind its last
  survey that read a census: those the plan counted, and each reservation whose census write the loop committed
  behind it (`plan::Memory::units`, at most the limit and the tick's exchanges, no store write). A slot whose
  clauses hold (`Zone::holds_slot`) keeps its unit
  where that list names it; every other such slot asks, and the slots that ask take the units the kept slots
  leave, a fresh need first, then by shard, ahead of the tick's new starts. A slot that finds none free is not
  counted, takes no `RecordAttach` and no `Attach`, and asks again on the next survey. A named standby whose
  live entry is in the stuck set or past its bound fails its clause, asks for nothing and keeps its attach step:
  the one slot with a step and no unit. The slot of a shard the survey did not read keeps the unit the list names
  for it and asks for none, and a survey with no census leaves the list as it stands. Reason: every clause of
  `Zone::holds_slot` was read anew on each survey, so a slot whose clause failed on one survey and held on a
  later one had its unit again with nobody asking whether one was free, and the plan counted two units at a limit
  of one by ten doors (the stuck set that lets go, a `Closed` bound that lifts, a repaired binding, a host that
  reads lost and then live, a released entry, a drain taken back, an accepted displacing host, an unread shard, a
  restart, a relisted shard). The rule is stated on the slot and not on the stuck set so that it holds all of
  them. The list holds the slots with a unit and not the slots without one, because a list of returned slots
  cannot tell a slot the loop has never read from one that holds, and a new loop, whose list is empty, must ask
  every slot for the count to hold from its first survey; the price is that a start admitted ahead of a restart
  can wait behind the slot that had given its unit away, until that slot enrolls or gives it away again
  `attach_stuck_us` behind the new loop's first request or sighting of it. A mark in the census entry would
  survive a restart, and was not taken: it is a format change of a versioned record and one more exact-version
  write for each return. A kept slot past the limit asks as well, so the plan counts at most the limit whatever
  list it is given. With that, the count on which an attach record waited behind the live attaches
  (`attaching_now`) can never reach the limit for a slot that holds a unit, and the gate is removed with its
  count of bare slots. The plan marks each slot's reading on its shard (`ShardPlan::unit`: absent, held or
  waiting) and hands the free units out over the shards in place, in a function that only a survey with an
  asking slot calls (`grant`), so the rule allocates nothing, and the survey
  writes the counted slots alone, none where the plan counts no unit: a tick with no slot in flight runs no
  instruction more than before the rule, and a plan in which slots ask makes no allocation more. A slot that
  waits carries no blocker, as a start that waits for a unit carries none, and
  a `Designate` is not withheld: it ends an enrollment and takes no unit. The wait of a slot behind a start
  under a hold that stops no clock has no bound in the plan; its shard reads `enrolling` on every tick and counts
  in `enrolling_past` once it has read so for longer than `attach_stuck_us`, the signal of the alarm
  `enrolling-past-stuck-bound`, whose row in `RB-route-standby-capacity` now names the wait. The property stands
  in the record `zone-loop-in-flight-units` with a harness over every history of four events on two shards.
  A slot that holds a unit and whose host's attach the tick ends hands the unit to its shard's replacement,
  whether it kept the unit or asked and took it in that plan: the replacement's start passes the limit and adds
  no unit, so a shard is not charged twice for one enrollment. The plan notes an asking slot for this only where
  the tick ends its host, so a plan with no such end allocates nothing more. `status.json` prints neither a
  slot's reading nor the tick's steps, and its format stays as it is: the runbook's row has the operator read
  `inflight` beside the limit, takes a document below the limit as one in which no slot waits, and leaves a
  document at the limit undecided, each row read by its own phase. A field for the slot's reading was not taken,
  because it changes the status format that every reader of `status.json` meets, and the alarm's signal does not
  need it.
- 2026-12-06 10:55. The entry
  `docs/decisions/2026-12-06-0640-a-history-constructor-s-parameter-list-runs-to-the-parenthesis-that-closes-it.md`
  says that no constructor of the tree holds a parenthesis in its list, "and
  `admit` resolves the 553 names it resolved". This entry corrects that
  sentence: the change of `history_names` left `admit` resolving each name
  that it resolved before, and the statement holds for whatever count the
  tree holds. The arrays of the histories held 571 names at
  `7e5622fbf548`, the commit of `main` that carries the entry, as
  `history_names` of `scripts/verify-receipts.py` counts them there. The
  entry file of 06:40 stays as it landed. Reason: the entry states what the
  change did, that no name stopped resolving, and a count of names is true of
  one tree alone and wrong at the next landing that adds a history; the
  entry landed with the earlier count while the tree it landed on already
  held more names, and a landed entry file is corrected by a new entry that
  names it.
- 2026-12-06 13:10. The end of an attach entry that binds no instance is an end that binds: the
  one exact-version replace of `Reconciler::end_attach_bound` moves the entry
  to ended and binds the instance the zone loop's directory lists for the
  entry's host. `end_binds` of `failover/reconcile.rs` states when: the entry
  is a live attach that binds none, no foreign key pins it, and no attach or
  ended entry of the record binds that instance. `Zone::ends` plans that end
  for an entry in the stuck set alone, and only where the end has an instance
  to bind. The plan decides that once, from the directory and the volume
  record the end step reads: where the directory lists no entry for the host
  or the instance is bound it plans no step for the entry and names its host
  in `Plan::refused`, and `ZoneLoop::actuate` reports `Alarm(Binding)` on an
  `End` of that host on every tick outside warm-up, for which no step runs.
  Under warm-up the plan withholds every line, this one included, and the
  status shows `holds.warm_up`. The end step (`ZoneLoop::end`) reads the
  host's directory row again, waits where it changed behind the survey, and
  keeps its own alarm, with no write, for a plan that hands it an entry with
  no instance to bind. `end_ready` and `Reconciler::end_attach` stay as they
  were, so a lost or draining host's entry that binds none still takes no end
  (DRAIN-YIELDS) and the capacity end takes none. The volume record's
  successor rule admits the move the one write needs: its host's live attach
  that binds no instance may take its first instance in the write that ends
  it, as it could while it stayed an attach (BIND-AT-ATTACH). In the same
  change a sighting of `ZoneLoop::stuck` starts at the first survey that shows
  the entry's instance in a row or finds the entry in any state but waiting
  for its first attach request, so an entry on its own census slot that can
  take no request, the slot at an earlier target or the record one the attach
  step refuses, has a clock. Reason: an entry that can never get a request has
  no exit but its clock, and the stuck set could not end an entry that binds
  no instance, because `end_ready` refuses it. That refusal keeps a rule worth
  keeping, named END-BINDS here: every ended entry names the instance its
  detach witness and its gone mark are judged against. An entry ended with no
  instance would never turn gone, its host's attachment would stay listed with
  no step to detach it, admitted by the owner's poll only through the owner's
  own lookup of the host, and its host's own entry would close every later
  attach of it. Three forms keep the rule. Binding the entry in a step of its
  own and leaving it live turns it into an entry the attach step requests,
  which is no end and needs a new step in the plan. Two writes in the one end
  step, the binding and then the end, use two moves the successor rule already
  admitted and leave the rule alone, at one more round trip of the end and a
  state between the writes in which the entry is live, bound and requestable.
  One write is the form taken: the binding and the end commit together or not
  at all under the one condition on the record the step read, and an end costs
  the round trips it cost before. Its price is the successor rule's new move,
  which the catalog had stated as a refusal (an instance bound to an attach as
  it ends). The move ends in a record that the two admitted moves reach in two
  writes, so it puts no record within reach that was out of it, and the rule
  still refuses a bound attach's instance changed as it ends, an instance
  given to an entry the record already holds ended, and one given to an attach
  that a later event of its host hides. The instance read is safe to bind
  because a chain of admitted directories never gives a host another instance
  (ONE-IDENTITY); the step's second read of the row covers a directory the
  loop admitted behind the survey. The refusal is the plan's and no step's
  because a step that alarms stops its shard's later steps for the tick and is
  charged a write: an `End` planned on every tick for an entry it can never
  end would hold back the release of another host's ended entry, the shard's
  reservation and its capacity end for as long as the record stands, each of
  which runs without it. The line that names the host stays, as the entry's
  one signal past the bound, and the hosts `Zone::incumbent` and
  `Zone::crowded` read as ending leave the entry out. The plan takes the
  binding end as stuck alone because the clock is the exit of last resort: a
  lost or draining slot host already yields its slot, and its entry that binds
  none either is bound by the next standby's attach record or, off its slot,
  is sighted and ended by its clock, which costs `attach_stuck_us` of one live
  place on a volume that holds such an entry.
- 2026-12-06 14:35. The cases of `scripts/test-fis-controller.py` judge by an event, or by the
  order of two events, that the case itself observes, and a span of the host's
  clock decides a case only where its subject is a deadline. An in-process
  case times the controller on a clock the test holds, which moves by the
  controller's own sleeps, or reads the limit, the deadline or the wait the
  controller gave. The fake AWS keeps a fake experiment's fault until one
  sample has gone out with the case's timeout in the log, where the fake case
  is to observe one, and `lost: final` loses the samples after that one. The
  fake case of a family stop proven under a running fault stays until the
  stop is asked for, where the case's end would end the fake experiment. The
  2 s effect timeout of `setUp` stays the default, also for an episode that
  waits out no window. An episode that needs more room names the window it
  needs: a 60 s effect timeout, a bound of a hang alone, where it waits out
  no window, and ten seconds, with the reason, where its subject is a window
  that passes while fake calls must answer inside a window of that length.
  The episodes given that room so far read red under the load the reason
  names. The limit of this decision: an episode that keeps the 2 s default
  and needs fake calls to answer inside that window can still read red by the
  window on a loaded host, while the controller does what the case states.
  `test_an_experiment_that_differs_from_the_controller_s_template_is_invalid_and_stopped`
  read red so in one loaded run of the file, where the stop, a lost read and
  the sample that sees the end must answer inside the 2 s. Issue #3072 takes
  those episodes, with fakes that answer in the test's own process. Reason:
  on a host that ran 200 busy loops on 8 cores, twelve cases read red by the
  fake's own wall clock or by a 2 s window that had to hold several fake
  calls, while the controller did what each case states; a red line of that
  kind says nothing about the controller, and a bound that stops a hang alone
  costs no time where no window passes. A wider window for every episode that
  waits one out would be paid in the file's seconds, and the `fis-controller`
  job that runs the file on the schedule ends at its 15 minutes.
- 2026-12-06 14:52. A case of `scripts/test-rust-lane.py` rests its verdict on an event it
  observes or on figures the lane itself states. A bound of seconds stays in
  two places: where it stops a hang, and where the case's subject is a
  deadline, and there the case's docstring or comment names the room the
  deadline needs and what a host must be to lose it. Seven groups of cases
  change by that rule. The case of the Kani batches' lines requires that the
  batches' figures together are no more than the run's and that each batch's
  figure is under the batch's own interval in the run record and the second
  whole figures round by, where it required each later batch to state under
  two seconds. The two cases of a step's line, over the lines of `step` alone
  and over the workspace lane's build steps and listings, require that the
  steps' figures together are no more than the seconds the lines' shell
  states of itself at its end, where they required each step that ends at
  once to state under five. The three TLC cases bound the seconds the lane
  had spent ahead of its run twice: by the lane's own lines, at most its
  `tlc-lane` figure less its `tlc` figure, and at the run's boundary, where
  the two cases of the limit read the seconds from the lane's start to its
  timer's and the case of the run's line the seconds between the lane's
  records `tlc.argv` and `tlc.exit`; they allowed the lane ten seconds and
  the run's start and end four. The case of the FIS campaign's budget bounds
  the lane's seconds over its build by a reading ahead of the lane's start
  and one at the campaign's, where it allowed eight. The two cases of a stop
  that finds its leader reaped run with `stop_group`'s grace as a stand-in
  timer that does not end while the case waits, and judge by the lane's end
  at 143 inside `HANG`. This corrects the entry of
  `docs/decisions/2026-12-06-0056-a-lane-self-test-waits-for-the-event-it-judges-and-a-stop-is-put-off-while-a-deadline-starts.md`
  for one of the two cases it kept the runner's 7.5 seconds in, the stop
  right behind a leader's reap; the case of a stop while a finished batch
  drains keeps them, since the runner's next signal is its subject, and its
  docstring names the room. The case of a probe that does not end reads
  which bound ended the probe from the lane's standard error and no longer
  times the lane's lines. The case of the copier's 30 seconds keeps its bound
  of 50 and reads it between the record of the suite's exit and the lane's
  line on its standard error. The cases of the listing's deadline and of the
  Kani total keep their deadlines as they stood. Reason: the whole file under
  200 busy loops on an 8-core host failed the case of the Kani batches' lines
  with a sound lane, four batches of 34 stating two seconds, and each of the
  other cases held a span of the host's clock that a slower host loses the
  same way: ten seconds for the TLC lane's work ahead of its run, four for
  the run's start and end, five for a step that ends at once, eight for the
  FIS lane's lines around its build, 7.5 for a stop's own lines, 15 and 20
  for the lines of the suite's stand-in lane around a wait. A shell's
  `SECONDS` differences over spans that lie inside one another keep their
  order on a host of any speed, so a comparison of the lane's lines rejects
  what the fixed figure rejected, a limit that lacks more than the lane had
  spent and a figure counted from the lane's start, and fails no sound lane.
  A figure of the lane that is taken behind the span it bounds leaves the
  host's seconds between the two to hide a wrong figure, as the judgment's
  seconds hide a TLC run's line counted from the lane's start and the last
  record's a Kani batch's. So such a comparison is joined by one at the
  span's own ends, which the lane's records or the case's stand-ins mark: a
  batch's interval in the run record, the two files the lane writes around
  the TLC run, the timer's start, the campaign's start. A stop that sits out
  a grace is told from one that does not by whether it ends while the grace
  cannot, which no count of seconds is needed for. The standard error of the
  probe's case already held its verdict whole. The copier's wait, the two
  deadlines and the runner's signal are what their cases are about, so they
  are judged by a clock, and the copier's is read where the lane's shell
  starts no process between the two events.
- 2026-12-06 16:37. The end that binds its instance (END-BINDS) is enrolled as a Quint model of
  its own, `quint/endbind.qnt`, beside `quint/standbys.qnt`, with committed
  traces that replay against `Reconciler::end_attach_bound`, `end_attach`,
  `detachable` and `release_attach` and against the volume record's successor
  rule. The model takes the instance the caller's directory lists for a host
  as a free argument of the end, the absent row included, and holds one
  volume record under a fixed shard record. Its rerun at a later change
  stands on the Quint runner's family, the case list of
  `verification/quint/expected.json`, the model digest each committed trace
  records, and the replay of the committed traces under plain `cargo test`;
  `verification/models/links.json` takes no row for it. Reason: the standbys
  model takes the end mark, the pair drop, the detach and the gone mark as
  one step, so it holds no entry that is ended and not yet gone, the state
  END-BINDS speaks of, and its state has no instance; splitting that step and
  adding an instance to each entry would move its 216 cases, the pinned
  distinct-state counts of its searches and its 97 committed traces for a
  property that reads no census, no shard population and no loss evidence. A
  free lookup makes the model's invariants hold for every directory a caller
  could read, and leaves the zone loop's own read of the directory row, its
  second read and the two rules that read rests on (ONE-IDENTITY and
  TICK-ORDER) to the tests of `failover/zone_loop`. The links registry stays
  as it is because `scripts/model-links.py` enrolls TLA+ models alone: it
  refuses a model outside `tla/` and reads action sets from `tla/check.py`,
  and widening that tool is a change of its own.
- 2026-12-06 17:22. `on_signal` of `scripts/rust-lane.sh` waits for the timer of a `deadline`
  only where its `kill` found a process at the timer's ID. The lane still
  exits with no timer left to list: a `kill` that finds a process, a zombie
  among them, names a timer the shell has not reaped, and the `wait` takes
  its exit; a `kill` that finds none names a timer the kernel has already
  given the shell. This narrows one sentence of
  `docs/decisions/2026-12-06-0056-a-lane-self-test-waits-for-the-event-it-judges-and-a-stop-is-put-off-while-a-deadline-starts.md`,
  "the handler waits for the timer it ends", to the timers that are still
  there to wait for. Two cases of `scripts/test-rust-lane.py` bring the stop
  to the shell at the one point that tells the two handlers apart, by a
  trace of the shell they started: one sends the two signals by process ID,
  the other brings on the limit of the lane's step as the workflow writes it,
  under `timeout --kill-after`. Where the kernel refuses the trace, the
  cases are not run and say so. Reason: a stop of a lane hung in the handler
  until the lane's command ended by itself. One TERM to the shell's process
  group, as `timeout` and a `killpg` send it, reaches the shell and the
  timer, and the timer can exit first. Bash leaves a `wait` for a trapped
  signal by a jump out of its signal handler, and where the kernel had just
  ended the shell's `wait4` with the timer's exit, the jump drops that
  exit: the kernel has reaped the timer, and the shell's job table holds it
  as running. The handler's `wait` for it was then a wait for any child, and
  the one child left was the command, which the handler stops only behind
  that line. Under `timeout --kill-after` the shell was killed there at the
  grace's end and the command, a session of its own that no signal of
  `timeout` reaches, ran on behind the step. A host under load makes the
  order by itself, in a part of its stops; the trace makes it in every run,
  so the cases fail on the handler that always waits and need no load and
  no span of a clock.
- 2026-12-06 18:00. An episode of `scripts/test-fis-controller.py` whose subject is a window
  that passes ends that window at a request its plan names, and does not wait
  the window's length out. The plan's `clock_skips` names the request and its
  count; at that request the fake AWS adds the window's length to the clock of
  the controller, which such an episode runs under the launcher `CLOCKED`:
  the launcher loads `scripts/fis-controller.py` from its file and gives its
  `time` the host's clock plus the seconds the fake wrote. The host's clock
  still runs under it, so the fakes' own clocks, the sleeps and the call
  allowances are as in a plain run, and every call inside a window keeps the
  window's whole room. Seven cases use it: the six with the ten-second
  window of `WINDOW_OF_CALLS`, and the paged listing with its 11 s scan. The
  paged listing's case then asserts that no request follows the one its
  scan's window ended at. An episode with no `clock_skips` runs the script
  itself, as before. Reason: the operator contract has one `effect_timeout_seconds`
  for every window of an episode, so a window wide enough for the fake calls
  that must answer inside one also made the window that is meant to pass ten
  seconds long, and the file took 58 s longer alone than before those windows
  were widened. With a skip a window that passes costs no wait, and the
  calls keep their room.
- 2026-12-06 23:38. An episode of `scripts/test-fis-controller.py` that states the controller's
  logic runs the controller in the test's own process: `run_episode` loads
  `scripts/fis-controller.py` from its file, calls its `main` on the episode's
  arguments and gives the module a `subprocess` that answers a call of the fake
  AWS in that process, from the fake's own program text, with the reply, the
  exit status, the call's environment and the call's limit as a process gives
  them. The script is not changed, and the fake case stays the controller's
  real child, which it spawns, waits for, terminates and kills. A case whose
  subject is a process keeps it and says so in one line: the eight that send
  the controller a signal, the two that read a fake AWS call killed at its
  limit, and the two that plant an `--aws` command of their own. Every episode
  asserts that no call of the fake AWS was answered by another process. A
  plan's count that stands for every listing of an episode is `EVERY`, a count
  no window holds, where it was 1000: with an answer that takes no time the
  62 s of a deleted template's listing hold 1,240 polls. The three episodes
  that wait that listing out, since no answer ends it, name a 2 s call
  allowance and wait 4 s; an answer in the test's own process takes no part
  of an allowance, so a short one cuts no call. An episode's end leaves the
  test runner what a controller's exit leaves its parent: the runner's signal
  handlers, its signal mask and the host reservation are given back, a timer
  the runner armed is armed again with the seconds it has left, and a
  `SIGTERM` or `SIGINT` the controller took as its episode's interruption is
  raised again for the runner once the episode has ended with its receipt.
  This entry corrects two sentences of the entry
  `docs/decisions/2026-12-06-1800-the-fis-controller-s-self-test-ends-a-window-that-is-meant-to-pass-at-a-request-its-episode-names.md`.
  That entry says an episode whose plan names `clock_skips` runs under the
  launcher `CLOCKED`: six of its seven cases run their episodes through
  `run_episode`, so in the test's own process, where the module's `time` is a
  `SkippedClock`, the host's clock plus the seconds the fake AWS wrote into
  the file `clock-skips`, and `CLOCKED` stays for the one case that sends a
  signal to a controller process under a skip. That entry says an episode with
  no `clock_skips` runs the script itself: no episode through `run_episode`
  runs the script as a process, with a skip or with none, and a case that
  keeps the controller's process runs the script itself where its plan names
  no skip. Reason: a fake AWS
  call was one Python process, an episode's 2 s effect window holds one to
  five of them, and on a loaded host a call took long enough that another
  handful of such episodes read red by the window in each run while the
  controller did what each case states; an answer in the test's own process
  leaves no process start inside a window, and the file takes fewer seconds.
  The limit: an episode still reads its fake case's observations, which a
  real child writes, inside the window it keeps, and a case that keeps its
  processes can still read red by a window on a loaded host.
- 2026-12-07 01:50. `Lane.kill` of `scripts/hardware-lane.py` looks at the lane's signal once
  more, behind the write of the host's kill marker and ahead of the SIGKILL.
  Where a signal stands there it removes the marker, records the stop as a
  lane signal and closes the case as the poll's look at the signal closes it.
  That look is the last one: a signal that comes behind it and ahead of the
  SIGKILL's system call meets the kill, and no signal mask is put over the
  two. Two cases of `scripts/test-hardware-lane.py` hold the two sides of
  the look: a signal behind the marker's write closes the case and leaves no
  marker, and a signal behind the look meets the kill and leaves the marker
  standing. Reason: the poll that finds a role's kill point due looked at the
  signal ahead of its kill check, and the marker's write, which can wait on
  the custody directory's file system, lay between that look and the SIGKILL,
  so a signal on record there was unread and its case was killed with a
  marker that refuses the host. Every form of the kill has a last look. A
  mask moves it from the flag's read to the mask's system call and holds a
  later signal in the kernel while the case is killed, so the sender's signal
  still stood ahead of the kill, and no receipt, marker or exit status
  differs from the unmasked lane. What stays between the read and the system
  call holds no call that waits. A mask would hold on the main thread alone,
  so it would bring a rule for the relay thread of a case with a channel and
  a dependence on what the interpreter does with handlers that are due, for
  no outcome that differs.
- 2026-12-07 02:05. The volume record's successor rule refuses a write that gives an entry an
  instance which another attach or ended entry of the successor binds
  (`VolumeRecord::events_follow`, `VolumeRecord::binds_alone` in
  `crates/kestrike/src/failover/records.rs`). It asks this of the three
  moves that let an instance onto an entry: a host's live attach that takes
  its first instance as it stays an attach (BIND-AT-ATTACH), the same in the
  write that ends it (END-BINDS), and a new event that arrives bound. The rule
  judges the move and reads the successor: an entry whose instance stays is
  not judged again, so a stored record that already holds two entries on one
  instance keeps every successor that gives that instance to no further entry,
  the gone mark of one of the two among them; a gone entry's instance is free,
  so its host's next attach may bind it (ATTACH-AFTER-GONE); two entries that
  take one instance in one write refuse each other; and an entry may take an
  instance in the write that marks its holder gone. The two writers that give
  an entry an instance leave that question to the rule on a write that
  commits: `standby_successor` asks `bindings_hold` of the record it read with
  each live attach bound, ahead of the entry it pushes, and leaves that
  entry's instance to the rule, and `ended_bound` asks nothing of the
  instance. `Reconciler::record_standby` and `Reconciler::end_attach_bound`
  run their own walk behind the rule's refusal alone and return `Conflict`
  where it finds the shared instance (`binding_refusal`), so each keeps the
  refusal it had. `end_binds` keeps its clause for the plan and the step's
  survey, which refuse ahead of the step's reads. The binding-end model
  `quint/endbind.qnt` states the clause in `follows`, holds the invariants
  `OneEntryBindsAnInstance` and `WitnessHolds` in `safety`, and loses the
  reach case of a gone mark that refuses over a moved entry, which no state of
  the model reaches under the clause. Reason: instance bindings are unique
  across the attach and ended entries of a record by design, since the detach
  of an ended entry's instance would otherwise detach the attachment another
  entry admits, and an ended entry whose instance a live attach shares takes
  no detach witness and no gone mark while that attach lives. Each production
  writer refused such a successor itself, and the rule that judges every
  writer at `Client::replace` asked nothing of the instance a move gives, so
  the property rested on each writer's own check. Judging the state instead of
  the move would refuse every later write of a record that already holds a
  shared instance, the write that cures it included. The clause stands behind
  the test that the instance stays, so a retained entry that keeps its
  instance runs none of it, and a write that gives an entry an instance pays
  one pass over at most `MAX_EVENTS` entries for each entry it binds. The
  writer's refusal and the rule's both stand ahead of the one store request
  with nothing between them, so a write that commits needs that pass once,
  from the rule that judges every writer, and the writer's own walk is kept
  for the refused write, where it names the refusal: a refusal of the rule
  reaches the zone loop as an alarm and a `Conflict` as a wait. The rule
  judges the number, the kind and the binding of each new event in one pass,
  where it took two for the numbers and the kinds, so that a write that gives
  no entry an instance costs no more instructions than it did before the
  clause.
- 2026-12-07 02:24. A tick of the fleet's model (`degraded::Tick` under
  `crates/kestrike/src/net/takeover_history_tests/fleet/`) holds the `End`s
  its plan refused in a field of its own, `refused`, and its `Debug` form names
  that field only where the tick holds one. A report's closing line hashes the
  report's `Debug` form (`Report::lines`), so under the derived form the field
  moves the line of every run that logs a tick: on root 1 the catalog's digests
  of `plane-outage`, `store-outage`, `store-latency`, `enroll-outage` and
  `cycles` move, and the ten pinned digests, whose runs log no tick, stand.
  Under the hand-written form each of the catalog's root 1 digests and each
  pinned digest reads as on the tree without the field, so the identity tag
  (`IDENTITY_TAG`) stays. Reason: `Config::identity` takes a new tag for a
  change that moves a line of a run with no plant armed, and a recording made
  ahead of such a change is refused as stale. No run of the catalog or of the
  pins on root 1 logs a refused `End`, since every entry the fleet seeds binds
  its member's instance, so a tick with none holds no fact its form without
  the field lacked; two ticks that differ in the field still print two forms,
  and a run that does log a refused `End` prints it under its own name. A
  recording made ahead of this change whose run logs a refused `End` holds
  that `End` among its tick's steps, so under the unchanged tag it reads a
  digest mismatch on this tree and is recorded again.
- 2026-12-07 03:00. `regression_gap` of `scripts/verify-receipts.py` reads four more shapes of a
  `cfg` condition as rustc 1.99.0 does. The raw identifier `r#cfg` names the
  attribute as the word does, on an item, at a scope's head and on an
  `include!` call. A raw string that more than 255 `#` delimit is no value of
  a predicate, so the predicate does not parse and the ID is refused, as rustc
  refuses the file for a fault of its lexer. A test inside a block that is no
  module, as a macro call's, stands under the `cfg` attributes ahead of each
  group of braces, parentheses or square brackets around it, beside its own.
  So does a `mod` item on the way inside a group of parentheses or square
  brackets, which the walk follows, and an `include!` call inside a group
  under `cfg(any())` or `cfg(false)` is read in no build, as one with such an
  attribute above it, in `regression_gap` and in the lists of
  `scripts/subject-lists.py` alike, which read the call through the same
  `included`; no row of a list moves, and the header of that script states the
  rule. A comma that ends the list of such a `cfg`, as in `cfg(any(),)`,
  leaves it the predicate that no build meets, on an item, at a scope's head,
  on an `include!` call and ahead of a group. A `cfg` that a `cfg_attr`
  yields, itself or through a `cfg_attr` of its list, is the condition that
  the predicate `P` of the `cfg_attr` fails or the predicate `Q` of the `cfg`
  holds; the walk writes it `not(all(P, not(Q)))` and weighs it with the
  others, and a `Q` that is no one predicate refuses the ID by the walk's own
  reader, also where rustc reads it in no build that compiles. A `cfg_attr`
  with no comma behind its predicate, and one whose predicate fails the reader
  ahead of a list that yields no `cfg`, refuses the ID the same way: rustc
  reads a predicate, a comma and then the list, and it evaluates the predicate
  whatever the list holds. The walk follows a `cfg_attr` of a list through 32
  of them and reads the next as the empty text, a bound of its own where rustc
  reads thousands and the walk's recursion would end the program. The walk
  keeps its refusal of a predicate that fails its reader behind a false `cfg`,
  which is stricter than the compiler. This entry amends
  `docs/decisions/2026-12-06-0805-a-regression-test-counts-where-some-test-build-meets-every-condition-on-a-way-to-it.md`
  in its sentence on what the walk credits still: the words of a `cfg` inside
  a `cfg_attr` are weighed now, on an item, at a scope's head and ahead of a
  block. It credits still a feature that no manifest declares, an option that
  only another target's build sets, a `cfg` other than `cfg(any())` and
  `cfg(false)` on an `include!` call or ahead of a block around one, a macro
  that drops a test (and it refuses a test under a `cfg` attribute that a
  macro call takes among its tokens and drops, since it expands no macro), an
  attribute on a line that the walk takes for no attribute line, as one with a
  blank between its `#` and its bracket, a `#[test]` fn inside a fn body,
  which rustc lists in no build, and an attribute of a `cfg_attr` list that
  rustc refuses and that is no `cfg` and no `cfg_attr`, as an empty one
  between two commas. Reason: each of the four is a place where the walk
  credited a test that no build lists, on a source that rustc compiles or
  refuses, and none stands in the tree, so no verdict moves. A `cfg_attr` is
  weighed and not refused because the condition it yields is one predicate
  over the same options, which the one parser reads; the composed text takes
  `P` and `Q` as one predicate each, so no second parser enters. The refusal
  behind a false `cfg` stays because it can refuse an ID that a build lists
  and can credit none that no build lists; a test that some build compiles and
  the walk refuses for it is the case that narrows it to what rustc's lexer
  refuses.
- 2026-12-07 03:30. `scripts/hardware-lane.py` takes a case's leader for dead where the kernel
  reports that it dumps the leader's core: `CoreDumping: 1` in
  `/proc/<pid>/status`, with the signal in field 52 of `/proc/<pid>/stat`.
  Where a deadline, a lane signal or a role's kill point finds the leader so,
  the lane stops the group, which the kernel drops for the leader it dumps,
  waits the case's grace for the kernel and records the signal as the case's
  exit, and a dump that outlasts the grace leaves the group held with its
  marker. The lane does not start its cases under a core limit of one byte,
  the soft limit at which the kernel starts no dump helper. Behind an
  acknowledged containment the lane waits for the members of a killed group to
  end before the group's marker goes. A member is a process with any task that
  is neither a zombie nor dead, since the main thread of a killed process ends
  ahead of its other tasks. The kill has `KILL_SECONDS`, the 20 s of
  `stop_group`'s two waits for the leader, and the members' wait gets what the
  leader's reap left of them. A member alive at its end leaves the group with
  its marker and with no second stop proof, and the case's record names the
  members and the SIGKILL. A case the lane stopped records the wait status of
  its reaped leader as `reaped`. Reason: the core of a crashed case is the
  operator's evidence of a fault in the device path, the lane does not own the
  hard limit that a soft limit of one byte needs, and the limit would leave
  the kernel's teardown of the address space, in which a dead leader is
  unreaped as well; the read gives a death by a signal one record whatever the
  host's dump helper takes. The wait for a killed group's members draws on the
  two waits of the kill and adds no window of its own because the hardware
  job's kill-after is pinned to the grace, the stop window, the controller
  window and those two waits, and a supervisor that the job's `timeout` kills
  inside a longer path leaves the group's custody unknown where the lane would
  have written it; no stop proof follows the wait because a killed process
  takes no SIGSTOP, so the proof could only run to its limit; the wait is not
  the case's grace because a case that closes on SIGTERM has spent its grace
  when the kill comes.
- 2026-12-07 04:41. `check_manifest` of `scripts/hardware-lane.py` refuses a profile that
  declares `kill` on more than one role and names the roles in its refusal.
  The kill marker keeps its name, `killed-<episode>.json`. With the rule that
  keeps the kill profile in the manifest's last place, a manifest the check
  admits holds one kill role at most, so one role writes, and one role can
  remove, the kill marker of an episode. A case of
  `scripts/test-hardware-lane.py` gives a second role of the committed kill
  profile the same `kill` and reads the refusal from `run` and from `sweep`,
  which stops ahead of its custody directory. Reason: `Lane.kill` names the
  marker by the episode alone, and a sweep gives every role the same episode
  and the same custody directory. Two kill roles of one profile would write
  one file, and each removes it where its own kill is withheld: where the
  group ended ahead of the SIGKILL, and where a lane signal stands once the
  marker is written. A kill withheld in one role would then take the marker
  that guards the host the other role killed, and the next sweep would find
  no marker and run on that host. The other cure names the marker by role,
  `killed-<episode>-<role>.json`, so that each role removes its own. It
  would let a profile kill two owners in one episode, which no profile
  declares. It costs more than the rule: an operator looks for a new name
  and clears one marker for each killed role, and a role's name, which the
  check holds to no pattern today, becomes part of a file name and needs
  one, with a separator that no episode can hold. The refusal changes
  nothing that runs: the committed manifest kills one role and passes. The
  refusal is wider than the hazard, since two kill roles on two hosts have
  two custody directories and the check cannot see which roles share a host.
  A profile that needs two kills lifts this rule in the change that names
  the marker by role.
- 2026-12-07 08:22. A case of `scripts/test-fis-controller.py` that calls the controller's
  `episode()` on a module it loaded makes the call under
  `runner_keeps_its_signals`, the means by which `in_this_process` gives the
  runner its signals back: the module's `signal` is a `SignalsNoted`, the
  runner's `SIGTERM` and `SIGINT` handlers and its signal mask stand behind
  the call as ahead of it, and a signal the controller took is raised again
  for the runner. `setUp` registers no cleanup for the handlers or the mask.
  A case that sends the process a signal inside such a call holds a handler
  of its own for it and unblocks it, since the signal reaches the runner
  behind the call. One case finds every case of the class that holds such a
  call by the call itself, runs each under handlers of its own with both
  signals blocked, and reads both behind it, so a call to come outside the
  means reads red. Reason: `episode()` ends with both signals at their
  default action and unblocked, and nine calls in six cases left the runner
  so, with `SIGINT` at the default action from the first of them on, where a
  `SIGINT` ends the runner with no `KeyboardInterrupt` and no cleanup.
  Cleanups in `setUp` would give the handlers and the mask back behind each
  of the class's cases, of which six hold such a call; they would not pass on
  a signal the controller took inside one, and they would give the state back
  behind a call to come that is made outside the means, so that the case
  which reads the state would read nothing of it.
- 2026-12-07 08:27. `NEVER` of `scripts/verify-receipts.py` reads the raw identifier `r#any` as
  the word: `cfg(r#any())`, with the comma that may end its list or without,
  is the predicate that no build meets, on an item, at a scope's head, on an
  `include!` call and ahead of a group around one, in `regression_gap` and in
  the lists of `scripts/subject-lists.py` alike, which read an item through
  the same pattern; no row of a list moves. `r#false` stays out of the
  pattern: it names an option, which a build sets with `--cfg r#false`, so
  the walk weighs it with the other options and credits a test under
  `cfg(r#false)`. Inside a predicate that `cfg_formula` parses, `r#all`,
  `r#any` and `r#not` ahead of a parenthesis are the combinators, as rustc
  reads them, so the walk weighs `cfg(r#any())` on an item, on a test and
  ahead of a group as it weighs `cfg(any())` there, and credits a test under
  `cfg(not(r#any()))`; with no parenthesis behind it such a raw identifier
  names an option. This entry adds to
  `docs/decisions/2026-12-07-0300-the-walk-reads-a-raw-cfg-a-cfg-that-a-cfg-attr-yields-and-a-cfg-ahead-of-a-block-around-a-test.md`
  behind its sentence on the comma that ends the list of such a `cfg`, and
  that file stays as it landed: where it names `cfg(any())` and `cfg(false)`
  as the two that the walk reads on an `include!` call or ahead of a block
  around one, `cfg(r#any())` is the first of them in its other spelling.
  Reason: rustc 1.99.0 reads `r#any()` in a `cfg` as `any()` and lists no
  test under it, and it reads `r#false` as the name of an option. The walk
  read the word `any` alone, so it followed an `include!` call under the raw
  spelling, and one in a group behind it, and credited a test of a module
  that came in through the call, which no build lists. On a `mod` item, on a
  test and at a scope's head the spelling went to `cfg_formula` and refused
  the ID, which credited nothing but refused a test that a build lists: the
  one under `cfg(not(r#any()))`, which rustc 1.99.0 lists. The test of a
  `mod` item beside a second item of its name under `cfg(r#any())` was
  credited, as rustc lists it, and stays credited. There the change gives
  what `cfg(any())` gives: a test under a predicate that a build meets is
  credited, and one that no build lists gets the walk's other refusal, that
  the file declares no such test or that no build meets its conditions. No
  tracked Rust file holds `r#all`, `r#any` or `r#not`, so no
  verdict of the tree moves. The sentence stands in a file of its own because
  a landed entry file stays as it landed.
- 2026-12-07 11:12. A case that asserts a stated bound on a deterministic count of the code's
  own work on a made input, with the counter in the test file and none in the
  code under test, no clock read and no figure printed or written but the
  message of a failed assertion, is a test of that code's cost and stays
  beside the function's other cases. It is no microbenchmark. The entry of
  2026-12-03 21:30 says "A microbenchmark stays outside in every form", and
  `AGENTS.md` ("What gets committed") names a microbenchmark as one that
  "times or counts one step or one path in isolation": both name a measure
  that yields a figure for a reader, which is a bench target, a timing, or a
  count that a run prints or writes, and such a measure stays outside in
  every form, as that entry says. A case of this entry meets five conditions.
  The count is of the code's own work on a made input and is equal at every
  run. The case states the bound it asserts, and it passes or fails. It reads
  no clock, and it prints or writes no figure but the message of an assertion
  that fails. The counter stands in the test file, and the code under test
  holds none. The case runs in the ordinary suite beside the function's other
  cases. The two cases of `scripts/test-verify-receipts.py` that bound the
  readings of `gated_groups` are of this form, and `AGENTS.md` states the
  five conditions in one sentence behind its microbenchmark sentence. The
  campaign's lead chose so on 7 December, on two reviews of pull request 3107
  that read that sentence on the two cases, as a reading of the owner's words
  behind the entry of 3 December, which were on benchmarks, profiling output
  and research artifacts. Reason: a change of a tool's cost that leaves its
  answers equal has the count as its one failing case. `gated_groups` gives
  equal answers before and after the change for issue 3100, so with the
  counts out that change has no test. By the lead's ruling the owner asks
  that a change to production code guarantee no performance regression, and a
  bound in the ordinary suite is that guarantee for the function. `main`
  holds a case of the same form since 4 December, landed behind the entry of
  3 December: `test_a_line_that_holds_many_names_costs_the_judge_its_length`
  of `scripts/test-select-tests.py`, a counter around `named_on` under an
  `assertLessEqual` on a linear bound.
- 2026-12-07 12:15. A stop proof of `scripts/hardware-lane.py` judges the members of a case's
  group that can still run: `group_running` leaves out a member whose
  `/proc/<pid>/status` reads `CoreDumping: 1` once each of its tasks reads
  stopped, ended, sleeping (`S`) or idle (`I`), and it reads the dump ahead
  of the tasks. A dumping member with a task in any other state counts as
  running. A member left out does not hold back the controller's question in
  `contain_or_hold`, and an acknowledgement kills the group, which ends the
  dump. A group that `hold` leaves with a member the kernel still dumps is
  reported as `unknown` custody, and its custody line names the dump and says
  that the member keeps its memory until the dump ends; the `stopped` line
  names the member as well. This corrects the entry
  `docs/decisions/2026-12-07-0330-the-hardware-lane-reads-a-leader-the-kernel-still-dumps-and-sets-no-core-limit.md`,
  by which a dump that outlasts the grace left the group held. Reason: the
  kernel drops a SIGSTOP for a process it dumps, so a proof that waited for
  the member to read as stopped ran its whole 10 s and failed, twice where
  `hold` repeated it, and the record said that a member ran on behind a
  SIGSTOP where none could run. The flag alone does not leave a member out
  because the kernel reports the dump from the moment the dumping thread
  takes it and only then kills the member's other threads and waits for each
  to park, so a thread inside a kernel operation, a device's among them, can
  still work while the flag reads 1, and a proof that passed there would have
  the controller reset or detach a device under that operation. On Linux 6.18
  a live dump reads the dumping thread as `D` while it waits for the others
  to park, as `R` while it writes the core and as `S` while it waits on the
  core's reader, and each parked thread as `I`, so the proof passes at the
  first poll that finds the writer waiting. A kernel that reads a parked
  thread as `D` keeps a member of several threads in the proof for the whole
  dump, and the proof then fails at its limit as it did, with the dump named
  in the custody line: the lane tells a parked thread from a working one by
  the state `/proc` documents and not by the kernel's task flags, whose
  values are no interface. The custody word is not `held` because the member
  gives its memory back when the dump ends, whatever the lane does. The
  controller is asked beside a dumping member because that memory goes with
  or without an answer, so the sooner the devices are contained the better,
  and a path with no acknowledgement ends in the same hold with the dump
  named.
- 2026-12-07 12:19. `scripts/model-links.py check` takes an enrolled model as `tla/<file>` or as
  `quint/<file>.qnt` and holds a Quint model's rows as it holds a TLA+
  model's: the action set is the names its `step` chooses among, read by the
  check's own reader, and it must equal the actions that the committed traces
  take which a replay case of `quint/check.py` declares for the model, once
  that runner's `verify_fixtures` held those traces to the model's current
  digest. The Quint runner is loaded only where the registry enrolls a Quint
  model, and the registry of the tree is left as it stands, with its three
  TLA+ models: the entry of 2026-12-06 16:37
  (`docs/decisions/2026-12-06-1637-the-binding-end-is-enrolled-as-a-quint-model-of-its-own-beside-the-standbys-model.md`)
  gave the check's refusal of a model outside `tla/` as the reason
  `quint/endbind.qnt` has no row, a reason that no longer holds, and the rows
  themselves are an enrollment of their own. Reason: a row is worth
  its digest only where the check can tell that the row's action is one the
  model takes and its replay reaches, and for a Quint model the committed
  traces are what the replay test runs against the code, so they are the
  counterpart of the coverage the TLC runner declares. The runner's
  `model_actions` is not the reader: run over the Quint models it reads one
  form of `step` and takes the words of a comment inside `step` as actions,
  where the check's reader removes comments and refuses a choice that is no
  one named action. An enrolled row makes each change of its cited item a
  contract change with a digest to record, a cost that falls on every open
  change of that item, so this change widens the tool and enrolls nothing.
- 2026-12-07 12:35. `scripts/hardware-lane.py` states the seconds a close can take behind a
  case's grace in a lane that runs with a controller once, as
  `CLOSE_SECONDS`: the stop proof (10 s), the controller's window (30 s) and
  the kill of an acknowledged containment (20 s), 60 s. `role_seconds`
  charges that figure, and the pin of the hardware job's kill-after in
  `scripts/test-rust-lane.py` reads it. `role_seconds` charged 50 s (the stop
  proof twice and the controller's window), so a sweep now counts 10 s more a
  case against its budget. `close_seconds` of `scripts/fis-controller.py`
  keeps its charge, the stop proof and the controller's window, 40 s, and
  with it every FIS bound and `FIS_LEAST_BUDGET_SECONDS` of
  `scripts/rust-lane.sh` stand as they were. No workflow line moves. Reason:
  a supervisor that a bound's holder kills inside its close leaves the case
  group's custody unknown where the lane would have written it, so a bound is
  at least what its lane's path can take. The cure of the sweep's bound is in
  the bound and not in the path because no cut of the path reaches 50 s
  without taking away the kill's two waits for the leader or the stop proof
  that `hold` repeats, and each of those stands on a recorded reason. The FIS
  bound stays because the FIS controller starts its lane with no
  `--controller` and the lane's `run` takes a controller from no other place,
  so `Lane.contain` answers `no controller` at once, the close of that lane
  is the stop proof and the proof `hold` repeats, 20 s, and the 40 s cover
  it. Charging that lane the 60 s would put the FIS cleanup bound under a
  60 s effect timeout and 60 s AWS calls at the step's kill-after of 900 s to
  the second and refuse a contract with an effect timeout of 61 to 64 s, for
  a path no FIS lane can take. One name holds the sum so that a later wait in
  the path moves the sweep's bound and the job's pin together. A case of the
  lane's self-test holds each end of a close against the bound of the lane
  that can take it, and a case of the FIS controller's self-test holds the
  command the controller starts to no `--controller`, so a change that names
  that lane a controller fails there and moves the charge.
- 2026-12-07 15:00. `module_declarations` of `scripts/verify-receipts.py`, the resolver under
  `declares_test` and `control_text`, reads a `mod` item's `cfg` that no
  build meets through `UNBUILT`, the pattern of the shared walk, and its own
  pattern `NEVER_COMPILED` is gone. So `admit` follows no `mod` item under
  `cfg(r#any())`, under `cfg(false)`, under the raw attribute name `r#cfg`
  or under such a predicate with the comma that may end its list, as it
  followed none under `cfg(any())`: a catalog test that the inventory
  derives and that stands only behind such an item is a `nonexistent-test`,
  and a control whose module has a second item beside such an item takes its
  text from the item that a build compiles. `module_texts` reads the head of
  each scope through `unbuilt_scope` of the walk: a file or an inline block
  that opens with `#![cfg(any())]` or `#![cfg(false)]`, in the same
  spellings, alone or among its other inner attributes, is the scope of no
  module, so a catalog test in it or in a module below it is a
  `nonexistent-test` too. The resolver reads each file without a byte-order
  mark at its first character, as rustc and the walk read it, so such an
  attribute behind the mark opens its file and a test behind the mark is
  one. `direct_items` takes no fn under such a `cfg`, which stands above the
  fn with blank and its other attributes alone between them, and
  `crate_roots` splices no `include!` call of a crate root under one, each
  through `under_unbuilt`, which the walk's `included` reads too: a catalog
  test on such a fn or in a module that only such a file declares is a
  `nonexistent-test`, and a control takes its text from the fn that a build
  compiles beside such a fn of its name. The same holds inside a group, a
  macro call's braces, parentheses or square brackets, that stands under
  such a `cfg`: the resolver takes no fn, no `mod` item and no `include!`
  call of a crate root in it, through `unbuilt_group`, which reads the
  groups as the walk's `block_conditions` gives them. `cfg(not(r#any()))`
  stays followed on an item and at a scope's head, and so does
  `cfg(r#false)`, which names an option. The resolver weighs no other
  predicate: it follows an item under `cfg(all(any(), unix))` and under a
  `cfg` that a `cfg_attr` yields as it did, and the workspace lane's listing
  judges such a test.
  Reason: rustc 1.99.0 lists no test under any of the four spellings, on an
  item or at a scope's head. The resolver read `cfg(any())` alone on a `mod`
  item, through a pattern of its own, and none on a fn, above an `include!`
  call or ahead of a group around one of them, and no inner attribute, so
  `admit` accepted a catalog test that no build holds, and it refused the
  control of a module for the file that an item under such a spelling names
  beside the built one, and the control of a fn for the fn under such a
  `cfg` beside the built one. The raw identifier added to that second
  pattern would have left two places that state the predicate, and the
  change that taught the walk's pattern the raw identifier had left the
  second one as it was. No tracked Rust file holds a `mod` item under one of
  the four spellings, a fn or a crate root's `include!` call under such a
  `cfg` in any spelling, a group under one around a fn, a `mod` item or such
  a call, or opens with such an inner attribute or with a byte-order mark,
  so no verdict of the tree moves.
- 2026-12-07 15:08. `verification/models/links.json` enrolls `quint/endbind.qnt`,
  `quint/creation.qnt` and `quint/detect.qnt` for action rows, one row for
  each choice of the model's `step`: the enrollment that the entry of
  2026-12-07 12:19
  (`docs/decisions/2026-12-07-1219-the-model-links-check-takes-a-quint-model-and-the-registry-stays-as-it-stands.md`)
  left as a change of its own. A row anchors a choice at the Rust items whose
  bodies hold a clause of the action, and its note names an entry point that
  only hands on to such an item. An item that a cited item calls is cited too
  where its own body holds such a clause: it names the entry the action reads,
  as `VolumeRecord::latest` and `VolumeRecord::live` do, or the kinds that a
  condition of the model tests, as `EventKind::listed` does, or it builds what
  a write of the action commits, as `VolumeRecord::push` does, or it sets the
  condition that write carries, as `exact_one` and `Client::create` of the
  store client do. A called item whose clauses the model does not hold stands
  in the note as outside the model, and so does a value the model takes as
  evidence, as the floors of `ArbiterBounds::validate` are. The rows of
  `quint/detect.qnt` cite the cores that the model's replay runs, `Peer` and
  the arbiter's `nominate`; the watch that calls them holds the reading and
  the votes, which the model keeps as evidence, and its items stand in the
  notes. A choice that the store, the network or a caller takes is an
  abstraction, save where the code has an item that records its outcome, as
  `Client::submit` does for a write with no reply. The row of `request` in
  `quint/endbind.qnt` cites `end_binds` beside `end_unbound`, `bound` and
  `binding_refusal`: `end_binds` states the condition of the binding write and
  is no longer on the end step's path, where the other three hold its clauses.
  `quint/route.qnt`, `quint/keyops.qnt`, `quint/tenure.qnt`,
  `quint/binder.qnt`, `quint/standbys.qnt` and `quint/loss.qnt` stay outside
  the registry, since the check refuses each for the form of its `step` or for
  a set of choices that differs from the actions its committed traces take.
  The made registries of `scripts/test-model-links.py` take the names of their
  rows from the rows the tree's registry holds for `quint/endbind.qnt`.
  Reason: each of the three models passes the check with rows alone, its
  `step` read whole and equal to the actions its committed traces take, and a
  row makes a change of a cited item a reported change with a digest to
  record, so a reader re-reads the action when the code it stands for moves.
  An entry point that only delegates holds no clause to re-read, and its
  anchor would add a digest to record for no reading. The digest of an item
  ends at its own closing brace, so a clause that a called item holds is
  reported changed only under an anchor of its own. The replay of
  `quint/detect.qnt` runs no item of the watch, so a row of that model has no
  checked pairing with the watch to record, and a digest of `Watch::sync`
  would report each change of its roster, placement and targets as a change of
  `retrack`. The made registry named the five choices of `quint/endbind.qnt`
  by hand, so a sixth choice that came with its row passed the check and
  failed the self-test at a later, unrelated change; the check holds the
  tree's rows to the model's `step`, which makes them the one source of the
  names.
- 2026-12-07 15:27. `regression_gap` of `scripts/verify-receipts.py` reads five more shapes as
  rustc 1.99.0 does. An attribute of an item or of an `include!` call is read
  by its tokens, wherever its lines break: with blank or a line's end behind
  its `#`, on the line of the item before, behind a form feed, and above an
  attribute whose brackets nest to any depth, a `cfg` is a condition of the
  item, `cfg(any())` and `cfg(false)` take it out of every build, a `path`
  value names the file of a `mod` item, and `test` makes a fn a test, in
  `regression_gap` and in the lists of `scripts/subject-lists.py` alike,
  which read an item through the same `direct_matches` and `path_values`; no
  row of a list moves, and the header of that script states the rule. An
  inner attribute at a scope's head is read behind another whose brackets
  nest to any depth. A `cfg` on an `include!` call, or ahead of a group
  around one, is a condition of each `mod` item of the included file and of
  the files it includes in turn, weighed with the rest of the way; a call
  under `cfg(any())` or `cfg(false)` is followed in no build, as before. A
  `#[test]` fn inside the body of a fn, or inside the block that a `const` or
  a `static` item is set to, is local to that block and no test of the
  scope; a test inside the block of a macro call or a `macro_rules!` arm
  stays one. A brace between the angle brackets of an item's header, as in
  `-> Wrap<{ 1 }>`, is a const argument and no body, and the brace of a fn
  is a body only behind the parameter list of its header, so the word `fn`
  and a name with a brace next, which only a macro takes, open none. The
  attribute `test` counts under its raw identifier `r#test`
  and with blank beside the word. Blank between two tokens of an attribute,
  and of the header of a fn, a `const` or a `static` whose body is looked
  for, is what rustc's lexer reads as blank, the marks of direction U+200E
  and U+200F with it. A predicate of an `include!` call that fails its
  reader refuses an ID beside a `mod` item of the call's file under
  `cfg(any())` or `cfg(false)` as beside one that a build meets. The
  catalog's resolver reads the same run: `under_unbuilt`, which
  `module_declarations`, `direct_items` and `crate_roots` ask of a `mod`
  item, a fn and an `include!` call of a crate root, reads the attributes by
  their tokens through `attributes_above`, in place of the pattern `UNBUILT`
  and the reader `unbuilt_gates`, which are gone; the entry
  `docs/decisions/2026-12-07-1500-the-catalog-s-resolver-reads-a-cfg-that-no-build-meets-through-the-walk-s-pattern.md`
  names them, and that file stays as it landed. So the resolver and the walk
  hold the same tests under a `cfg` attribute that no build meets where its
  lines break otherwise than rustfmt writes them. The resolver reads the
  other two attributes by line patterns of its own, as before: a `path`
  value through `PATH_ATTRIBUTE`, among the attribute lines that
  `ATTRIBUTES` takes above a `mod` item in `module_declarations`, and the
  attribute `test` as the line `#[test]` alone, among the attribute lines
  that `FN_PREFIX` takes above a fn in `direct_tests`. So beside
  `# [path = "other.rs"]`, or a `path` value on the line of the item before,
  the resolver follows the module's default place where rustc and the walk
  follow the named file: it holds a test of the default place, which the
  walk holds not, and none of the named file, which the walk holds. And
  under `# [test]`, `#[r#test]`, `#[ test ]`, `#[test] #[ignore]` on one
  line and `#[test]` on the line of the item before, the walk holds the
  test, which rustc lists, and the resolver holds none. A fn inside the
  body of a fn, or inside the block that a `const` or a `static` is set to,
  is a fn of the scope to the resolver's `direct_items`, which leaves out
  the fns of inline `mod` blocks alone: the resolver holds a test there
  that the walk refuses and rustc lists not. Issue 3124 holds these
  readings of the resolver. This entry
  amends
  `docs/decisions/2026-12-07-0300-the-walk-reads-a-raw-cfg-a-cfg-that-a-cfg-attr-yields-and-a-cfg-ahead-of-a-block-around-a-test.md`
  in its sentence on what the walk credits still, and that file stays as it
  landed: a `cfg` other than `cfg(any())` and `cfg(false)` on an `include!`
  call or ahead of a block around one, an attribute on a line that the walk
  took for no attribute line, and a `#[test]` fn inside a fn body leave that
  list. The rest of that list stands, and the walk credits still a test
  under a condition that a macro reads by its own grammar, as the `else`
  branch of a `cfg_if!`, a test in a file that rustc refuses for a fault
  elsewhere in it, and a test in each block that is no module and that the
  walk takes for no body. The rule is this: the walk takes as local the
  body of a fn, which is the first brace behind its parameter list outside
  parentheses and square brackets, with a const argument passed over, and
  the block next to the `=` of a `const` or a `static`; a test in any other
  block that is no module is credited, also where rustc lists none.
  Examples are the block of `const HELD: () = unsafe {`, a block in
  parentheses that a `const` is set to, a closure's block in the call that
  a `static` is set to, as `LazyLock::new(|| {`, the block of an enum's
  discriminant, of an array length in a struct and of a const argument of a
  header, as behind `fn outer() -> A<{`, and the body of a fn behind a
  braced type macro in its return type, whose braces the walk takes for the
  body; issue 3124 holds them. It refuses still a test under a `cfg`
  attribute that a macro call takes among its tokens and drops, a test
  behind a `cfg_attr` whose `cfg` holds no one predicate, also in a build
  that never evaluates it, and a test in the braces of a macro call's input
  that reads as the body of an item, behind the tokens of a whole fn item,
  parameter list included, behind `r#fn` with such tokens, whose word the
  walk reads as `fn`, or behind `const HELD: u8 = {`, where the macro gives
  the items of those braces and rustc lists the test.
  A mark of direction between the words of the header of a `#[test]` fn or
  a `mod` item, as in `mod<U+200E>m {`, is read as before, by the pattern
  that six readers share: the walk reads no item there, so it refuses such
  a test and reads a test inside such a block as one of the scope around.
  Reason: in each of the first four the walk credited a test that no
  build lists, on a source that rustc compiles, and under `r#test` it refused
  one that every test build lists; none stands in the tree, and over every
  tracked Rust file the walk gives each test ID it can name the answer it gave
  before, so no verdict moves. The attributes are read by one run from the
  item's signature back and not by a wider pattern of an attribute line,
  because six readers share that pattern and the run changes none of them.
  The conditions of an `include!` call ride in the state of the walk in the
  included file, so `cfg_met` weighs them with the one parser and no second
  reader of a call enters. A fn body is found from the item's header and a
  macro call's block is left alone, because a macro that wraps a test, as
  `proptest!` does, gives cargo a test of that name, and the walk expands no
  macro. The `else` branch of a `cfg_if!` stays credited for the same reason:
  what `else` means there is the macro's grammar, and a macro that keeps both
  branches would lose its test to a rule that negates the first.
- 2026-12-07 19:06. The rule of
  `docs/decisions/2026-12-07-1508-the-links-registry-enrolls-three-quint-models-with-one-row-a-step-choice.md`
  for an item that a cited item calls now has a bound and a record of both
  outcomes, and the rows of `quint/endbind.qnt`, `quint/creation.qnt` and
  `quint/detect.qnt` in `verification/models/links.json` were read against it
  whole. A called item is a function or method of the workspace that the body of
  a cited item calls, a constant it compares against, or a trait impl it relies
  on for a value. Each one is cited on the row whose action states the clause
  its body holds, under a digest, or is named in that row's note with the reason
  its body holds none. Where two rows of one model state the clause, one row
  cites the item and the other's note names that row, as `request` of
  `quint/endbind.qnt` does for the successor rule on `bind`'s row. The reading
  goes one call deep from a cited item, and deeper only through an item that
  only hands on: `Client::read` and `read_one` to `fetch`, and `Client::replace`
  to `replace_one`. `VolumeRecord::succeeds`, which `bind` cites by a call
  inside it, is read as a cited item. The reading adds these anchors. On `bind`:
  `VolumeRecord::event`, which finds the prior entry that the `kept` clause
  compares, beside `latest` and `live`, and `first_change`, which turns the
  first broken rule into the refusal. On both `request` rows: `Client::submit`,
  whose committed and refused arms are the reply of a request's write. On
  `request` of `quint/endbind.qnt`: `Version::next`, the model's `ver + 1`. On
  `request` of `quint/creation.qnt`: `Version::FIRST` and `Version::next`, the
  model's `ver: 1` and `expect + 1`; `fetch`, which tells an absent record; and
  the definition of `CoveragePage` from its derive line, whose derived `Default`
  is the page a create writes. A constant has no body for a digest, so its
  anchor is a quote of its definition with no digest, and a change of its value
  removes the quote. A derived impl has no body either, so its anchor is the
  type's definition from the derive line, and a hand-written impl in the
  derive's place removes the quote. These are left,
  each named in its row's note: the store client's admission, namespace,
  watermark, count and codec steps, since no model holds a watermark, a count or
  bytes; the items that read a recorded pair, a listing, a layout, a compacted
  history or a record of the old format, which no model's record holds; `KINDS`
  and `live_attaches` under `bind`, which adds and drops no entry; `exact_one`
  under `bind`, which proposes its write at the version the record holds;
  `VolumeRecord::event` under `request` of `quint/endbind.qnt`, where `end`
  reads it in debug assertions alone; `QUORUM_MIN` and `tests::plant`, the
  switch of a planted defect that a test build reads, under `quint/detect.qnt`;
  `Ancestry::as_slice` and `Layout::check_floor`, which serve a refusal that a
  creation step makes ahead of any request, as `begin`'s row of
  `quint/creation.qnt` says; and the successor rule under `request` of
  `quint/creation.qnt`, which is `replace_one`, `VolumeRecord::succeeds` and the
  clauses of `events_follow` on a new entry. That model's attach write lands on
  its version alone, so the rule is a refusal the model does not hold, as the
  client's admission check is, and that the rule admits the event `push` builds
  is the word of the replay. `Store::write` is left as well: it is a trait
  method with no body, and what each store class does behind it is the models'
  `lands` and `committed`, which the entry of 15:08 keeps as the store's choice.
  A derived `PartialEq`, `Clone` or `PartialOrd` of a workspace type is left by
  its kind, since the cited item's text states what is compared or copied, and
  so is an item of the standard library. The bound leaves two places where a
  body more than one call deep holds a clause: the `write` of each store class,
  and the successor rule behind `record_attach`; both are left for the reasons
  above.
  Reason: the rule of 15:08 gave no depth for the reading and no place for an
  item that was read and left, so a reader of the registry could not tell such
  an item from one that nobody had read. With the bound and both outcomes in the
  record, a change inside a called item that holds a clause is a reported change
  of its row, and a called item with no anchor has its reason beside the row.
- 2026-12-07 19:50. The 60 s that `CLOSE_SECONDS` of `scripts/hardware-lane.py` states for a
  close behind a case's grace now rest on bounded waits alone, and the
  comment over the name states the conditions they hold under. This entry
  adds to the entry of 2026-12-07 12:35
  (`docs/decisions/2026-12-07-1235-the-bounds-on-the-close-of-a-hardware-lane-with-a-controller-charge-the-60-s-its-longest-path-can-take.md`),
  which gave the sum and no condition: when it was written, `Lane.ask` waited
  with no bound for the pipes and the reap of a controller it had killed
  behind a window with no answer, so the 60 s held only where the killed
  controller's group ended and its pipes closed. That wait now has a bound,
  `REAP_SECONDS`, 10 s, and the sum takes it in: the stop proof (10 s), the
  controller's window (30 s), and the longer of the kill of an acknowledged
  containment (20 s) and, behind a window with no answer, that wait and the
  stop proof `hold` repeats (10 s and 10 s). The figure stays 60 s, so
  `role_seconds`, the pin of the hardware job's kill-after in
  `scripts/test-rust-lane.py` and `close_seconds` of
  `scripts/fis-controller.py` stand as they were, and no workflow line moves.
  The sum counts the lane's waits, each of which may pass its end by one
  poll, and holds under two conditions: the lane runs with the default
  `--controller-seconds`, as a sweep's lane does, and a request on a case's
  containment channel reached its relay within 20 s of the grace's end, since
  the relay asks the controller once and the lane joins it behind the close.
  `Lane.ask` has two callers, the `contain` of a close and the relay of a
  case's containment channel, and the bound holds for both. Where it expires
  the lane closes its ends of the pipes and records no acknowledgement, and
  the record's `answer` says whether the controller had ended and with what
  status, that its pipes were still open, and what it had written. What
  outlived the bound, a controller that had not ended or the holder of its
  pipes, is no member of the case's group, so the lane writes a marker with
  no group for it, `controller-<episode>-<pid>.json`, which holds the host
  until an operator removes it or a reboot clears it, and the role exits 4;
  where that marker cannot be written the role fails. The marker records
  its own release condition, that no process of that controller is left on
  the host, and the line a sweep prints for it names that condition, since
  containing the case does not end that process. The lane reads what
  outlived the kill through the pipes and the reap alone: a process that
  left the controller's session and released the pipes gets no marker,
  behind a window with no answer as behind an answer, so a controller must
  leave none behind. Behind the close the
  lane also leaves the case's group stopped and held, with the group's
  marker. Behind the relay the exchange is recorded unacknowledged and the
  lane goes on with the case, whose group is left to the case's own exit or
  to its close; the controller's marker stays whatever becomes of that
  group. A
  controller that wrote its acknowledgement and exited 0 while a helper
  outside its group holds its pipes acknowledges nothing. Reason: a bound
  that rests on another process ending is no bound for the case it is charged
  for, and a controller in an uninterruptible wait or a helper that left the
  controller's session with its pipes is such a case: the lane stood behind
  it past `role_seconds` and past the job's kill-after, whose kill of the
  supervisor leaves the case group's custody unknown. The bound is 10 s
  because that is what `stop_group` gives a leader it killed, and because at
  10 s the path of a window with no answer equals the path of an
  acknowledged containment, so the cure needs no bound to move; a longer wait
  would have each sweep count the difference against its budget for every
  case. No acknowledgement is recorded at the bound because pipes that never
  ended give the lane no whole answer, and what holds them may still be at
  work on the devices the controller was asked to contain. The sentence
  stands in the `answer`, and in a custody line and a marker of its own and
  not in those of the case's process group, because the holder of the
  controller's pipes is no member of that group: the group's marker goes
  once the group has ended, and that process may live on. Its marker has no
  group because a process that left the controller's session is in no group
  the lane knows, so that only an operator can say it has ended. The role
  exits 4 because a sweep stops its remaining roles on that status alone,
  and before the bound the lane never went on beside such a process: it
  stood in the wait until the job's kill and started nothing further.
- 2026-12-07 22:50. `regression_gap` of `scripts/verify-receipts.py` credits a `#[test]` fn
  only where each group around it is the block of a `mod` item on the
  test's path or stands in the input of a macro call that stands where an
  item stands, which is where rustc 1.99.0 lists a test. `local_item` holds
  a fn inside any other group of its scope, so the walk keeps no list of
  blocks outside a macro's input. A macro call stands where an item stands
  at the opening of its scope, behind the `;` or the `}` that ends the item
  before and behind an attribute of its own, as `item_place` reads the mark
  ahead of the path to the macro. A call that stands anywhere else, behind
  the `=` of a `const` or a `static`, behind an operator there, inside
  parentheses or square brackets that are no macro's, or as a type, gives
  an expression or a type, which holds an item only inside a block: a fn
  in its input is local whatever the macro gives back, and the walk holds
  it so without expanding the macro. A macro under the raw identifier of a
  keyword, as `r#type!`, is a macro call: `macro_call` reads the `r#` ahead
  of the word.
  Of the forms that
  `docs/decisions/2026-12-07-1527-the-walk-reads-an-attribute-by-its-tokens-weighs-the-cfg-of-an-include-call-and-takes-a-test-inside-a-fn-body-for-none.md`
  names as credited still, these are closed, and that file stays as it
  landed: the block of `const HELD: () = unsafe {`, a block in parentheses
  that a `const` is set to, a closure's block in the call that a `static` is
  set to, the block of an enum's discriminant, of an array length in a
  struct and of a const argument of a header, and the body of a fn behind a
  braced type macro in its return type. Closed with them are a test in the
  block of an `impl` or of a `trait`, in a block that a `!` negates, and in
  the block of a `mod` item whose header the walk reads as no item, which
  that entry has the walk read as a test of the scope around. In the input
  of a macro call that stands where an item stands, from the mark that
  opens its group, the walk reads as that entry states, with one block
  more: local are the body of a fn, a const argument of its header and the
  block next to the `=` of a `const` or a `static`, and any other group is
  the macro's grouping. So three forms stay open. Two stand inside the
  input of such a call alone. The walk credits still a test in another
  group that is no module where the macro passes the group through, as in
  the input of a second macro call that a `const` there is set to, and it
  refuses still a test behind the tokens of a whole fn item or behind
  `const HELD: u8 = {` where the macro gives the items of those braces.
  The third is a `mod` item in the parentheses or the square brackets of a
  macro call that stands where no item stands, in the layout in which the
  walk reads an item: `mod in_round {` on a line of its own behind
  `const SET: u8 = block!(`, with `#[test]` on the line above `fn t() {}`
  inside, and the same in `block![` with a module `in_square`.
  `direct_matches` asks `local_item` of a fn alone and keeps a `mod` item
  inside parentheses or square brackets direct, so the walk follows the
  item and credits `in_round::t`. rustc 1.99.0, building the crate with
  `--test`, lists neither `in_round::t` nor `in_square::t`, and it lists
  the test of the same module in `wrap!(`, a call that stands where an
  item stands. Written on one line the same tokens hold no item that
  either reader reads, since a signature counts where it opens its line,
  and both refuse the test. The case
  `test_a_catalog_test_behind_a_mod_item_inside_a_block_that_is_no_module_is_refused`
  holds what each reader answers for the three modules. An
  item whose header the walk reads as none, with a mark of direction
  between its words or behind an attribute on its own line, as
  `#[test] fn t() {}` on one line, is refused as before, and the rest of
  that entry's list stands. The
  catalog's resolver reads through the walk's readers: `direct_tests` asks
  `marked_test` and `local_item`, and `module_declarations` asks
  `local_item` of a `mod` item, so that it follows none inside the body of
  a fn or the block of a `const`, and reads a `path` value with
  `attributes_above` and `bracket_paths`, which `path_values` calls too;
  the pattern `PATH_ATTRIBUTE` is gone. So the sentences of that
  entry on what the resolver reads by line patterns of its own, and on a fn
  inside a body that it holds, are closed: the two readers hold the same
  tests under each layout it lists, and the resolver holds the tests under
  `#[test]` above an attribute that wraps over lines or above a comment's
  line, which it held not. Four differences stay. Behind a `path` value
  inside `cfg_attr` the walk follows the value's file and the default place,
  and the resolver reads the module as one it does not follow. A `mod`
  item behind an attribute on its own line is an item to the resolver,
  whose pattern takes the attributes ahead of the word `mod`, and none to
  the walk, whose pattern of an item's header six readers share and this
  change leaves as it is. And a `mod` item that a macro call passes
  through its braces is followed by the resolver, as rustc lists its
  tests, and not by the walk, which follows no `mod` item inside a block
  of braces. And a `mod` item in the parentheses or the square brackets of
  a macro call that stands where no item stands, the third open form, is
  followed by the walk and not by the resolver, whose
  `module_declarations` asks `local_item` of it: there the resolver
  answers as rustc lists and the walk does not.
  Reason: each closed form credited a test that no build lists on a source
  that rustc compiles, and a list of local blocks grew with each reading of
  it, by three forms and then by five. rustc lists a test by one rule, that
  each block around it is a module's, and outside a macro's input the walk
  can hold that rule itself. Inside a macro's input it cannot: one crate
  with the tokens `read! { const HELD: u8 = { #[test] fn t() {} 0 }; }`
  lists `t` or not by the macro's definition alone, and the walk expands no
  macro, so a brace there keeps the reading that credits a test wrapped by
  `proptest!`. No test of the tree stands in a block that is no module, and
  over every tracked Rust file the walk gives each test ID it can name the
  answer it gave before. The resolver asks the walk's readers in place of
  patterns of its own because two readers of one attribute had drifted
  apart on each layout that entry lists and on two that rustfmt writes. A
  call's place is read and its macro is not expanded because the place
  alone decides it: rustc 1.99.0 lists no test of ten such calls, behind
  an `=` in each of the three marks of a call, behind an operator and a
  path, in parentheses, as an array's length and as a type. A call in
  parentheses or in square brackets holds a fn with no brace around it,
  so `local_item` weighs each mark of a group where it weighed braces, and
  `marks_ahead` keeps the counts of a file so that its tests are counted
  about once together.
- 2026-12-08 00:20. Where the wait of `Lane.ask` of `scripts/hardware-lane.py` for a killed
  controller passes `REAP_SECONDS` with a pipe still open, the lane reads the
  holders of each open pipe from `/proc` by the pipe's inode ahead of closing
  its ends, and names them: the record's `answer` and the custody line read
  `held by process <pid> of process group <group>` for each holder, or
  `held by a process the lane could not name` where the read finds none, and
  the marker `controller-<episode>-<pid>.json` records `processes`, the start
  time of each process the lane read, by process ID: the holders, and the
  controller where it had not ended. The custody line ends `the host is left
  for an operator`. `held_custody` releases nothing by the end of the recorded
  processes. This entry corrects the entry of 2026-12-07 19:50
  (`docs/decisions/2026-12-07-1950-the-60-s-of-a-hardware-lane-s-close-rest-on-bounded-waits-and-the-wait-for-a-killed-controller-is-one.md`)
  in two sentences. It said that the `answer` states that the pipes were still
  open; the `answer` now also states which processes held them. And it gave
  `a process that left the controller's session` as the holder of the pipes
  and as the reason the marker has no group; a member of the controller's
  group that the SIGKILL has not ended yet holds the pipes the same way, and
  the marker has no group because what a holder has started since is in no
  group the lane knows. No wait moves. Reason: the lane's ends of the pipes
  are the one handle that names their holders, and the close gave it up
  unread, so the marker held the killed group's ID alone and its release
  condition, that no process of that controller is left on the host, gave an
  operator no process to start from. The recorded processes release nothing
  because a holder may have started a process that holds no pipe, so their
  end does not show that nothing of the controller is left.
- 2026-12-08 00:35. Behind every window in which a controller gave `Lane.ask` of
  `scripts/hardware-lane.py` no answer, the lane kills the controller's
  group, as before, and then writes the marker with no group,
  `controller-<episode>-<pid>.json`, whatever it reads of the killed
  controller, and the role exits 4. Where the controller ended and its pipes
  closed inside `REAP_SECONDS`, the record's `answer` and the custody line
  say so, that the lane read no process of the controller, and that one that
  left its session and released the pipes may still be at work, and the
  marker records no process. The marker's release condition names the
  controller's command with its verb: `no process that <command> started is
  left on the host`. This entry corrects the entry of 2026-12-07 19:50
  (`docs/decisions/2026-12-07-1950-the-60-s-of-a-hardware-lane-s-close-rest-on-bounded-waits-and-the-wait-for-a-killed-controller-is-one.md`),
  which wrote the marker only for what outlived the bound, a controller that
  had not ended or the holder of its pipes, and said that a process that left
  the controller's session and released the pipes gets no marker, behind a
  window with no answer as behind an answer, so that a controller must leave
  none behind. That now holds behind an answer alone: a controller that
  answered was not killed at its work, its answer is its word on what it
  left, and the lane writes no marker behind it. Behind the relay of a
  containment channel a window with no answer and a clean kill left the role
  at exit 1; it now exits 4, and a sweep starts no further role. No wait
  moves and `CLOSE_SECONDS` stays 60 s. Reason: a process leaves a process
  group and a session by `setsid()` and a pipe by closing it, so the two
  readings the lane has of a killed controller, its pipes and its reap, do
  not hold every process the controller started, and a helper outside both
  worked on the devices beside the roles a sweep started next. What does
  hold every such process is a cgroup, a PID namespace or ancestry under a
  subreaper, and the lane has none of them as it stands: a plain user gets a
  cgroup only from a user service manager, which a runner's job need not
  have, a PID namespace only inside a user namespace, where a controller's
  `sudo` does not work, and a subreaper only as a process of its own between
  the lane and each controller, since the lane as subreaper would keep each
  dead orphan of a case as a zombie that reads as a live group. So the lane
  does not decide by a reading that cannot see the process: the window with
  no answer itself marks the host. The cost is one marker for an operator to
  remove behind a controller that was killed cleanly; behind a `contain` of
  a close the case's group is held and the role exits 4 in that case
  already. The release condition names the command because the owner of the
  controller knows what it starts, which is the one account of those
  processes the host keeps.
- 2026-12-08 00:36. The relay of a case's containment channel in `scripts/hardware-lane.py`
  (`Lane.bridge`) starts no ask of the controller once `contain_or_hold` has
  begun for the case: a request it reads from then on is recorded in the
  case's `channel` with the answer `not relayed: the lane had begun to close
  the case`. The relay's read of that beginning and the start of its
  controller are one step under a lock (`Lane.ask`, `self.admitting`), which
  `contain_or_hold` takes to begin, so a close that begins behind the read
  waits for the start and no controller of the relay starts inside a close.
  The comment over `CLOSE_SECONDS` and the script's header no
  longer state the condition on the relay's request. This entry corrects the
  entry of 2026-12-07 19:50
  (`docs/decisions/2026-12-07-1950-the-60-s-of-a-hardware-lane-s-close-rest-on-bounded-waits-and-the-wait-for-a-killed-controller-is-one.md`),
  which had the 60 s hold under two conditions, the second being that a
  request on a case's containment channel reached its relay within 20 s of
  the grace's end: the 60 s now hold under the first alone, the default
  `--controller-seconds`. `CLOSE_SECONDS`, `role_seconds`, the pin of the
  hardware job's kill-after in `scripts/test-rust-lane.py` and
  `close_seconds` of `scripts/fis-controller.py` stand as they were. Reason:
  the lane joins the relay behind the close, and the relay's one ask takes
  the controller's window and `REAP_SECONDS`, 40 s, from whatever moment the
  request arrives, so a request that arrived late in a close of 60 s had the
  join stand up to 40 s past what `role_seconds` charges, and a bound's
  holder that kills the supervisor there leaves the case group's custody
  unknown. From the start of `contain_or_hold` the lane stops the case's
  group and asks the controller itself, so a relayed request serves nothing
  there, and an ask the relay started earlier ends within 40 s of that
  start, inside the 60 s. A case that ends another way, by its own exit, its
  kill point, a dump's wait or a lane error, ends within its grace and
  `STOP_SECONDS`, so an ask the relay started ahead of that end is over
  inside the grace and the 60 s that `role_seconds` charges. Charging the
  join instead would add 40 s a case to a sweep's budget for a request the
  lane has no use for.
- 2026-12-08 04:22. `direct_matches` of `scripts/verify-receipts.py` asks `local_item` of a
  `mod` item as it asks it of a fn, so the walk of `regression_gap`
  follows no `mod` item inside a group that makes an item local: in the
  parentheses or the square brackets of a macro call that stands where no
  item stands, behind the `=` of a `const` or a `static`, behind an
  operator there, or as a type. This closes the third open form and the
  fourth difference between the readers that
  `docs/decisions/2026-12-07-2250-the-walk-credits-a-test-only-where-each-brace-around-it-is-a-module-s-or-a-macro-s-input.md`
  names, and that file stays as it landed: for `mod in_round {` on a line
  of its own behind `const SET: u8 = block!(`, and the same in `block![`,
  the walk now refuses `in_round::t` as the catalog's resolver does and as
  rustc 1.99.0 lists none. Refused with it are a test of a module in a
  call that is a type, in a call behind an operator, in such a call inside
  an inline module, of a `mod` item that names its file there by a `path`
  value, and of a module in the parentheses of a call that stands where an
  item stands inside the input of one that does not. A `mod` item in the
  parentheses or the square brackets of a call that stands where an item
  stands stays an item of its scope, as rustc lists its tests. A `mod`
  item under `#[cfg(any())]` inside such a local group gives no condition
  to the scope's own module of its name, so a predicate on it that does
  not parse refuses no test of that module. `module_names` and
  `module_steps` read through `direct_matches`, so the lists of
  `scripts/subject-lists.py` take no file from such an item either, and
  its header says so. Two forms of that entry stay open, both inside the
  input of a call that stands where an item stands: there the walk and the
  resolver take any group that is no body for the macro's grouping, so
  both follow a `mod` item in the parentheses of a second call that a
  `const` there is set to, where rustc lists no test, and the walk refuses
  still a test behind the tokens of a whole fn item or behind `const HELD:
  u8 = {` where the macro gives the items of those braces. Three
  differences between the readers stay, as that entry states them: a
  `path` value inside `cfg_attr`, a `mod` item behind an attribute on its
  own line, and a `mod` item that a macro call passes through its braces.
  One form more is open, and a difference with it, which that entry does
  not name and this change leaves as it found it: `included` takes an
  `include!` call at a line's start for one that gives its file's items to
  the scope wherever the call stands. Behind `const INCLUDED: u8 =`, where
  the call gives an expression, the walk follows a `mod` item in the
  parentheses of a macro call that opens the included file, since that
  call stands at the file's opening, where an item stands, and credits the
  module's test; rustc 1.99.0 lists none, and the resolver, which reads
  the file's text in the place of the call, refuses it. The case of the
  self-test that runs the forms above through both readers holds what each
  answers for this one. One reading changes on a file that rustc refuses:
  a mark that opens a group and that none closes, as the parenthesis of
  `#[cfg(all(test)]`, holds each item behind it in its file, and the walk
  now takes a `mod` item there for local, as it took a fn there before and
  as the resolver takes both. The item under that attribute itself stands
  ahead of the mark and refuses its test by the predicate as before. A
  `mod` item behind the mark gives the walk no way and no condition, as
  one in any local group gives none, so each answer that stood on a way
  through such an item moves. A test that only such an item leads to is
  refused where it was credited. A test that an item of the name ahead of
  the mark leads to is credited where the item behind the mark refused it:
  by a predicate of its own that does not parse, as `not(a, b)`, on an
  item that a build compiles or on one under `#[cfg(any())]` or
  `#[cfg(false)]`, by such a predicate on a test in its block, or by a
  file it names that cannot be read. rustc lists no test of such a file
  either way. The case of the walk's own rule holds those four credits as
  a bound of the rule.
  Three cases of the self-test held `mod` items behind such an attribute.
  Two now hold each such item as the last of its file, with every
  assertion as it was, and each asserts the new reading of an item behind
  the mark. The third holds a refused declaration beside one that a build
  meets, and with the item behind the mark local it kept passing on one
  declaration of its `mod` item. It now holds the item under the attribute
  as the last of its file too, and beside it a second pair under
  `#[cfg(not(a, b))]`, which closes each mark it opens and so holds no
  item behind it, with the refused declaration first, on a `mod` item and
  on a test, and it asserts how many declarations of each name the walk
  holds.
  Reason: rustc lists a test only where each group around it is a
  module's, and a macro call outside an item's place gives an expression
  or a type, which holds an item only inside a block. `local_item` holds
  that rule for a fn and for the resolver's `mod` item already; the walk
  alone kept a `mod` item in parentheses or square brackets direct, and so
  credited a regression test that no build runs. One rule for both kinds
  and both readers leaves no second list to drift. Over every tracked Rust
  file the walk gives each test ID, each module path and each scope the
  answer it gave before, and no row of the subject lists moves, since no
  `mod` item of the tree stands in such a group. The reading of a file
  with a mark that never closes moves both ways, on a file of which cargo
  lists no test: the walk takes no way through a `mod` item behind the
  mark, so a credit that stood on such a way becomes a refusal, and a
  refusal that stood on such a way alone is lifted.
- 2026-12-08 08:20. A bind writes `unbind` for a volume's controller only behind a claim of
  the namespace that read the size a first open sets: but for an open
  afresh between the binder's two claims, or a set of that size by another
  process there, that claim's open found no open file of its block device,
  nor of a partition, outside the binder, and the kernel judges that at
  the open.
  The kernel counts those open files on the device and sets the device's
  soft block size at an open that finds the count at 0, and at no other
  open. So `recount` of `crates/kestrike/src/bind/count.rs`, which
  `Binder::move_recorded` calls behind the second check and ahead of the
  first driver write, sets another size through the check's exclusive
  claim (the logical block size where a first open sets a larger one,
  twice it otherwise), reads it back through a control open, closes both,
  takes the claim again and reads the size. The first open's size means
  that no open file stood at that open, unless a file was opened afresh
  or another process set that size between the two claims, and the bind
  syncs the device and
  moves. The size it had set means that one did: the bind sets the size it
  found again, refuses with `Identity(OpenFile)` before any driver write
  and prints that the kernel counts an open file the check's readings did
  not show.
  The walk and its readings stay as they are, ahead of the count: they
  refuse early, name the device a holder uses, and are the only guard of
  the namespace's two character devices. The calls go through five
  methods added to the `Kernel` trait, and the fixture's kernel sets the
  size from a count of open files, so a case stands an open file that no
  table shows and reads the refusal, fails each call, and kills the binder
  at each. This is the count alone, the first of three steps. It leaves
  open, each for a change of its own: a process that opens the namespace
  afresh between the binder's close of its first claim and the kernel's
  removal of the disk, which a gate on new opens of the device number
  closes; an open file beside which another process sets the device's
  size between the binder's two claims, which the count reads as none;
  the walk's closing passes and their waits, which the count makes
  unneeded for the block device and which stay until that gate stands; a
  program that holds the device open for the instant of the second claim,
  as a probe does, which refuses the bind where the walk saw it only when
  a read met it; a namespace of 4,096-byte logical blocks and a multipath
  head, which no run has covered; and the loss itself on an NVMe
  controller, which is still a reading of the kernel's source. Two things
  the count does to a holder it finds stay as the design states them: the
  set of the size and the set of the size as found each make the kernel
  write the device's dirty pages back and then drop its page cache, so a
  store that holder makes through a shared mapping behind the write-back
  of its page and ahead of that page's drop is lost with no error, as is
  a buffered write in that span on a kernel before v6.15, which takes no
  lock around the write and the set (a reading of the kernel's source at
  v6.18, v6.14 and v6.12, which no run has shown); and a binder that dies
  behind its set leaves the size it set on the device until an open finds
  no open file. Reason: a walk of process tables reads
  each table at one moment, so a table the kernel copied for a task the
  host has yet to enter, a copy an `unshare` has yet to install, a ring's
  registered file, a descriptor in a socket's queue and a mapping can each
  hold the namespace behind every reading, and the controller's removal
  then drops that holder's accepted, unwritten writes with no error. The
  kernel's count moves only at an open and at an open file's release, so
  none of those hand-offs hides a holder from it, and the kernel acts on
  the count under the lock every open and release takes. The count needs
  `CAP_SYS_ADMIN` and three block device requests and no new dependency,
  where a count read through a tracing program needs a loader, and a
  freeze of every other task stops a host whose work is to serve. The
  count goes first and alone because it removes every miss of a holder of
  the block device whose open file stands from the canary's set to the
  second claim's open, but for the set of the size it leaves open, with
  tests on the fixture and a run on a loop
  device behind it, while the gate brings a device program on the root
  control group into the tool and waits on runs that are not yet made.
<!-- fold: lines 1 to 920 stand as written (SHA-256 70b77ce7e2858621e3f3c57ce6d4dd5637bc4dc298829e9984594be0899f7c13). scripts/fold-decisions.py writes every line after them from the files under docs/decisions/: add an entry as a file there and leave this file as it is. -->
