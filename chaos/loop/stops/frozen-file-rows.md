# Stop: eight rows on frozen files, and the fifteen runs of record go stale

Receipts of record, read at `958c9315b16c` on 2026-12-27.
Request: name the run and receipt pairs a session may retire, fifteen pairs with 34
receipts, for one make of those runs under new run ids behind the sitting that approves
the change's diff. This note stands ahead of the commits that hold the change, as step 1
of "When the receipts of record are made again" of `docs/agents/chaos.md` asks, at a tip
that holds no line of the change.

## The change

Eight rows, each in a file that `frozen_paths` of `chaos/project.yaml` lists or in a text
of `chaos/`. Each path that names no directory of the repository's top stands under
`crates/kestrike-tools/src/`.

| Row | File | What changes |
| --- | --- | --- |
| 1 | `chaos_harness/files.rs`, `chaos_harness/sweep.rs` | The copy of a refused sweep's standard error, `sweep-refusal.txt`, is redacted whole and cut to its last 2,000 code points behind the redaction, where it was cut first. The read keeps its bound of 8,000 bytes. From a stream longer than the bound the copy takes the text behind the read's first line feed, so it holds whole lines, and where that leaves nothing it holds `unreadable: the last 8000 bytes hold no whole line` |
| 2 | `hook/guard.rs` | `unhosted`, the one function that redacts that copy, applies each rule the record guard reads a record with: the pattern for an absolute path and a user's number as before, the user keys (`uid`, `euid`, `gid`, `egid`, `user`) in the spelling of a JSON pair, and the account number, for which it writes `<account>`. The guard's `account_number` and `unhosted` share one finder, `account` |
| 3 | `process.rs` | `pidfd` owns a returned descriptor 0 where the record `/proc/self/fdinfo/0` holds one `Pid:` line with the process's id, and refuses every other returned 0 and leaves it open, as it refused each returned 0 before |
| 4 | `scripts/tool.sh` | `--fresh-build` refuses a directory whose path holds `{` or `}`, which Cargo reads as a template of its build directory |
| 5 | `crates/kestrike-tools/Cargo.toml` | The features `perf-dfa` and `perf-onepass` of `regex`; `Cargo.lock` keeps its bytes. With them the header search of `control_text/declarations.rs` (`pieces`, `first_at` and `matches`), a file outside the frozen paths, leaves with its three cases, since the measured figure holds within a tenth without it. One pattern of `verify_receipts/regression.rs`, also outside the frozen paths, leaves its bound of 200 characters a name to code, since `regex` refused to compile it with `perf-dfa` |
| 6 | `fixtures/quint.rs` | Behind a refused stop, `stopped` sends SIGKILL to the leader's group only where the read of the leader by its id answers running or ended; behind a failed read it sends none and returns the stop's error |
| 7 | `chaos/project.yaml` | One item of `trusted_base` on unfenced reach calls the campaign's credential "the credential of the gh configuration that the probes ran under, made for them", where it read "the credential that gh had stored on the worker"; `chaos/READINESS.md` holds the same words |
| 8 | `chaos/interview.md` | The row of the numbers table on `ks-escape-2075` states 500 passes of the history and 500 of its twin, and 500 caught runs counted while the worker's listing declared the history's violation, as `trusted_base` states them |

Outside the frozen paths the change holds the cases of rows 1 to 4 and 6
(`hook_tests.rs`, `process_tests.rs`, `fixtures/pooled_tests.rs` and
`crates/kestrike-tools/tests/launcher.rs`), the sentence and the row of
`docs/agents/tools.md` on the launcher's new refusal, the removal of the header search
with row 5 (`control_text/declarations.rs`, and the visibility that two test helpers of
`rust_tokens.rs` and `rust_tokens_tests.rs` had for its cases), the pattern of a test ID
in `verify_receipts/regression.rs` with its case, and five entries of
`docs/DECISIONS.md`: one for rows 1 and 2 together, one each for rows 3, 4 and 6, and
one with the figures of row 5. The case of row 1 stands in
`chaos_harness/sweep_tests.rs`, a frozen file that the build script leaves out of each
digest by its name.

Of the functions the rows change, the chaos tools call three. The harness writes the
copy of a refused sweep's standard error, for a sweep that exits other than 0, 1, 3 and
4. `started` of `chaos_harness/stopper.rs` opens the process descriptor of each campaign
command through `process::pidfd`, and the contract check reaches it for each Git child:
`identified` of `git.rs` opens it under `git::communicated`, and `named` there leaves a
returned 0 open and takes no identity from it, as before. Every chaos tool starts through the launcher, and none
passes `--fresh-build` a path with a brace. The chaos tools call `fixtures::close` alone
of the fixtures module. Every pattern of the tools crate runs in `regex`, whose two
features choose the engine a search runs in and change no match.

