# Stop: the rows collected for the next change of the frozen files, and the fifteen runs of record go stale

Receipts of record, read at `b047608e677d` on 2026-12-27.
Request: name the run and receipt pairs a session may retire, fifteen pairs with 34
receipts, for one make of those runs under new run ids behind the sitting that approves
the change's diff. This note stands ahead of the commits that hold the change, as step 1
of "When the receipts of record are made again" of `docs/agents/chaos.md` asks, at a tip
that holds no line of the change.

## The change

Rows that earlier reviews of the frozen files left for their next change, written as one
change. Each path that names no directory of the repository's top stands under
`crates/kestrike-tools/src/`.

| Row | File | What changes |
| --- | --- | --- |
| 1 | `main.rs`, `tools/mod.rs`, `tools/reach_measure/` | `hold` of the tool `reach-measure` adopts two descriptors and was a safe function behind the tool's entry. It is an `unsafe` function whose caller passes sole ownership of both, the binary's `main` is its one caller, and the tool's entry refuses the word `hold` with exit 2 |
| 2 | `chaos_judges/core/judge.rs`, `chaos_judges/core/evidence.rs` | A judge refuses an `--evidence` path that names no entry, with one line on standard error, exit 2 and no receipt, where it wrote a receipt of the verdict `incomplete`. A directory that stands and holds no `run.json` keeps that verdict and its receipt |
| 3 | `chaos_harness/sweep.rs`, `chaos_harness/run.rs` | `status_refusal` and `error` of `run.json` take the record's path replacements and the redaction of `unhosted` on their whole text and are cut behind them, as the copy of a refused sweep is. Both were cut first |
| 4 | `chaos_contract/entry.rs` | Where `--check-claim` names a claim and another finding stands, the contract check prints one more finding, `claim: claim-not-compared`, and still exits 1. It printed nothing of the claim there |
| 5 | `chaos_harness/reach.rs` | The fence probe writes `<session>` for the session name of an assumed role's ARN that is no instance id. A session that is an instance id reads `<instance>` as before |
| 6 | `fixtures/quint.rs`, `process.rs` | A pooled job reads its leader by one `waitid` call a look, so a look that a signal interrupts is taken again behind the checks of the job's limit and signal. Behind an open that failed for want of a descriptor or of memory, the stop by the id requests SIGKILL for the group only where `waitid` reads a child as running or ended |
| 7 | `fixtures/quint.rs` | A pooled job's failure says `its leader ended and its process group was sent the stop's signals` for a leader the stop reaped, where it said `its process group was stopped` |
| 8 | `git.rs`, `process.rs` | Two comments: the doc of `named` no longer gives a returned descriptor 0 as the standard input alone, and the `SAFETY` sentence of `pidfd` names `zero_names` |

Outside the frozen paths the change holds the cases of rows 1 to 7, the retirement of one
recorded row from each of the six judge files of
`crates/kestrike-tools/tests/chaos_recorded/` with row 2, the rule `claim-not-compared`
on four recorded rows of the validator with row 4, sentences of `docs/agents/chaos.md`
and `docs/agents/tools.md`, and entries of `docs/DECISIONS.md`.

Of the functions the rows change, a run of record reaches these. Each run starts
`chaos-run-scenario` through the binary's `main`, which reads its tool's name ahead of
the entry. The harness writes `run.json`, whose `status_refusal` and `error` are null in
a run that completes. Each judge opens its evidence directory, which the harness made.
The contract check runs with `--check-claim` behind the runs. The fence probes write
their receipts ahead of the runs, under a role session that is an instance id. The chaos
tools call `fixtures::close` alone of the fixtures module.

No ledger row, scenario row, status, judge rule, check, control, threshold, run or
receipt changes.

## What the change makes stale

Among the files the change edits, the build script's `CHAOS_DIRECTORIES` names
`src/chaos_contract`, `src/chaos_harness` and `src/chaos_judges`, and `CHAOS_FILES` names
`src/main.rs`, `src/tools/mod.rs`, `src/process.rs`, `src/git.rs` and `src/fixtures/quint.rs`. Each chaos
judge's and the harness's build digest covers them, so on a tree that holds the change
every run receipt reads `stale-receipt`: the 34 receipts of the fifteen runs.

| Run | Receipts |
| --- | --- |
| `upload-live-1227` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `upload-corrupted-1227` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `cluster-live-1227` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `cluster-stale-read-1227` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `record-upload-1-1227` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `record-upload-2-1227` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `record-cluster-1-1227` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `record-cluster-2-1227` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `reach-live-1227` | `ks-reach-required-events`, `ks-required-events-reached` |
| `reach-control-1227` | `ks-reach-required-events`, `ks-required-events-reached` |
| `ordering-live-1227` | `ks-ordering-controls-caught`, `ks-ordering-figure` |
| `ordering-premise-unmet-1227` | `ks-ordering-controls-caught`, `ks-ordering-figure` |
| `closed-owner-live-1-1227` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |
| `closed-owner-live-2-1227` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |
| `closed-owner-open-fill-1227` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |

The five fence receipts under `chaos/receipts/fences/` bind no build digest and stay as
they read. Row 5 changes a line the probe writes only for a role session that is no
instance id, and each of the five holds `<instance>` there. The guide has every fence
probed again at the reviewed commit, since the probe is built from the tools crate.

The log's entry of this date states what the contract check prints at `b047608e677d` and
on the tree that holds the rows, once both are read.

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
2. **The change waits, and nothing goes stale.** The rows stay as `main` has them. A
   process that owns the two descriptors of a hold's command line can have its status end
   closed by the tool's entry. A mistyped `--evidence` path gets a receipt of the verdict
   `incomplete`. A status refusal or an error of a run record keeps the part of a path
   that its cut splits. A contract check with findings says nothing of the claim. A
   session name that is no instance id stays in a fence receipt. A failed read of a
   leader behind an open that found no descriptor still sends SIGKILL to the group the id
   names. Undo: nothing to undo.

## Recommendation

Option 1, since one make then serves every row. The diff is the sitting's to approve, and
the fifteen pairs are the owner's to name for retirement, or the named delegate's. Filing
this note retires no pair, starts no run and puts no edit of a hashed frozen path on a
pushed tip.

## Answer, added on 2026-12-28

Entry Q622 of 2026-12-28, the answer of the sitting on the exact diff, ruled at 00:20Z and
again at 01:08Z of that day, given in the owner's place under the authority that
`chaos/loop/stops/closed-owner-admits-no-fill.md` states under "The authority". The
session that wrote this section read the answer as it was given to it with its task. Its
words:

> The exact diff 12d9b825f2e476785a98ae0dd8a329197d2f3f9308f26e000eb4234110b017e6 over the
> 64 frozen paths goes to main as it stands, and the fifteen pairs of record with their 34
> receipts leave in the one commit that adds all fifteen replacements.

That is option 1. The pairs of record are the fifteen pairs that end `-1227b`, with their
34 receipts: ahead of the make this branch joined a change that lands before it, whose
make replaced each `-1227` pair of the table under "What the change makes stale" with the
pair of its own name that ends `-1227b`. The answer names no other pair. The digest is the
SHA-256 of `git diff --full-index` over the 64 entries of `frozen_paths`, in the order of
`chaos/project.yaml`, from the commit `75dd3bfbf8798b993767dcf1d597a77b13b1dbf6`, which
joins `main` at `ea11eb527ff0220b216d9dd6a609bad1ac55b85e` with the two changes that land
ahead of this one, to the commit `82ffe694b54590464b3acc7fed29b0ebee71b1dc` of this
branch. It was read again on 2026-12-28 at that commit, on an aarch64 Linux host, and is
the digest the answer names.
