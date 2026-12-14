# Stop: the three pairs of `ks-escape-2075` stay stale in the tree after the remake of the other twelve

Receipts of record on the branch that makes the runs again
(`chaos/loop/stops/scenario-rows-1210.md`). Request: say how the three run and receipt
pairs of `ks-escape-2075` leave the tree, and which record of the fix of several-extent-fill-promised replaces
them. Written with the commit that retires the other twelve pairs. The amendment of
20:02 UTC to the answer of the owner's delegate of 11 December 2026 at 18:36 UTC, both
recorded outside the repository and relayed by the maintainers, keeps the four receipts
of the two live runs under a stop of their own. The maintainers' word of 11 December
2026 at 23:13 UTC keeps the control pair with them. All three pairs stay under this
stop.

## The finding

Three runs of `ks-escape-2075` stand in the tree with six receipts that read stale.
The rows those receipts record match the rows of `chaos/ledger.json` at no tree read
for this note, the import `bf21339884be` among them, and the row change of 10 December
2026 (`951725f4c226`, on `main` in the merge of judges-tests-move-rust) changed those rows again.
`chaos/loop/stops/scenario-rows-1210.md` states the measurement under "The finding":

| Run id | Mode, defect | Build | Receipts and outcomes |
| --- | --- | --- | --- |
| `record-escape-live-1125b` | live | `c948fcfa86a0` | `ks-escape-2075` held; `ks-no-fill-admitted-after-close` broken |
| `record-loop-1-1125b` | live | `c948fcfa86a0` | `ks-escape-2075` held; `ks-no-fill-admitted-after-close` broken |
| `record-escape-judged-open-1125b` | control, `k9-placement-judged-open` | `c948fcfa86a0` | `ks-escape-2075` held; `ks-no-fill-admitted-after-close` broken |

At the tip that holds this note the contract check prints twelve lines for them and
their rows, each a line `main` prints: 6 `stale-receipt` and 3 `row-changed-after-run`
for the runs, `witness-missing` and `control-missing` for
`ks-no-fill-admitted-after-close`, and `status-without-receipts` for `ks-escape-2075`,
whose committed status is `broken`. The receipt replay prints six lines, one for each of
the six receipts, with "the scenario row differs from the row the run started with".
While these lines stand, the validator renders no claim, and the pre-push checks refuse
each push whose range changes a path under `chaos/`. The five `stale-probe` lines of the
fences hold the render as well, under `chaos/loop/stops/app-identity-1212.md`, so an
answer to this stop alone renders no claim.

The pairs cannot be made again as the other twelve were. The fix of several-extent-fill-promised is on `main`:
the history `k9-placement-across-close` expects a pass
(`crates/kestrike/src/net/world_tests/histories/keyops.rs`), so a live run on an archive
of the head is expected to hold `ks-no-fill-admitted-after-close`, where both live runs
above broke it. That verdict differs from the retired one, and the delegate's answer
keeps a pair whose remade verdict differs. The answer also allows one archive at the
branch's head and no status change on the retirement alone. A held live run of the head
beside the stale pairs would add `broken-without-receipt` for the status `broken`, a
finding `main` does not print, so no run of `ks-escape-2075` was made.

`chaos/loop/stops/2075-fix-record.md` asks the question behind this one and has no
answer in the tree: which run records the fixed build, and under which identity. It
also names four frozen texts that describe the build before the fix.

## Options

1. **Record the fix, then retire the three pairs.** Under the rows as they stand, one
   live run and the control on an archive of the worker without the fix come first, so
   that the status `broken` keeps a usable broken live run of another build; the live
   runs and the control on the head's archive follow, and `fixed` is recorded as
   "Statuses" of `docs/agents/chaos.md` states. The three stale pairs leave the tree in
   the commit that adds those runs. This takes a second archive, which the answer of
   11 December does not allow, so it needs the owner's word. The source of the unfixed
   archive is not settled, and the answer names it. One source is a commit below the
   fix `b02472a5c`: its build record names that revision and a clean tree, and whether
   the head's `campaign` binary and harness can sweep its archive is not shown. The
   other is the head with the fix reversed by hand, whose build record names the head
   and a dirty tree and which is no archive of an earlier build: in a check of
   11 December on the branch's head of that day the fix's change to
   `storage/writable.rs`, `storage/builder.rs`, `storage/publication.rs` and the
   history file reversed cleanly, and `storage/readiness.rs`, `storage/mod.rs` and
   `campaign/known.rs` conflicted. The two ledger texts among the four frozen texts of
   `2075-fix-record.md` are fields of their rows' digests, so the runs this option
   makes read stale once those texts change at the next freeze and are made again
   then; changing the texts at a freeze first and making the runs once avoids that
   second remake and takes the route of an edit under `frozen_paths`.
   Undo: remove the new runs and restore the three pairs from `main`
   `820a59653b573fc1045f093382791a5f23c60e3d`.