No ledger row, scenario row, status, judge rule, check, control, threshold, run or
receipt changes. Of the harness's steps the copy of a refused sweep's standard error
changes alone.

## What the change makes stale

Among the files the change edits, the build script's `CHAOS_FILES` names the package's
`Cargo.toml`, `src/hook/guard.rs`, `src/process.rs` and `src/fixtures/quint.rs`,
`CHAOS_DIRECTORIES` names `src/chaos_harness`, and `CHAOS_INPUTS` names
`scripts/tool.sh`. Each chaos judge's and the harness's build digest covers them, so on
a tree that holds the change every run receipt reads `stale-receipt`: the 34 receipts
of the fifteen runs.

| Run | Receipts |
| --- | --- |
| `upload-live-1226` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `upload-corrupted-1226` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `cluster-live-1226` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `cluster-stale-read-1226` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `record-upload-1-1226` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `record-upload-2-1226` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `record-cluster-1-1226` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `record-cluster-2-1226` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `reach-live-1226` | `ks-reach-required-events`, `ks-required-events-reached` |
| `reach-control-1226` | `ks-reach-required-events`, `ks-required-events-reached` |
| `ordering-live-1226` | `ks-ordering-controls-caught`, `ks-ordering-figure` |
| `ordering-premise-unmet-1226` | `ks-ordering-controls-caught`, `ks-ordering-figure` |
| `closed-owner-live-1-1226` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |
| `closed-owner-live-2-1226` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |
| `closed-owner-open-fill-1226` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |

The five fence receipts under `chaos/receipts/fences/` bind no build digest and stay as
they read. Rows 7 and 8 change no file of a digest and no row a receipt binds, so they
make no receipt stale: the contract check with the claim compared exits 0 on a tree that
holds those two rows alone.

Read once on an aarch64 Linux host. On `958c9315b16c` the contract check prints nothing
and exits 0. On the tree that holds rows 1 to 4 and 6 to 8 it exits 1 with 44 lines: 34
`stale-receipt`, and `witness-missing` and `control-missing` for each of
`ks-get-not-older-than-collected`, `ks-bound-record-passes-its-checks`,
`ks-no-fill-admitted-after-close`, `ks-required-events-reached` and
`ks-ordering-controls-caught`, whose live and control receipts are among the stale ones.
The digests cover the bytes of the package's manifest, so row 5 gives the same lines.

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
2. **The change waits, and nothing goes stale.** The rows stay as `main` has them. The
   copy of a refused sweep's standard error keeps the rest of a path that its cut splits,
   an account number and a user's number under a quoted key. Code that runs with
   descriptor 0 closed, as the watcher of a test run does ahead of `main`, gets no
   process descriptor from `pidfd`. A fresh build into
   a path with a brace compiles into another directory or fails in Cargo. A failed read
   of a leader behind a refused stop still sends SIGKILL to the group the id names. Every
   pattern of the tools crate keeps the one engine `regex` builds without the two
   features. The two texts of `chaos/` keep their words.
   Undo: nothing to undo.

## Recommendation

Option 1, since one make then serves all eight rows. The diff is the sitting's to
approve, and the fifteen pairs are the owner's to name for retirement, or the named
delegate's. Filing this note retires no pair, starts no run and puts no edit of a hashed
frozen path on a pushed tip.

## Answer, added on 2026-12-27

Entry Q609 of 2026-12-27, the answer of the sitting on the exact diff, given in the owner's
place under the authority that `chaos/loop/stops/closed-owner-admits-no-fill.md` states
under "The authority". The session that wrote this section read the answer as it was
given to it with its task. Its words:

> The exact diff 8412fe4f44f0545e84d900dcedb72a7d084f14601626e4ead0104aff08807b9e over the
> 64 frozen paths goes to main as it stands, and the fifteen pairs of record with their 34
> receipts leave in the one commit that adds all fifteen replacements.

That is option 1. The pairs are the fifteen `-1226` pairs of the table under "What the
change makes stale", with their 34 receipts, and the answer names no other pair. The digest
is the SHA-256 of `git diff --full-index` over the 64 entries of `frozen_paths`, in the
order of `chaos/project.yaml`, from `main` at `a6ea3e1a57d6ca56c88134c7768b21bdf940bc2c` to
the commit that merges it into the branch of the change. It was read again on 2026-12-27 at
that commit, on an aarch64 Linux host, and is the digest the answer names.
