# Stop: one codec for a child's own process descriptor changes four frozen files, and the fifteen runs of record go stale

Receipts of record, read at `928c3a5d1a58` on 2027-01-02. Request: approve one exact diff
by name, and name the run and receipt pairs a session may retire, fifteen pairs with 34
receipts, for one make of those runs under new run ids. This note stands ahead of the
commit that holds the change, as step 1 of "When the receipts of record are made again" of
`docs/agents/chaos.md` asks, at a tip that holds no line of the change.

## The change

The diff has the SHA-256
`d22e3b6b095648c0ecfc574b128f2d2c13bdf2391d482a93306e51535d3dc88a`. It is a patch file and
no commit. It applies to `928c3a5d1a58`.

The tools crate holds two hand-written codecs for one message: a child opens a process
descriptor on itself ahead of its program and sends it to its parent over a socket. One
stands in `process.rs` and serves the pooled start of a Quint fixture. The other stands in
the launcher's cases. The diff leaves one, in a file that both build.

| Row | Frozen file | What changes |
| --- | --- | --- |
| 1 | `crates/kestrike-tools/src/process.rs` | `sent_own`, the body of `received` and their constant leave. The file declares the new private module `own_handle`, and `received` calls its receipt with a peek and returns the cause where it gives no descriptor |
| 2 | `crates/kestrike-tools/src/fixtures/quint.rs` | `launched` registers the one hook in place of its own, and its two reads take the result with a cause. No printed sentence changes |
| 3 | `crates/kestrike-tools/build.rs` | `CHAOS_FILES` names the new file |
| 4 | `chaos/project.yaml` | `frozen_paths` names the new file |

The new file is `crates/kestrike-tools/src/process/own_handle.rs`. `process.rs` declares it,
so the chaos tools reach it, and the cases
`judge_digests::the_chaos_judges_hash_what_the_chaos_tools_reach` and
`judge_digests::the_frozen_paths_cover_each_hashed_file_of_the_chaos_judges` ask for rows 3
and 4.

Outside the frozen files the diff edits the cases of `process` and of the launcher, one
word of `docs/agents/tools.md`, and adds one entry under `docs/decisions/`.

One behavior of a tool changes. A pooled start of Quint under a limit whose child can open
no process descriptor on itself fails with the kernel's error, where it ran Quint with a
child that its cut could not end.

The chaos tools call `fixtures::close` alone of the fixtures module, and call neither the
pooled start nor either half of the message. No ledger row, scenario row, status, judge
rule, harness step, threshold, run, receipt or claim changes with the diff.

## What the change makes stale

`CHAOS_FILES` names `build.rs`, `src/process.rs` and `src/fixtures/quint.rs`, and with the
diff the new file too. The build digest of each chaos judge and of the harness covers them,
so on a tree that holds the change every run receipt reads `stale-receipt`: the 34 receipts
of the fifteen runs.

| Run | Receipts |
| --- | --- |
| `upload-live-1230` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `upload-corrupted-1230` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `cluster-live-1230` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `cluster-stale-read-1230` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `record-upload-1-1230` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `record-upload-2-1230` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `record-cluster-1-1230` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `record-cluster-2-1230` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `reach-live-1230` | `ks-reach-required-events`, `ks-required-events-reached` |
| `reach-control-1230` | `ks-reach-required-events`, `ks-required-events-reached` |
| `ordering-live-1230` | `ks-ordering-controls-caught`, `ks-ordering-figure` |
| `ordering-premise-unmet-1230` | `ks-ordering-controls-caught`, `ks-ordering-figure` |
| `closed-owner-live-1-1230` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |
| `closed-owner-live-2-1230` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |
| `closed-owner-open-fill-1230` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |

The five fence receipts under `chaos/receipts/fences/` bind no build digest and stay as
they read.

Read once on an aarch64 Linux worker. On `928c3a5d1a58` the contract check with
`--check-claim` exits 0 with no line. On the same tree with the diff it exits 1 with 45
lines: 34 `stale-receipt`, `witness-missing` and `control-missing` for each of
`ks-get-not-older-than-collected`, `ks-bound-record-passes-its-checks`,
`ks-no-fill-admitted-after-close`, `ks-required-events-reached` and
`ks-ordering-controls-caught`, and `claim-not-compared`. There the receipt replay, which
runs each judge again on the evidence of record, exits 1 with 34 lines, and each names
`key.judge`, the judge's build, as the one member that differs: under the diff each judge
gives the verdict of its receipt.

## The route

An edit under `frozen_paths` waits for a sitting of three judges, of two model families or
more, that approves its exact diff by name (`chaos/approval-policy.md`, "Stops for the
owner"). No run starts from the changed tree before the sitting has approved, and no tip
that holds a stale receipt is pushed.

## Options

1. **The diff lands behind its sitting, and the fifteen runs are made again once.** They are
   made under new run ids on one archive built at a head that holds the change, behind the
   session fence check, and the fifteen pairs above leave the tree in the commit that adds
   their replacements. Each remade receipt is read against the verdict of the receipt it
   replaces. A verdict that differs stops the retirement and goes back to the sitting. Undo:
   revert the merge, which makes every receipt written under the changed build stale in
   turn, and restore the retired pairs from the commit before their removal.
2. **The change waits for the next change of the frozen files,** and one make of the runs
   serves both. Until then the crate keeps two codecs, and a fix to one does not reach the
   other. Undo: nothing to undo.

## Recommendation

Option 2 where another change of the frozen files is under way, and option 1 otherwise. The
change repairs no wrong output of a tool, so it can wait for a make that comes anyway. The
diff is the sitting's to approve, and the fifteen pairs are the owner's to name for
retirement, or the named delegate's. Filing this note retires no pair, starts no run and
puts no edit of a hashed frozen path on a pushed tip.
