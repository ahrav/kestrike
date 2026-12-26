# Stop: the writer's bounded reads and the start texts change three frozen files, and the twelve runs of record go stale

Receipts of record on `main`, read at `99b11b6fbe9dfea7ee2962829ca868d2a05b0dc3` on
2026-12-15. Request: name the run and receipt pairs a session may retire, twelve pairs
with 28 receipts, for one make of those runs under new run ids behind the sitting that
approves the change's diff. The session that implements the change
`writer-bounded-reads` wrote this note ahead of the commit that holds the change, as
step 1 of "When the receipts of record are made again" of `docs/agents/chaos.md` asks.
The commits that make the receipts stale stand on the change's branch ahead of the
answer under the ruling of the ticket's lead that the change is built and reviewed
before the answer, so that the diff the sitting reads exists; the pull request stays out
of every landing, no pair is retired and no run starts from the changed tree until the
answer stands.

## The change

Three files that `frozen_paths` of `chaos/project.yaml` lists change, and no other
frozen path:

- `crates/kestrike-tools/src/process.rs`, in comments alone. The module comment names
  every tool that installs the signal handlers, `tla-check`, `reproduce-test`,
  `lane-supervise` and `chaos-run-scenario` among them, and names their own polls among
  the waits that check the record. The docs of `candidates`, `tried` and `spawned` state
  the result of each rule for overlong `PATH` entries, `Overlong::Refused` and
  `Overlong::Skipped`.
- `crates/kestrike-tools/src/fixtures/quint.rs`, in the doc comment of `run` alone. It
  states that the start `run` takes skips each overlong `PATH` entry. It states that
  `run_with_limit`, whose sealed start registers `exec_last`, refuses a bare name with
  `InvalidInput` where an overlong entry stands ahead of the last, and that the pool
  hands that start a path its lookup resolved with each overlong entry skipped.
- `crates/kestrike-tools/src/fixtures/write.rs`, in code. The writer's read of the model
  and of each trace opens the file with `O_NONBLOCK`, `O_NOFOLLOW` and `O_NOCTTY`,
  refuses an entry that is no regular file before it reads, and accepts a read whose
  byte count equals the size that the opened file reported before the read, under a
  bound of 64 MiB that the module states: a FIFO at a trace path is refused with no
  block, a symbolic link fails the open, and a file past the bound, or one whose read
  returns more or fewer bytes than that size, is refused. `drained` keeps its contract
  for its other callers.

Outside the frozen paths, the cases of the writer's reads
(`crates/kestrike-tools/src/fixtures_tests.rs`) and the doc comment of one case of the
pool's lookup (`crates/kestrike-tools/src/fixtures/pooled_tests.rs`) change. No ledger
row, scenario row, status, judge rule, harness step, run, receipt or claim changes, and
under `chaos/` this note is the one new file.

## What the change makes stale

The build script's `CHAOS_FILES` names the three files, and each chaos judge's and the
harness's build digest covers them, so on a tree that holds the change every run
receipt reads `stale-receipt`: the 28 receipts of the twelve runs `upload-live-1213c`,
`upload-corrupted-1213c`, `cluster-live-1213c`, `cluster-stale-read-1213c`,
`record-upload-1-1213c`, `record-upload-2-1213c`, `record-cluster-1-1213c`,
`record-cluster-2-1213c`, `reach-live-1213c`, `reach-control-1213c`, `ordering-live-1213c`
and `ordering-premise-unmet-1213c`. The five fence receipts under
`chaos/receipts/fences/` bind no build digest and stay as they read.

Read once on an aarch64 Linux worker, on `99b11b6fbe9d` with one byte added to
`process.rs` and nothing else: the contract check exits 1 with 39 lines, the 3 that the
tree prints without the change (`stale-probe` of `ks-no-workflow-file-push`, and
`witness-missing` and `control-missing` of `ks-no-fill-admitted-after-close`) and 36
more: 28 `stale-receipt`, and `witness-missing` and `control-missing` for each of
`ks-get-not-older-than-collected`, `ks-bound-record-passes-its-checks`,
`ks-required-events-reached` and `ks-ordering-controls-caught`, whose live and control
receipts are among the stale ones. The receipt replay exits 1 with 28 lines, and each
names `key.judge` alone as the field that differs. The digests cover the files' bytes,
so the change itself gives the same lines; the pull request that carries the change
reads them again at its head.

## The route

An edit under `frozen_paths` waits for a sitting of three judges, of two model families
or more, that approves its exact diff by name under the vote rule of the entry of
2026-12-10 under "Guidance" in `docs/DECISIONS.md`. The sitting reads this change's diff
joined with the diffs of two other changes to frozen paths: the launcher change that
reads the toolchain pin by bytes and starts its build in a clean child, and the change
of the chaos judges' and contract's texts. The lead of the ticket then marks the pull
request ready and the driver merges it by hand, behind the driver's gate on `main`'s tip
and a passing secret scan of the pull request's exact head (`chaos/approval-policy.md`,
"Stops for the owner"). The full commit id of that merge is the next freeze. No run
starts from the changed tree before the sitting has approved.

## Options

1. **The change lands behind its sitting, and the twelve runs are made again once.**
   The twelve runs are made again under new run ids on one base archive built at the
   remake's head, beside the ordering control's separately modified archive and the
   reach control's separately modified `campaign` binary, in the one make that also
   serves the other two changes of the sitting
   and the freeze of cells-start-scan-parses, and the twelve pairs above leave the tree
   in the commit that adds their replacements. Each remade receipt is read against the
   verdict of the receipt it replaces. Undo: revert the merge. The revert is itself an
   edit under `frozen_paths` and takes its own sitting, ready mark, hand merge and
   freeze, and it makes every receipt written under the changed build stale in turn.
   The retired pairs can be restored from the commit before their removal, and they
   count again only on a tree whose digest inputs equal those they bind; where the
   launcher change or the change of the chaos texts stays on `main` after the revert,
   neither set binds the tree, and the twelve runs are made again under a retirement
   that the owner or the delegate names.
2. **The change waits, and nothing goes stale.** The doc of `quint::run` keeps a refusal
   that the start it takes does not make, the module comment of `process.rs` keeps its
   list without four of the tools that install the handlers, and a FIFO at a trace path
   or a model path keeps the writer blocked at the open. Undo: nothing to undo.

## Recommendation

Option 1. The doc texts then state what the code does, and the writer's reads refuse a
FIFO with no block, a symbolic link, a file past the bound and a file whose read
returns more or fewer bytes than the size the opened file reported before the read. The
remake the change needs is the one make that the other two changes of the sitting need
as well. The diff is the sitting's to approve, and the twelve pairs are the owner's to
name for retirement, or the named delegate's. Filing this note retires no pair, starts
no run and lets no session edit a frozen path.
