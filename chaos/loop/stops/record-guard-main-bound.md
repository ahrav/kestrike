# Stop: one joined change of frozen files, and the fifteen runs of record go stale

Receipts of record, read at `ee9911ff55d23d10c8f964835995b029b70b3c50` on 2026-12-26.
Request: name the run and receipt pairs a session may retire, fifteen pairs with 34
receipts, for one make of those runs under new run ids behind the sitting that approves
the change's diff. This note was first filed for a further bound of the record guard's
listing, ahead of the commit that held it, as step 1 of "When the receipts of record are
made again" of `docs/agents/chaos.md` asks, at a tip that held no line of the change and
on which the contract check printed nothing and exited 0. That bound is no part of the
change: the entry of 2026-12-26 on the record guard under "Tooling" in
`docs/DECISIONS.md` says why, and `crates/kestrike-tools/src/hook/plan.rs` and
`hook/reads.rs` beside it have the bytes that `main` has. The note stands for the joined
change that is left, which "The whole joined change" below lists file by file.

## The change

The joined change has three parts, and each edits files that `frozen_paths` of
`chaos/project.yaml` lists:

- the follow of the carrier's review rows, which `chaos/loop/stops/carrier-review-rows.md`
  states row by row;
- the contract's texts on the campaign's GitHub App installation, in `trusted_base` of
  `chaos/project.yaml`;
- the path rewrite of the copy of a refused sweep's standard error, in
  `chaos_harness/sweep.rs`, `chaos_harness/run.rs`, `hook/guard.rs` and `hook/mod.rs`
  under `crates/kestrike-tools/src/`.

"Two rows of the change" below states the second and the third part.

The record guard keeps the bounds it has on `main`. The pre-push hook lists the commits
under the record directories that a push adds, and refuses a new record that holds an
absolute path or a user's number. It bounds that listing by the line's remote commit and
by the remote-tracking refs of the push's destination. The first push of a new branch by
a URL has neither bound, so the listing goes down to the root commit and the hook refuses
the push for records of the root import that hold absolute paths; its author fetches the
remote and pushes by its name.

Two more frozen files change in cases alone:
`crates/kestrike-tools/src/chaos_harness/stopper_tests.rs` and
`crates/kestrike-tools/src/chaos_harness/reach_tests.rs`, where one case each runs in a
process of its own. The build script leaves a file whose name ends in `_tests.rs` out of
each digest, so those two edits make no receipt stale.

Outside the frozen paths the record guard's part of the change is one case of
`crates/kestrike-tools/tests/pre_push_checks/guarded.rs`, which holds the refusal of a
first push by a URL and the pass of the same push by the remote's name, and one sentence
of the hook's paragraph on pushed commits in `docs/agents/ci.md`.

## What the change makes stale

Among the files the change edits, the build script's `CHAOS_FILES` names
`src/hook/guard.rs`, `src/hook/mod.rs`, `src/process.rs`, `src/fixtures/quint.rs` and
`src/fixtures/write.rs`, and `CHAOS_DIRECTORIES` names `src/chaos_harness`. Each chaos
judge's and the harness's build digest covers them, so on
a tree that holds the change every run receipt reads `stale-receipt`: the 34 receipts of
the fifteen runs.

| Run | Receipts |
| --- | --- |
| `upload-live-1225` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `upload-corrupted-1225` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `cluster-live-1225` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `cluster-stale-read-1225` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `record-upload-1-1225` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `record-upload-2-1225` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `record-cluster-1-1225` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `record-cluster-2-1225` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `reach-live-1225` | `ks-reach-required-events`, `ks-required-events-reached` |
| `reach-control-1225` | `ks-reach-required-events`, `ks-required-events-reached` |
| `ordering-live-1225` | `ks-ordering-controls-caught`, `ks-ordering-figure` |
| `ordering-premise-unmet-1225` | `ks-ordering-controls-caught`, `ks-ordering-figure` |
| `closed-owner-live-1-1225` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |
| `closed-owner-live-2-1225` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |
| `closed-owner-open-fill-1225` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |

The five fence receipts under `chaos/receipts/fences/` bind no build digest and stay as
they read.

Read once on an aarch64 Linux worker. On `ee9911ff55d2` the contract check prints nothing
and exits 0. On the same tree with one line feed added to `hook/plan.rs`, which was taken
out again after the read, it exits 1 with 44 lines: 34 `stale-receipt`, and
`witness-missing` and `control-missing` for each of `ks-get-not-older-than-collected`,
`ks-bound-record-passes-its-checks`, `ks-no-fill-admitted-after-close`,
`ks-required-events-reached` and `ks-ordering-controls-caught`, whose live and control
receipts are among the stale ones. The digests cover the bytes of every file of
`CHAOS_FILES`, `hook/plan.rs` among them, so the change, which edits other files of that
list, gives the same lines. On the tree that holds the whole joined change the check
exits 1 with 59 lines: the same 34 `stale-receipt`, five `witness-missing` and five
`control-missing`, and 15 `row-changed-after-run`, one for each run, which the ledger
texts of the carrier's note bring.

