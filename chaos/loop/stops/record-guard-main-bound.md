# Stop: the record guard's bound for a destination with no tracking refs changes two frozen files of the hook, and the fifteen runs of record go stale

Receipts of record, read at `ee9911ff55d23d10c8f964835995b029b70b3c50` on 2026-12-26.
Request: name the run and receipt pairs a session may retire, fifteen pairs with 34
receipts, for one make of those runs under new run ids behind the sitting that approves
the change's diff. This note stands ahead of the commit that holds the change, as step 1
of "When the receipts of record are made again" of `docs/agents/chaos.md` asks. The tip
that holds this note holds no line of the change, and the contract check prints nothing
on it and exits 0.

## The change

The pre-push hook lists the commits under the record directories that a push adds, and
refuses a new record that holds an absolute path or a user's number. It bounds that
listing by the line's remote commit and by the remote-tracking refs of the push's
destination. A destination that selects no remote-tracking ref, a URL or a remote this
clone never fetched, leaves a new ref with no bound: the listing goes down to the root
commit, reads records that the project's main branch already holds, and
refuses the first push of a branch that changes no record.

Two files that `frozen_paths` of `chaos/project.yaml` lists change in code:

- `crates/kestrike-tools/src/hook/reads.rs`. The read of the object of
  `refs/remotes/origin/main`, which `sent_commits` makes for a clone whose `origin` names
  this repository, moves into one function, and `sent_commits` calls it. Its bounds stay
  as they are. The comparison of a URL with this repository's moves into one function
  too, which reads the push's URL for the plan, and the test of `origin`'s URL becomes
  visible to the plan.
- `crates/kestrike-tools/src/hook/plan.rs`, in `record_commits`. Where `origin` names this
  repository and the push's URL, the hook's second argument, names it too, the listing
  takes that object as one more bound, beside the line's remote commit and the
  destination's remote-tracking refs. A record in a commit that the project's main branch
  holds then refuses no push to the project, and a new record above that branch is read
  as before. A push to another repository, by a URL or by a remote's name, keeps the
  bounds it had: that repository may lack a commit the project's main branch holds, so
  the guard still reads its records.

Where the diff put to the sitting also carries one sentence of the doc comment of
`spawned` in `crates/kestrike-tools/src/process.rs`, which names `spawned_hooked` as the
start for settings that register a hook, that file is a third frozen path of the same
digest and the same make; whether it does is settled ahead of the exact diff.

Two more frozen files change in cases alone:
`crates/kestrike-tools/src/chaos_harness/stopper_tests.rs` and
`crates/kestrike-tools/src/chaos_harness/reach_tests.rs`, where one case each runs in a
process of its own. The build script leaves a file whose name ends in `_tests.rs` out of
each digest, so those two edits make no receipt stale.

Outside the frozen paths the change adds cases under
`crates/kestrike-tools/tests/pre_push_checks/`, passes the push's URL from
`.githooks/pre-push` through `crates/kestrike-tools/src/tools/pre_push_checks/mod.rs` to
the plan, and edits the hook's paragraph on pushed
commits in `docs/agents/ci.md`. No chaos tool calls `Plan` or `sent_commits`: of the
hook's module the files of the chaos tools' digest use `short` alone, in
`red_green/tree.rs`. No ledger row, scenario row, status, judge rule, harness step, run,
receipt or fence changes.

## What the change makes stale

The build script's `CHAOS_FILES` names `src/hook/plan.rs`, `src/hook/reads.rs` and
`src/process.rs`, and each chaos judge's and the harness's build digest covers them, so on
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
receipts are among the stale ones. The digests cover the files' bytes, so the change
itself gives the same lines.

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
2. **The change waits, and nothing goes stale.** The first push of a new branch to a
   URL, or to a remote this clone never fetched, stays refused for the records with
   absolute paths that the project's history holds from before the rule on such paths,
   although the branch changes no record; its author pushes by the name of a remote whose
   refs the clone has fetched.
   Undo: nothing to undo.

## Recommendation

Option 1. The guard then reads the records of the commits a push to the project adds
above the project's main branch, a push to another repository keeps its bounds, and every
other line, bound and refusal of
the hook stays as it is. The diff is the sitting's to approve, and the fifteen pairs are
the owner's to name for retirement, or the named delegate's. Filing this note retires no
pair, starts no run and puts no edit of a hashed frozen path on a pushed tip.

## Two more rows of the same change, added on 2026-12-26

Read at `7f14c3863dc4f00b3ced398e96f9c44d84d54679`. The request above stands as it reads:
the same fifteen pairs with their 34 receipts, one sitting on one exact diff, and one make
behind it. The diff put to the sitting carries two rows more, and the tip that holds
these lines holds the first of them alone, which no build digest covers. The contract
check prints nothing on that tip and exits 0.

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

The second row changes files of `CHAOS_DIRECTORIES` of
`crates/kestrike-tools/build.rs`, as the record guard's row changes files of `CHAOS_FILES`,
so it makes the same 34 receipts stale and no other. No run of a scenario or of a probe
starts from the changed tree before the sitting has approved, and no tip that holds a
stale receipt is pushed. The doc sentence of `spawned` in
`crates/kestrike-tools/src/process.rs` stays out of the diff, so that file is no part of
it, and `crates/kestrike-tools/src/main.rs` is no part of it either.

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
