# Stop: the pre-push tool's further bound changes three frozen files, and the fifteen runs of record go stale

Receipts of record on `main`, read at `2b411013037919efb4a5b1d3e2f3e6cbaad3ecc6` on
2026-12-21. Request: name the run and receipt pairs a session may retire, fifteen pairs
with 34 receipts, for one make of those runs under new run ids behind the sitting that
approves the change's diff. The session that implements the change
`pre-push-base-tip-bound` wrote this note ahead of the commit that holds the change, as
step 1 of "When the receipts of record are made again" of `docs/agents/chaos.md` asks.
That step also asks for a tip that passes the contract check, and this tip does not pass
it: the check exits 1 on it with the one line that this note reads on `2b4110130379`
below, `stale-probe` of `ks-no-workflow-file-push`, and with no line beside it.
The tip that holds this note holds no line of the change. The session extended the list below
from two files to three, with `hook/mod.rs`, in a second commit that holds the note alone, once
the change's review asked that the module's comment state where the two new reads start.

## The change

Three files that `frozen_paths` of `chaos/project.yaml` lists change, all in the hook's
directory:

- `crates/kestrike-tools/src/hook/reads.rs`, in `sent_commits` and in new functions
  beside it. Today a ref line's sent commits are bounded by the line's remote commit,
  where this clone holds it, and, in a clone whose `origin` names this repository, by the
  object of `refs/remotes/origin/main`; a line that takes the push past `SENT_LIMIT`, 200
  commits, is refused. With the change, such a line asks once for one further bound, the
  base tip of the open pull request of the line's destination branch, and its range and
  the push's distinct commits are counted again with that tip beside the two standing
  bounds. The new function `base_tip` makes the two reads that give the tip, each through
  the library's bounded start under a deadline and a byte bound: the code host's listing
  of the open pull requests of that branch, and `git ls-remote` of the push's own
  location for the listed base ref. A read counts only where it ends with success inside
  its bounds and answers whole in its closed form, and the tip counts only where this
  clone holds it as a commit. An absent, an ambiguous, a stale and an unverified base give
  no bound, and the line is refused with the sentence it has today.
- `crates/kestrike-tools/src/hook/plan.rs`, in `Plan`, a new method `Plan::at` and
  `Plan::line`. The plan keeps the push's location, which the hook hands the tool as Git's
  second argument and the tool hands the plan through `at`, and `line` hands `sent_commits`
  the remote's name, that location and the line's destination ref.
- `crates/kestrike-tools/src/hook/mod.rs`, in one sentence of the module's comment alone: every
  Git read of the clone starts in the push's environment, and the two bounded reads of a line's
  further bound start in the tool's own. No code of the file changes.

Where the sitting's diff also carries the one doc comment of
`crates/kestrike-tools/src/fixtures/quint.rs` that states the limit of the fixtures'
launch, that file is a fourth frozen path of the same digest and the same make; whether it
does is settled ahead of the exact diff, and the pull request says which.

Outside the frozen paths the change edits `.githooks/pre-push`, which hands the tool the
push's location, the tool's root under `crates/kestrike-tools/src/tools/pre_push_checks/`,
the cases under `crates/kestrike-tools/tests/pre_push_checks/`, and the two files that
hold the hook's entry by its text, `crates/kestrike-tools/tests/no_python/entries.rs` and
`crates/kestrike-tools/tests/agent_hooks.rs`. Of the hook's module the files of the chaos
tools' digest use `short` alone, in `red_green/tree.rs`; no chaos tool calls `Plan` or
`sent_commits`. No ledger row, scenario row, status, judge rule, harness step, run,
receipt or claim changes, and under `chaos/` this note is the one file of the change
until the make.

## What the change makes stale

The build script's `CHAOS_FILES` names the three files, and each chaos judge's and the
harness's build digest covers them, so on a tree that holds the change every run receipt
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

Read once on an aarch64 Linux worker. On `2b4110130379` the contract check exits 1 with
one line, `stale-probe` of `ks-no-workflow-file-push`. On the same tree with one changed
byte in `hook/reads.rs`, in a scratch tree that was removed after the read, it exits 1
with 45 lines, that one and 44 more: 34 `stale-receipt`, and `witness-missing` and
`control-missing` for each of `ks-get-not-older-than-collected`,
`ks-bound-record-passes-its-checks`, `ks-no-fill-admitted-after-close`,
`ks-required-events-reached` and `ks-ordering-controls-caught`, whose live and control
receipts are among the stale ones. The pull request that carries the change reads the
lines again at its head.

## The route

An edit under `frozen_paths` waits for a sitting of three judges, of two model families
or more, that approves its exact diff by name under the vote rule of the entry of
2026-12-10 under "Guidance" in `docs/DECISIONS.md`. The lead of the ticket then marks the
pull request ready and the driver merges it by hand, behind the driver's gate on `main`'s
tip and a passing secret scan of the pull request's exact head
(`chaos/approval-policy.md`, "Stops for the owner"). The full commit id of that merge is
the next freeze. No run starts from the changed tree before the sitting has approved, and
no tip that holds a stale receipt is pushed.

## Options

1. **The change lands behind its sitting, and the fifteen runs are made again once.** The
   session of the change makes the fifteen runs again under new run ids on one archive
   built at its branch's head, behind the session fence check, and the fifteen pairs above
   leave the tree in the commit that adds their replacements. Each remade receipt is read
   against the verdict of the receipt it replaces. Undo: revert the merge, which makes
   every receipt written under the changed build stale in turn, and restore the retired
   pairs from the commit before their removal.
2. **The change waits, and nothing goes stale.** A head that merged its pull request's
   base stays refused by the count where the merge takes the push past 200 commits that
   neither of today's two bounds reaches, the line's remote commit and `main`, although
   the destination holds every commit the base's tip reaches; its author pushes the range
   in parts or waits for the base to land, and a merge that leaves the push at 200 such
   commits or fewer passes the count as it does today. Undo: nothing to undo.

## Recommendation

Option 1. The count then leaves out what the destination itself lists as held, by a tip
read at the push's own location, and every other push, line and refusal stays as it is.
The diff is the sitting's to approve, and the fifteen pairs are the owner's to name for
retirement, or the named delegate's. Filing this
note retires no pair, starts no run and lets no session edit a frozen path on a pushed
tip.

## Answer

Option 2, on 21 December 2026: the change waits, and nothing goes stale. The exact diff
of the three frozen files was put to a sitting of three judges under the vote rule of the
entry of 2026-12-10 under "Guidance" in `docs/DECISIONS.md`, and it was not approved: a
finding that names a wrong result on a stated input blocks a change by that rule. No line
of the change lands with this note. On the tip that lands it, the three files, the tool's
root under `crates/kestrike-tools/src/tools/pre_push_checks/`, its cases and
`.githooks/pre-push` read as `main` has them. No run is made again and no pair is retired:
the fifteen runs above and their 34 receipts stay the runs of record. A head that merged
its pull request's base stays refused by the count where the merge takes the push past 200
commits that neither of today's two bounds reaches, the line's remote commit and `main`;
its author pushes the range in parts or waits for the base to land, and a merge that
leaves the push at 200 such commits or fewer passes the count as it does today.
A later change that brings the further bound writes a stop note of its own ahead of its
commit.
