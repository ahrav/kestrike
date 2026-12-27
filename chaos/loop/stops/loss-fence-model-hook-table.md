# Stop: three rows for the loss fence model change the frozen hook table, and the fifteen runs of record go stale

Receipts of record, read at `835296da53ba8d47bbed7c733e5966d89397da33` on 2026-12-24, a
tree whose frozen paths and `chaos/` hold the bytes of `main` at
`16a7068816f416a9522e89bac1b0220b68bb2e51`. Request: name the run and receipt pairs a
session may retire, fifteen pairs with 34 receipts, for one make of those runs under new
run ids behind the sitting that approves the change's diff. This note stands ahead of the
commit that holds the change, as step 1 of "When the receipts of record are made again" of
`docs/agents/chaos.md` asks. That step also asks for a tip that passes the contract check,
and this tip does not pass it: the check exits 1 with one line, `stale-probe` of
`ks-no-workflow-file-push`, whose row and receipt are those of `main`, and no other. The
tip that holds this note holds no line of the change.

## The change

One file that `frozen_paths` of `chaos/project.yaml` lists changes,
`crates/kestrike-tools/src/hook/table.rs`, and no other frozen path. `TLA_CHECK_READS`
gains three names behind `tla/LifecycleMC.tla`, `tla/LossFence.cfg`, `tla/LossFence.tla`
and `tla/LossFenceMC.tla`, and its length goes from 15 to 18. The pre-push hook then runs
the TLC runner's and judge's cases for a push that changes one of the three files, as it
does for the twelve files of the four other models. No other line of the file changes.

`git diff --full-index` over the 64 entries of `frozen_paths` gives the change as one file
of two hunks, with SHA-256
`68924d23551134181459a9d4b19537a7c88b3e6a87b263d507a6dcf6179b0277`. The file goes from blob
`c6e20ae27e75a6a7a4b32a9411caa601c45a7fc3` to blob
`74fc4fde80a148b4ebc46b7989de7dc15ae8babd`.

The tree holds the three model files, and the case
`pre_push_checks::functions::a_tlc_library_input_runs_its_cases_at_a_tip_that_holds_them`
compares the table with the files under `tla/`, so it fails on this tip and passes with
the change.

Outside the frozen paths the change edits the sentences of `docs/agents/ci.md` that count
the model files and base configurations of that row. No ledger row, scenario row, status,
judge rule, harness step or claim changes.

## What the change makes stale

`CHAOS_FILES` of `crates/kestrike-tools/build.rs` names the file, so the build digest of
the chaos judges and the one of the harness both go from
`91803d2351d9ff620c8eff6474d70e7746549555bf54760d8e22e19af4e01177` to
`7da2dd993bf785379ae8c6176ad59fc1ad1396b1a5d8a16fb1ac990081037480`, and every run receipt
reads `stale-receipt`: the 34 receipts of the fifteen runs.

| Run | Receipts |
| --- | --- |
| `upload-live-1217b` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `upload-corrupted-1217b` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `cluster-live-1217b` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `cluster-stale-read-1217b` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `record-upload-1-1217b` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `record-upload-2-1217b` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `record-cluster-1-1217b` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `record-cluster-2-1217b` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `reach-live-1217b` | `ks-reach-required-events`, `ks-required-events-reached` |
| `reach-control-1217b` | `ks-reach-required-events`, `ks-required-events-reached` |
| `ordering-live-1217b` | `ks-ordering-controls-caught`, `ks-ordering-figure` |
| `ordering-premise-unmet-1217b` | `ks-ordering-controls-caught`, `ks-ordering-figure` |
| `closed-owner-live-1-1217b` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |
| `closed-owner-live-2-1217b` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |
| `closed-owner-open-fill-1217b` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |

The five fence receipts under `chaos/receipts/fences/` bind no build digest and stay as
they read.

Read once each on an aarch64 Linux worker, with the change in a scratch tree that no
commit holds. The contract check exits 1 with 45 lines, the one line of this tip and 44
more: 34 `stale-receipt`, and `witness-missing` and `control-missing` for each of
`ks-get-not-older-than-collected`, `ks-bound-record-passes-its-checks`,
`ks-no-fill-admitted-after-close`, `ks-required-events-reached` and
`ks-ordering-controls-caught`, whose live and control receipts are among the stale ones.
The receipt replay exits 0 on this tip's tree with no line, and with the change it exits 1
with 34 lines, each of which names `key.judge` alone as the field that differs.

## Why the judges alone are not enough

A receipt names two digests, the judge's and the one of the harness that made the run,
which the harness wrote into the run's `run.json`. In a scratch copy of the changed tree
that no commit holds, each of the 34 rows was judged again on the stored evidence. Every
verdict equals the one of the receipt it stood in for, and the receipt replay then exits 0.
The contract check still exits 1 with 45 lines, 34 of them `stale-receipt`, each now with
the words "chaos-run-scenario differs from the build that produced it". So the fifteen runs
themselves are made again, as "When the receipts of record are made again" states for a
change to a file that a chaos tool's build digest covers.

## The route

An edit under `frozen_paths` waits for a sitting of three judges, of two model families
or more, that approves its exact diff by name under the vote rule of the entry of
2026-12-10 under "Guidance" in `docs/DECISIONS.md`. The driver merges it by hand, behind
the driver's gate on `main`'s tip and a passing secret scan of the exact head
(`chaos/approval-policy.md`, "Stops for the owner"). The full commit id of that merge is
the next freeze. No run starts from the changed tree before the sitting has approved and
the fences are checked on the worker that makes the runs, as "Run a scenario" of the guide
asks, and no tip that holds a stale receipt is pushed.

## Options

1. **The change lands behind its sitting, and the fifteen runs are made again once.** The
   runs are made under new run ids on one archive built at the branch's head, behind the
   session fence check, and the fifteen pairs above leave the tree in the commit that adds
   their replacements. Each remade receipt is read against the verdict of the receipt it
   replaces. Undo: revert the merge, which is an edit under `frozen_paths` of its own and
   makes every receipt written under the changed build stale in turn, and restore the
   retired pairs from the commit before their removal.
2. **The change waits, and nothing goes stale.** The model's three files stay out of the
   hook's table, a push that changes one of them starts no TLC case through that table, and
   the case named above fails on every tree that holds the model, so the model waits as
   well. Undo: nothing to undo.

## Recommendation

Option 1. The table then names every model file under `tla/`, and the model can land with
its case passing. The diff is the sitting's to approve, and the fifteen pairs are the
owner's to name for retirement, or the named delegate's. Filing this note retires no pair,
starts no run and lets no session edit a frozen path on a pushed tip.
