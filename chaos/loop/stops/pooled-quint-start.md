# Stop: the pooled Quint start changes four frozen files, and the twelve runs of record go stale

Receipts of record on `main`, read at `bd90b9baa1c65934092fc076b53b3d11df1aeeec` on
2026-12-15. Request: name the run and receipt pairs a session may retire, twelve pairs
with 28 receipts, for one make of those runs under new run ids behind the sitting that
approves the change's diff. The session that implements the change `pooled-quint-start`
wrote this note ahead of the commit that holds the change, as step 1 of "When the
receipts of record are made again" of `docs/agents/chaos.md` asks. A later session of the
same change extended the list below from three files to four and restated what each file
holds, in the commit that adds the fourth.

## The change

Four files that `frozen_paths` of `chaos/project.yaml` lists change, and no other
frozen path:

- `crates/kestrike-tools/src/fixtures/quint.rs`, in code and in doc comments. The start
  of a pooled fixture writer's job (`run_with_limit`) takes a bare `--quint` name and
  finds it by the search the serial writer's start (`run`) uses: the shared search under
  `Overlong::Skipped`, by a real start of each candidate in the job's trace directory.
  On Linux a job with a limit leads a process group of its own and starts on a thread
  of its own. The start has the limit to return, and the pool ends the child of a start
  that is still out through a process descriptor (`launched`). The run has the limit
  from the start's return; the pool reads the leader without reaping it, and when the
  limit passes, or when the writer records SIGINT, SIGTERM or SIGHUP, it stops the
  job's group through `stop_opened` and reaps its leader within ten seconds (`led`,
  `watched`, `stopped`). The serial start's poll (`observed`) takes one more read behind
  its limit. The doc comment of `run` states the one search rule of both writers.
- `crates/kestrike-tools/src/process.rs`, in one new function, one changed private
  function, one visibility and two paragraphs of the module comment. `spawned_hooked`
  makes the one start of `spawned`'s hook path on every host, for a caller whose
  settings register a `pre_exec` hook, and returns each refusal of
  `refuse_ignored_sigchld` ahead of its fork. `started_by` takes its read of SIGCHLD's
  action as a parameter; `spawned` passes a read that refuses an ignored SIGCHLD alone,
  so its starts are as they were. `stop_opened` becomes visible to the crate.
- `crates/kestrike-tools/src/paths.rs`, by the removal of `executable`, whose one caller
  was the pool's lookup that the change removes.
- `crates/kestrike-tools/src/fixtures/write.rs`, in the doc comment of `Model::limit`
  alone, which states what a limit means for a serial and for a pooled writer.

Outside the frozen paths the change edits the pool (`fixtures/pooled.rs`), its cases and
recorded rows, the cases of the serial start and of the shared start, the cases of the
fixture writers' commands, `docs/DECISIONS.md` and `docs/agents/tools.md`. The chaos
tools call `fixtures::close` alone of the fixtures module, and call neither the pooled
start, nor `spawned_hooked`, nor `stop_opened`, nor `executable`. No ledger row,
scenario row, status, judge rule, harness step, run, receipt or claim changes, and under
`chaos/` this note is the one file of the change.

## What the change makes stale

The build script's `CHAOS_FILES` names the four files, and each chaos judge's and the
harness's build digest covers them, so on a tree that holds the change every run
receipt reads `stale-receipt`: the 28 receipts of the twelve runs `upload-live-1213c`,
`upload-corrupted-1213c`, `cluster-live-1213c`, `cluster-stale-read-1213c`,
`record-upload-1-1213c`, `record-upload-2-1213c`, `record-cluster-1-1213c`,
`record-cluster-2-1213c`, `reach-live-1213c`, `reach-control-1213c`, `ordering-live-1213c`
and `ordering-premise-unmet-1213c`. The five fence receipts under
`chaos/receipts/fences/` bind no build digest and stay as they read.

Read once on an aarch64 Linux worker. On `bd90b9baa1c6` the contract check exits 1 with
3 lines: `stale-probe` of `ks-no-workflow-file-push`, and `witness-missing` and
`control-missing` of `ks-no-fill-admitted-after-close`. On the same tree with the change
it exits 1 with 39 lines, those 3 and 36 more: 28 `stale-receipt`, and `witness-missing`
and `control-missing` for each of `ks-get-not-older-than-collected`,
`ks-bound-record-passes-its-checks`, `ks-required-events-reached` and
`ks-ordering-controls-caught`, whose live and control receipts are among the stale ones.
The pull request that carries the change reads the lines again at its head.

## The route

An edit under `frozen_paths` waits for a sitting of three judges, of two model families
or more, that approves its exact diff by name under the vote rule of the entry of
2026-12-10 under "Guidance" in `docs/DECISIONS.md`. The lead of the ticket then marks
the pull request ready and the driver merges it by hand, behind the driver's gate on
`main`'s tip and a passing secret scan of the pull request's exact head
(`chaos/approval-policy.md`, "Stops for the owner"). The full commit id of that merge is
the next freeze. No run starts from the changed tree before the sitting has approved.

The change `writer-bounded-reads` waits on the same route and makes the same twelve runs
stale. It edits the doc comment of `run` in `fixtures/quint.rs` and comments of
`process.rs`, so the two diffs meet in those two files, and the one that lands second
takes the other's text into its own.

## Options

1. **The change lands behind its sitting, and the twelve runs are made again once.** The
   twelve runs are made again under new run ids on one base archive built at the remake's
   head, beside the ordering control's separately modified archive and the reach
   control's separately modified `campaign` binary, in the one make that also serves the
   change `writer-bounded-reads`, and the
   twelve pairs above leave the tree in the commit that adds their replacements. Each
   remade receipt is read against the verdict of the receipt it replaces. Undo: revert
   the merge, which makes every receipt written under the changed build stale in turn,
   and restore the retired pairs from the commit before their removal.
2. **The change waits, and nothing goes stale.** A pooled writer keeps its own lookup of
   a bare Quint name, which starts another program than the serial writer's search under
   some `PATH` values or fails where that search starts one, and at a job's limit the
   writer keeps ending its direct child alone, so the descendants of a wrapper outlive
   the reported timeout. Undo: nothing to undo.

## Recommendation

Option 1. Both writers then find Quint by one rule, and a job's limit ends every process
of the job's group. The remake the change needs is the one make that the change
`writer-bounded-reads` needs as well. The diff is the sitting's to approve, and the
twelve pairs are the owner's to name for retirement, or the named delegate's. Filing
this note retires no pair, starts no run and lets no session edit a frozen path on a
pushed tip.