2. **Set the status to `open` and make the runs on the head's archive alone.** The three
   stale pairs leave the tree, the live runs of the head hold both rows, the control
   breaks the invariant, and the tree carries no record that the scenario broke at an
   earlier build. The verdicts of the two live runs differ from the retired ones, which
   the answer's third condition keeps in the tree, so this too needs the owner's word.
   Undo: remove every run and receipt directory this option adds, restore the three
   pairs from the commit option 1 names and set the status to `broken` again. The
   contract check then prints for `ks-escape-2075` the lines it prints today,
   `status-without-receipts` among them.
3. **Keep the three pairs until the next freeze.** The contract check keeps its twelve
   lines and renders no claim, the receipt replay keeps its six, and each push whose
   range changes a path under `chaos/` needs a route past the pre-push checks. Undo:
   nothing to undo.

Options 1 and 2 make runs. The fence waiver of 11 December 2026 at 23:18 UTC covers the
runs of the remake of the other twelve pairs alone. Runs under either option are made
under the declared identity with five refused probes, or after a new answer on the
identity and a new mint, as `chaos/loop/stops/app-identity-1212.md` asks.

## Recommendation

Option 1. It is the order the guide gives for a fix of the cache, it keeps the record
that the scenario broke before the fix, and it lets `fixed` be recorded later. The
answer is the owner's, or that of the person a recorded owner delegation names for it.
With it goes the answer to `chaos/loop/stops/2075-fix-record.md`, and the four frozen
texts that note names change at the next freeze.

## Answer

This section holds
the answer of the owner's delegate, the side session, of 13 December 2026 at 04:28 UTC, recorded outside the repository, under the overseer's ruling of 03:13.
The overseer is the campaign's maintainer who rules in the owner's place for this run.
The maintainers relayed its text to the helper session of cells-start-scan-parses that wrote this
section, and the owner did not write it. The answer names
`record-escape-live-1125b`, `record-escape-judged-open-1125b` and
`record-loop-1-1125b`, with their receipt directories, for retirement, set down for
good. It replaces condition 3 of the first answer
(`chaos/loop/stops/scenario-rows-1210.md`, "Answer") for these three pairs alone. The
ruling of 03:13 UTC was made in the owner's place, and the commit `2a94fa851794`
removed the directories on it, before the delegate's answer was given.

The three pairs are set down for good: their run and receipt directories leave the
tree as stale pairs that will not be made again. The commit `2a94fa851794`
removed the directories of `record-escape-live-1125b`, `record-loop-1-1125b` and
`record-escape-judged-open-1125b` under `chaos/runs/` and `chaos/receipts/`, fifteen
evidence files and six receipts. They stand at `main`
`d05a6694032da241f4e1bc9c7f2b60374734ea69`. Undo: restore the six directories from that
commit, which brings back the nine lines of the runs and the six of the replay.
`run.json` and `sweep-status.json` of each of the three runs do not hash to the digests
their receipts record. `chaos/loop/findings/retired-evidence-digests.md` holds that
finding with each digest. It stays open, and this retirement does not close it.

The answer takes none of the three options as written. No run is made, no status
changes and no record of the fix of several-extent-fill-promised replaces the pairs. The second half of this
stop's request, which record of the fix replaces them, has no answer here, and
`chaos/loop/stops/2075-fix-record.md` still asks it.

**The fix of several-extent-fill-promised is unmeasured.** No run of `ks-escape-2075` was made on an archive of
the head, in the remake of the other twelve pairs or since. So no record under this
contract shows what the fixed build gives: the tree holds no receipt that reads
`ks-no-fill-admitted-after-close` held for a build with the fix, and none that reads it
broken. "The finding" above says that a live run on an archive of the head "is expected
to hold" the invariant. That sentence is an expectation read from the history's source,
which expects a pass, and it is no measurement. The three runs of the fixed build that
the entry of 2026-11-27T05:40Z in `chaos/loop/log.md` names were made under another
identity than the contract declares, count for nothing under it, and are not in this
tree.

**What the tree prints after it.** Of the twelve lines under "The finding", the nine of
the runs are gone, 6 `stale-receipt` and 3 `row-changed-after-run`. Three stay, each a
line `main` prints: `witness-missing` and `control-missing` for
`ks-no-fill-admitted-after-close`, and `status-without-receipts` for `ks-escape-2075`,
whose committed status stays `broken`. The receipt replay exits 0 and prints no line.
The render still exits 1, on those three lines and on the five `stale-probe` lines of
the fences, and `chaos/READINESS.md` stays the file `main` has. Each command ran once
on an aarch64 Linux worker, on the tree that holds this section. The tree now holds no
run of `ks-escape-2075` and no receipt of `ks-no-fill-admitted-after-close`: the record
that the scenario broke before the fix stands in the repository's history and in the
dated notes under `chaos/loop/`.