## The route

An edit under `frozen_paths` waits for a sitting of three judges, of two model families
or more, that approves its exact diff by name under the vote rule of the entry of
2026-12-10 under "Guidance" in `docs/DECISIONS.md`. The pull request is then marked ready
and merged by hand, behind the gate on `main`'s tip and a passing secret scan of the pull
request's exact head (`chaos/approval-policy.md`, "Stops for the owner"). The full commit
id of that merge is the next freeze. No run starts from the changed tree before the
sitting has approved, and no tip that holds a stale receipt is pushed.

## Options

1. **The change lands behind its sitting, and the fifteen runs are made again once.** The
   fifteen runs are made again under new run ids on one archive built at the head that
   holds the change, behind the session fence check, and the fifteen pairs above leave
   the tree in the commit that adds their replacements. Each remade receipt is read
   against the verdict of the receipt it replaces. Undo: revert the merge, which makes
   every receipt written under the changed build stale in turn, and restore the retired
   pairs from the commit before their removal.
2. **The change waits, and nothing goes stale.** The rows of the joined change stay as
   `main` has them: `trusted_base` of `chaos/project.yaml` names a GitHub login where the
   fence receipts name the installation of a GitHub App, the copy of a refused sweep's
   standard error holds the absolute paths and the users' numbers of that stream, and the
   rows of the carrier's review stay open.
   Undo: nothing to undo.

## Recommendation

Option 1, since one make then serves every row of the joined change. The record guard and
every line, bound and refusal of the hook stay as `main` has them. The diff is the
sitting's to approve, and the fifteen pairs are
the owner's to name for retirement, or the named delegate's. Filing this note retires no
pair, starts no run and puts no edit of a hashed frozen path on a pushed tip.

## Two rows of the change, added on 2026-12-26

Read at `7f14c3863dc4f00b3ced398e96f9c44d84d54679`. The request above stands as it reads:
the same fifteen pairs with their 34 receipts, one sitting on one exact diff, and one make
behind it. The diff put to the sitting carries these two rows. The tip at which they
entered this note held the first of them alone, which no build digest covers, and the
contract check printed nothing on that tip and exited 0.

- **The contract's texts name the campaign's GitHub App installation.** `trusted_base` of
  `chaos/project.yaml`, a frozen path, named a GitHub login and its OAuth scopes in three
  lines. The fence receipts of record name the installation of a GitHub App on one
  repository. The three lines, `enforced_by` of `ks-no-workflow-file-push` in
  `chaos/ledger.json` and A5 of `chaos/interview.md` state the installation's token, and
  `chaos/READINESS.md` is rendered from them. No probe string, `probe.expect`, invariant
  row, scenario row or status changes, and a fence receipt binds its row's two probe
  strings alone, so every receipt stays current.
- **The copy of a refused sweep's standard error takes the record's path rewrite.**
  `crates/kestrike-tools/src/chaos_harness/sweep.rs` writes the end of that stream to
  `sweep-refusal.txt` in the run's evidence directory, and
  `crates/kestrike-tools/src/chaos_harness/run.rs` hands it the replacements that
  `run.json` takes: each path stands relative to the campaign's directory, and the cgroup
  root by its last name. Behind those replacements the copy holds `<path>` for each
  absolute path that is left, up to the next white space or quote, and `<user>` for the
  digits of each user's number, by the pattern the record guard reads a new record with
  (`unhosted` of `crates/kestrike-tools/src/hook/guard.rs`); the words around a replaced
  path stay. A sweep can end with a line that names an ancestor of the cgroup root or
  the campaign's directory with no slash behind it, which no replacement of `run.json`
  meets, and the guard reads JSON records alone. The file's cases stand in `run_tests.rs`
  and `sweep_tests.rs`
  beside them, and the rewrite's in `crates/kestrike-tools/src/hook_tests.rs`. Both sources
  and `hook/guard.rs` are hashed into each chaos tool's build digest.

The second row changes files of `CHAOS_DIRECTORIES` and of `CHAOS_FILES` of
`crates/kestrike-tools/build.rs`,
so it makes the 34 receipts stale and no other. No run of a scenario or of a probe
starts from the changed tree before the sitting has approved, and no tip that holds a
stale receipt is pushed. `crates/kestrike-tools/src/process.rs` is part of the joined
diff: the rows of the carrier's review and the rows on the read of `self/status` and on
`pidfd` change it, as the next section lists.

## The whole joined change, added on 2026-12-26

One exact diff over the paths of `frozen_paths` goes to the sitting. It holds the two
rows above and the follow of the carrier's review rows, which
`chaos/loop/stops/carrier-review-rows.md` states row by row, and it changes 19 files:

| File | What changes |
| --- | --- |
| `chaos/project.yaml` | Items of `trusted_base`: the campaign's credential, the rule on `main`, the token's permissions, the ruling on `ks-no-fill-admitted-after-close` and the witness minimums |
| `hook/guard.rs`, `hook/mod.rs` | `unhosted`, which writes `<path>` and `<user>` into the copy of a refused sweep's standard error |
| `chaos_harness/run.rs`, `chaos_harness/sweep.rs` | The copy of a refused sweep's standard error takes the record's path rewrite and `unhosted` |
| `chaos_harness/run_tests.rs`, `sweep_tests.rs`, `stopper_tests.rs`, `reach_tests.rs` | Cases, outside each digest |
| `process.rs` | The read of `self/status` opens without blocking and refuses an entry that is no regular file; `pidfd` returns an error for a returned 0; `sent_own` and `received` carry a child's process descriptor; `stop_opened` returns the typed `Unstopped` |
| `fixtures/quint.rs`, `fixtures/write.rs` | The pooled start's report by a process descriptor, the stop of a child that reached no worker, a lost starter thread's report of its child, and the serial writer's two refusals |
| `scripts/tool.sh` | A refusal's status, the launcher's functions kept out of the binary's environment, a closed `--build` descriptor, the link test of a fresh-build path without its trailing slashes, the build's own last line beside Cargo's exit 0, and the refusal of a fresh-build path that ends in a dot component |
| `chaos_judges/core/judge.rs`, `chaos_judges/core/decode.rs`, `chaos_contract/projection.rs`, `hook/table.rs`, `tools/chaos_validate_contract.rs` | Comments alone |
| `chaos_judges/core/run_record_tests.rs` | One doc line of a case's constant, outside each digest |

Each path of the table that names no directory of the repository's top stands under
`crates/kestrike-tools/src/`. Of the
functions the diff changes, the chaos tools call `process::pidfd`, through `started` of
`chaos_harness/stopper.rs`, and the harness's copy of a refused sweep's standard error;
the carrier's note says what holds of each. Every file of the table but
`chaos/project.yaml` and the case files is hashed into each chaos tool's build digest, so
the joined change makes the 34 receipts of the fifteen `-1225` runs stale and no other.

## The read behind the item on `main`'s rule, added on 2026-12-26

The item of `trusted_base` on the reach to `main` cites one read of github.com. No record
of the repository held it, so it stands here. Read at 2026-12-26T07:46Z through
github.com's REST interface, under the token of the campaign's GitHub App installation:
the repository's list of rulesets, then each of the two it lists.

| Ruleset | Enforcement | Target | Rules | `current_user_can_bypass` | Bypass list |
| --- | --- | --- | --- | --- | --- |
| `main: changes arrive by pull request, owner reviews .github` | `active` | the default branch | `pull_request`, with one required approving review and a code owner's review required | `never` | no `bypass_actors` member in the response |
| `main: no deletion, no force push` | `active` | the default branch | `deletion`, `non_fast_forward` | `never` | no `bypass_actors` member in the response |

The response shows the state at that minute and lists no bypass actor to this token, so it
does not show who else may bypass either ruleset, and no probe reads it again. An earlier
read of the same day, made for the first wording of the item, gave the first ruleset's
rule and the same word on bypass. The fence receipts show the installation of a GitHub
App on one repository as the credential that `gh` had stored on the worker; no probe
reads whether a session holds a GitHub login elsewhere, and the item says so.

## Answer, added on 2026-12-26

Entry Q593 of 2026-12-26, the answer of the sitting on the exact diff, given in the owner's
place. The authority is the one `chaos/loop/stops/closed-owner-admits-no-fill.md` states
under "The authority": the owner's direction hands each question that a rule of the
repository keeps for him to a decision panel in his place, whose record lies outside the
repository. The session that wrote this section read the answer as it was given to it with
its task, and no record of the vote. Its words:

> The exact diff c6f4f6d25fc6343a976657b958a3ca9bbc82b703c8083dde79c6195b8cc65ce4 over the
> 64 frozen paths goes to main as it stands, and the fifteen pairs of record with their 34
> receipts leave in the one commit that adds all fifteen replacements. The guard of the
> pre-push hook keeps main's bytes.

That is option 1. The pairs are the fifteen `-1225` pairs of the table under "What the
change makes stale", with their 34 receipts, and the answer names no other pair. The digest
is the SHA-256 of `git diff --full-index` over the 64 entries of `frozen_paths`, in the
order of `chaos/project.yaml`, from `main` at `3e41960a341ddd493541266d96de956d07e0a02c` to
the commit that merges it into the branch of the change. It was read again on 2026-12-26 at
that commit, on an aarch64 Linux worker, and is the digest the answer names. The answer
says nothing of a ledger text: the answer on those stands in
`chaos/loop/stops/carrier-review-rows.md`.
