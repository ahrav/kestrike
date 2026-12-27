# Stop: four approved changes of frozen chaos paths land together, and the fifteen runs of record go stale

Receipts of record on `main`, read at `3224ae3b4243201d2126cbfb56dfa735ee68ad6b` on
2026-12-27, where the fifteen runs of 26 December 2026 stand. Two requests, each its own
answer:

1. Name the run and receipt pairs a session may retire, fifteen pairs with 34 receipts and
   75 evidence files, for one make of those runs under new run ids.
2. Say how the make treats the five fences. The change edits files that the probe's
   launcher builds and runs, the root of the tool `probe-fence` among them, so each fence
   is probed again at the reviewed commit ahead of the first run, or an answer for these
   runs names a fence it leaves unprobed.

The order of step 1 of "When the receipts of record are made again" of
`docs/agents/chaos.md` is met. This note stands alone on its branch, ahead of every commit
of the change, at a tip that passes the contract check. No tip that holds a stale receipt
is pushed ahead of the answer and of the make.

## The change

Four changes land on one branch, for one make of the runs. Each edits a path that
`frozen_paths` of `chaos/project.yaml` lists, so each takes the route that
`chaos/approval-policy.md` states for an edit under `frozen_paths`. That sitting is done:
entry Q416 of 2026-12-27 approves each of the four on its exact diff, each by three judges
of two model families, and names each by the SHA-256 of that diff. The session that wrote
this note read the entry as it was given to it with its task, and no record of a vote. It
holds each diff to its SHA-256 before it commits it and again before the push of the make.

In the order of the branch:

1. **The frozen texts name the tool `probe-fence`.** Twelve files. Three texts named the
   script `probe_fence.py`, which the tree does not hold: the validator's detail of
   `probe-missing` in `crates/kestrike-tools/src/chaos_contract/receipts.rs`, the item of
   `trusted_base` in `chaos/project.yaml` on what writes a fence receipt, and the stop of
   `chaos/approval-policy.md` on a new or changed probe string and on a new or changed
   file that the probe's launcher builds or runs. Each names the tool by its command,
   `bash scripts/tool.sh probe-fence LEDGER FENCE`. The item of `trusted_base` also says
   that the tool's root, `crates/kestrike-tools/src/tools/probe_fence.rs`, lies outside
   `frozen_paths` and outside both build digests, and that the approval policy stops a
   change of it before the tool runs. `chaos/READINESS.md` holds that item in the form the
   render prints, brought there by hand, since the validator renders no claim while a
   receipt is stale; the render behind the make is the check of that line. The recorded
   rows of the validator's cases under `crates/kestrike-tools/tests/chaos_recorded/` and
   `crates/kestrike-tools/tests/chaos_contract_streams/` whose output holds
   `probe-missing` hold the new detail, a case of `crates/kestrike-tools/tests/probe_fence.rs`
   holds the finding to the tool's own usage line, and the paragraph of
   `docs/agents/chaos.md` on the three texts that waited for this route leaves the guide.
   SHA-256 of the diff with its context lines, 460,543 bytes:
   `d6083f0b077067ae6a0de1df7cd0930913925d0e6019112ec08ec861e3be8e7b`; of the same diff
   without context lines, 162,835 bytes:
   `4d4fdb3ced42370982f7128406693ad0b4af69cab1843f61c5547571ee5683ff`.
2. **The tool `probe-fence` keeps a bound of a command's output and judges a command by
   the time its end was seen.** Four files. The tool keeps the first 16,000 bytes of each
   of a command's two streams and reads the rest to the stream's end without keeping it,
   where it kept the whole output in memory. It judges the 120 seconds of a command by the
   time at which the shared capture saw the command's end, and reads no clock of its own
   behind the capture's return. `kept_within` of `crates/kestrike-tools/src/process.rs`
   is that capture; `captured_within` and `captured_from` return what they returned. The
   other files are `crates/kestrike-tools/src/process_tests.rs`, the tool's root and
   `crates/kestrike-tools/tests/probe_fence.rs`. SHA-256 of the diff, 36,405 bytes:
   `8bcedde4bac02c3a00923b845c2a5ccb9117442679a7d8d6dff121c5ea655a50`.
3. **A refused probe's `exit_status` is read as 1 to 255.** Two files. `refused` of
   `crates/kestrike-tools/src/chaos_contract/receipts.rs` took any integer but 0, a
   negative number and one above 255 among them; it takes an integer from 1 to 255 alone.
   The other file is `crates/kestrike-tools/src/chaos_contract/receipts_tests.rs`. SHA-256
   of the diff, 2,863 bytes:
   `342a47fdf0efbfac44e505451003691c8c5400c1682eaf6fae556987194bbb52`.
4. **Two manifest lines, behind the change of a count.** Three commits, four files. The
   pattern of a test id in `crates/kestrike-tools/src/verify_receipts/regression.rs`
   leaves a name's length open, and a count holds each name to 200 characters, with its
   case in `regression_tests.rs` beside it. Then the tools crate's manifest,
   `crates/kestrike-tools/Cargo.toml`, gives its `regex` dependency five features more
   (`perf-dfa`, `perf-onepass`, `perf-backtrack`, `perf-cache`, `perf-inline`), and the
   workspace's `Cargo.toml` gives the tools crate `opt-level = 2` in the dev profile.
   SHA-256 of the diff of the three commits against their parent, 6,429 bytes:
   `193c79bf2500026eaade7e4f5eed1491982504222ca43590cda516ee7c23815b`.

No part edits `chaos/ledger.json`. No status, judge rule, harness step, check, control or
threshold of a ledger row changes, and no run or receipt. Of the validator's readings two
change: the detail of `probe-missing`, which is text, and the `exit_status` a fence
receipt may hold.

## What the change makes stale

A run receipt names the build digest of the judges' library under `key.judge`, and a run
record that of the harness's library under `harness`. Each of the 34 receipts and each of
the fifteen run records of record names
`9fda4cdca3d2604be111287af8da81fed22a74da6f963284fbe97c63074bb01a`. Each part moves that
digest by itself:

- part 1 and part 3 edit `crates/kestrike-tools/src/chaos_contract/receipts.rs`, a file
  of `src/chaos_contract/`, which the build script's `CHAOS_DIRECTORIES` names;
- part 2 edits `crates/kestrike-tools/src/process.rs`, a file of the build script's
  `CHAOS_FILES`;
- part 4 edits `crates/kestrike-tools/Cargo.toml`, a file of `CHAOS_FILES`, and the
  workspace's `Cargo.toml`, an input of `CHAOS_INPUTS`. The two files of its first commit
  stand in neither chaos digest.

So on a tree that holds any of the four, each run receipt reads `stale-receipt`: the 34
receipts of these fifteen runs, each a directory under `chaos/runs/` with the directory
of the same name under `chaos/receipts/`.

| Run | Scenario | Mode | Receipts | Evidence files |
| --- | --- | --- | --- | --- |
| `upload-live-1226` | `ks-upload-no-fault` | live | 2 | 5 |
| `upload-corrupted-1226` | `ks-upload-no-fault` | control `corrupted` | 2 | 5 |
| `cluster-live-1226` | `ks-cluster-link-faults` | live | 3 | 5 |
| `cluster-stale-read-1226` | `ks-cluster-link-faults` | control `cluster-stale-read` | 3 | 5 |
| `record-upload-1-1226` | `ks-upload-no-fault` | live | 2 | 5 |
| `record-upload-2-1226` | `ks-upload-no-fault` | live | 2 | 5 |
| `record-cluster-1-1226` | `ks-cluster-link-faults` | live | 3 | 5 |
| `record-cluster-2-1226` | `ks-cluster-link-faults` | live | 3 | 5 |
| `reach-live-1226` | `ks-reach-required-events` | live | 2 | 5 |
| `reach-control-1226` | `ks-reach-required-events` | control `requires-invalidated-of-cluster-pressure` | 2 | 5 |
| `ordering-live-1226` | `ks-ordering-figure` | live | 2 | 5 |
| `ordering-premise-unmet-1226` | `ks-ordering-figure` | control `cluster-order-1-premise-unmet` | 2 | 5 |
| `closed-owner-live-1-1226` | `ks-closed-owner-admits-no-fill` | live | 2 | 5 |
| `closed-owner-live-2-1226` | `ks-closed-owner-admits-no-fill` | live | 2 | 5 |
| `closed-owner-open-fill-1226` | `ks-closed-owner-admits-no-fill` | control `k5-open-fill-judged-closed` | 2 | 5 |

The change edits no ledger row, so by the validator's rules no run reads
`row-changed-after-run`. With every live and control receipt stale, the validator asks
for both of each invariant: `witness-missing` and `control-missing` for
`ks-get-not-older-than-collected`, `ks-bound-record-passes-its-checks`,
`ks-no-fill-admitted-after-close`, `ks-required-events-reached` and
`ks-ordering-controls-caught`. The dated entry of `chaos/loop/log.md` behind the answer
gives the lines the contract check and the receipt replay print on the tree that holds
all four parts, read ahead of any run. A line of another kind there holds the make.

Read once on an aarch64 Linux host, on the tree that holds this note and no part of the
change: the contract check with `--check-claim` prints nothing and exits 0, and the
receipt replay exits 0 with no line.

## The fences

The five fence receipts under `chaos/receipts/fences/` bind no build digest and no
scenario row, so the validator reports none of them as stale from this change. Part 3
changes what the validator takes as a refused probe's `exit_status`; the five receipts
hold 1, 1, 1, 1 and 2, so each reads as it read.

That is no leave to run. The change edits files that the probe's launcher builds and
runs: files under `crates/kestrike-tools/`, the root of the tool `probe-fence` and the
capture it calls among them, and the workspace's `Cargo.toml`. So no fence meets the
second condition of "Validate the contract" of `docs/agents/chaos.md` until the exact
revision is reviewed, and the stop of `chaos/approval-policy.md` on a new or changed file
that the probe's launcher builds or runs holds the tool until then. The reviewed commit
then serves as the base, and the session fence check of "Run a scenario" probes each of
the five fences again at that commit, `ks-no-workflow-file-push`,
`ks-fleet-object-storage-is-unreachable`, `ks-fleet-compute-is-unreachable`,
`ks-no-new-paid-resource` and `ks-run-keeps-earlier-runs`, ahead of the first run.

The tool runs with the campaign's credentials, so those five probes are the campaign
driver's to start, one fence at a time, at the reviewed commit on a clean tree, as in the
make of 26 December 2026. The session that makes the runs starts no probe. It reads the
five receipts and the tree behind them, and a fence that reads other than refused with
its row's text holds every run.

## The route

Two gates stand apart, and neither stands in for the other: the answers this note asks
for, and the approval of each exact diff, which entry Q416 records. The order:

1. this note, pushed alone from a tip that passes the contract check;
2. the answer that names the pairs a session may retire, and the answer on the fences;
3. the commits of the four parts, each from its approved diff, and the checks of the tree
   that holds all four, ahead of any run;
4. the session fence check at the reviewed commit, by the campaign's driver;
5. the fifteen runs, made again under new run ids on one archive built at the branch's
   head, with the two control builds their rows' `control.how` states;
6. one commit that adds the replacements, removes the named pairs and renders the claim
   once;
7. the contract check with `--check-claim` and the receipt replay on that tip, and the
   push of that tip alone;
8. the ready mark by the ticket's lead and the merge by the driver, by hand, behind the
   driver's gate on `main`'s tip and a passing secret scan of the pull request's exact
   head (`chaos/approval-policy.md`, "Stops for the owner"). The full commit id of that
   merge is the next freeze.

The old pairs stay in the tree until the commit of step 6, and no tip between this note's
and that commit's is pushed.

## Options

1. **The four parts land together, and the fifteen runs are made again once.** Each new
   receipt is read against the verdict of the receipt it replaces, and the fifteen pairs
   above leave the tree in the commit that adds their replacements. Undo: revert the
   merge, which makes every receipt written under the changed build stale in turn, and
   restore the retired pairs from the commit before their removal.
2. **The parts land one at a time, each with its own make.** Four makes of the same
   fifteen runs, four sets of retired pairs and four freezes, for the same four diffs.
   Undo: as option 1, once for each part landed.
3. **The change waits, and nothing goes stale.** Three frozen texts keep the name of a
   script the tree does not hold. The tool `probe-fence` keeps a command's whole output in
   memory and can refuse a command that ended in time. The validator takes a fence
   receipt with a negative `exit_status` as a refused probe's. The tools binary keeps its
   slowest pattern engine and its unoptimized build. Undo: nothing to undo.

## Recommendation

Option 1, since one make then serves all four diffs and the sitting has approved each.
The fifteen pairs and the fences are the owner's to answer, or the named delegate's,
apart from the sitting. Filing this note retires no pair, starts no run and no probe, and
lets no session push a tip that holds a stale receipt.

## What left the tree

Nothing. No run, probe or sweep was made, no run was made again and no pair was retired.

## Answer, added on 2026-12-27

The first request is answered, and of the second one sentence. The answer of
2026-12-27T06:27Z was given in the owner's place. The authority is the one
`chaos/loop/stops/closed-owner-admits-no-fill.md` states under "The options and the
authority": the owner's direction hands each question that a rule of the repository keeps
for him to a decision panel in his place, whose record lies outside the repository. The
session that wrote this section read the answer as it was given to it with its task, and
no record of a vote. It names the answer by its date; the id of its entry in that record
follows in the dated note of `chaos/loop/log.md` on the make, once the session holds it.
Its words:

> These fifteen and no other may leave, each a directory under `chaos/runs/` with the
> directory of the same name under `chaos/receipts/`, in the one commit that adds their
> fifteen replacements under run ids that end `-1227`: `upload-live-1226`,
> `upload-corrupted-1226`, `cluster-live-1226`, `cluster-stale-read-1226`,
> `record-upload-1-1226`, `record-upload-2-1226`, `record-cluster-1-1226`,
> `record-cluster-2-1226`, `reach-live-1226`, `reach-control-1226`, `ordering-live-1226`,
> `ordering-premise-unmet-1226`, `closed-owner-live-1-1226`, `closed-owner-live-2-1226`,
> `closed-owner-open-fill-1226`. The five receipts under `chaos/receipts/fences/` stay.
> The answer holds under the guide's order: the stop note first, from a tip that passes
> the contract check, naming the change and each of the fifteen run ids; one archive at
> the joined head; the dated note of `chaos/loop/log.md`; the claim rendered once and
> `--check-claim` ahead of the one upload; no tip with a stale receipt uploaded. It falls
> where a file of the set reads another SHA-256 than its copy of the sitting, or the make
> shows another fault than the stale run receipts.

That is option 1. The pairs are the fifteen `-1226` pairs of the table under "What the
change makes stale", with their 34 receipts and 75 evidence files, and the answer names no
other pair. The joined head is the head of the branch that holds all four parts.

**The order.** The answer was given ahead of this note's push, at 06:27Z, and the note was
pushed alone at 06:50Z on the same day, from a tip on which the contract check with
`--check-claim` and the receipt replay exit 0. No commit of the change stood on the branch
ahead of that push. The commit that holds this section is the first behind the note's, and
the commits of the four parts follow it.

**The fences.** The answer says of the fences that their five receipts stay in the tree.
How the make probes them is not answered here yet: the probes at the head that holds all
four parts are the campaign driver's to start, and no archive is built and no run starts
ahead of the word on them. The dated note of `chaos/loop/log.md` on the make records that
word, each probe and its time.

**Where the answer falls.** The session holds each part's diff to the SHA-256 this note
gives when it commits the part and again ahead of the push of the make, and it reads the
contract check and the receipt replay on the head that holds all four parts ahead of any
run. A file that reads another SHA-256 than its approved copy, and a line of another kind
than `stale-receipt` of a run receipt with the `witness-missing` and `control-missing`
lines that follow from it, stop the make ahead of its first run.

**The answer's stamp, added on 2026-12-27.** The answer above is the campaign's decided entry of `2026-12-27T06:27:52Z`, given in the owner's place. No number stands beside it.

## The join with another change of the same frozen paths, added on 2026-12-27

Another change of the same frozen paths stands ahead of these four for `main`. Its head,
read on 2026-12-27, is `aa42625beef4df62741ebdbc17226b0a3c2f5e4c`; `main` does not hold it
at this section's writing. It made the fifteen runs again on 27 December under run ids
that end `-1227`, the ids this branch's own make took, and it retired the fifteen `-1226`
pairs that this note's answer names. The four changes of this note join that head with
one merge commit. Two requests, each its own answer:

1. Name the run and receipt pairs a session may retire behind the join: that change's
   fifteen pairs with their 34 receipts and 75 evidence files, for one make of the runs
   under run ids that end `-1227b`.
2. Say how the make treats the five fences behind the join. The join edits files that the
   probe's launcher builds and runs, `crates/kestrike-tools/src/process.rs` and the
   workspace's `Cargo.toml` among them, so each fence is probed again at the merge commit
   ahead of the first run, or an answer for these runs names a fence it leaves unprobed.

This section stands on the branch ahead of the merge commit, at a tip that passes the
contract check: the tip holds this branch's own fifteen runs with their receipts whole. No
tip that holds a stale receipt is pushed ahead of the answer and of the make.

**The change.** The other change holds the count of a test id's names in a form of its own
and gives `regex` the features `perf-dfa` and `perf-onepass`. So two pieces of this note's
fourth change are withdrawn: its first commit, the count, and its second, the `regex` line
with five features. `crates/kestrike-tools/src/verify_receipts/regression.rs`, its cases
and `crates/kestrike-tools/Cargo.toml` stand on the join as that head has them. What is
left of the fourth change is its third commit alone, `opt-level = 2` for the tools crate in
the dev profile of the workspace's `Cargo.toml`; SHA-256 of that diff, 585 bytes:
`68588af63e51486b1051dacd1304b788fa1f780683ea8b03ba1bfc951feb200e`. The fourth change was
approved as one change, so that piece stands before the judges again, and it lands only
with their approval by name.

The three other changes stand as approved. Applied to that head's tree with `git apply`,
each file applies as it stands, with line offsets alone: the frozen texts with none; the
tool's bound and its judgment with eleven hunks of `crates/kestrike-tools/src/process.rs`
28 lines lower and one hunk of the tool's cases 26 lines lower; the reading of
`exit_status` with its hunk one line lower. The tree that the three give with the
remaining piece of the fourth agrees with the join in every path but this note and
`chaos/loop/log.md`.

The join stops in 88 paths, and each kind is resolved one way: the tools crate's manifest
and `regression.rs` as that head has them; the table of scenarios of `chaos/READINESS.md`
as that head has it; both sides' entries of `chaos/loop/log.md` whole, that head's first;
the five fence receipts and the fifteen pairs that end `-1227` as that head has them.
`process.rs`, its cases and `chaos/project.yaml` hold both sides' changes with no stop:
that change edits `pidfd` where this one edits the capture, and each side edits one item
of `trusted_base`.

**What the join makes stale.** Each of that change's 34 receipts and fifteen run records
names the build digest
`b4b83def12824678d245df147704b4ea99ce8570cbbd70b54e1ba352b8bfffc6`. The join holds three
files of the chaos tools' build digest otherwise than that head:
`crates/kestrike-tools/src/chaos_contract/receipts.rs`,
`crates/kestrike-tools/src/process.rs` and the workspace's `Cargo.toml`. Its digest reads
`b63e36e7be5a415c73a5beb40d526caa64b02501dc3fa068829ff10f5adc0474`, which is neither that
head's nor this branch's
(`3f10147ccaa950f1ea66b90390eadeb1b7b29ecbc333c3c96901adf0d3dad351`). So on the join each
receipt of these fifteen runs reads `stale-receipt`, each a directory under `chaos/runs/`
with the directory of the same name under `chaos/receipts/`:

| Run | Scenario | Mode | Receipts | Evidence files |
| --- | --- | --- | --- | --- |
| `upload-live-1227` | `ks-upload-no-fault` | live | 2 | 5 |
| `upload-corrupted-1227` | `ks-upload-no-fault` | control `corrupted` | 2 | 5 |
| `cluster-live-1227` | `ks-cluster-link-faults` | live | 3 | 5 |
| `cluster-stale-read-1227` | `ks-cluster-link-faults` | control `cluster-stale-read` | 3 | 5 |
| `record-upload-1-1227` | `ks-upload-no-fault` | live | 2 | 5 |
| `record-upload-2-1227` | `ks-upload-no-fault` | live | 2 | 5 |
| `record-cluster-1-1227` | `ks-cluster-link-faults` | live | 3 | 5 |
| `record-cluster-2-1227` | `ks-cluster-link-faults` | live | 3 | 5 |
| `reach-live-1227` | `ks-reach-required-events` | live | 2 | 5 |
| `reach-control-1227` | `ks-reach-required-events` | control `requires-invalidated-of-cluster-pressure` | 2 | 5 |
| `ordering-live-1227` | `ks-ordering-figure` | live | 2 | 5 |
| `ordering-premise-unmet-1227` | `ks-ordering-figure` | control `cluster-order-1-premise-unmet` | 2 | 5 |
| `closed-owner-live-1-1227` | `ks-closed-owner-admits-no-fill` | live | 2 | 5 |
| `closed-owner-live-2-1227` | `ks-closed-owner-admits-no-fill` | live | 2 | 5 |
| `closed-owner-open-fill-1227` | `ks-closed-owner-admits-no-fill` | control `k5-open-fill-judged-closed` | 2 | 5 |

The join edits no ledger row, so no run reads `row-changed-after-run`. With every live and
control receipt stale, the validator asks for both of each invariant: `witness-missing`
and `control-missing` for `ks-get-not-older-than-collected`,
`ks-bound-record-passes-its-checks`, `ks-no-fill-admitted-after-close`,
`ks-required-events-reached` and `ks-ordering-controls-caught`.

Read once on an aarch64 Linux host, on the join's tree in a scratch worktree with no
commit: the contract check exits 1 with 44 lines, 34 `stale-receipt`, 5 `witness-missing`
and 5 `control-missing`, and none on a fence; the receipt replay exits 1 with 34 lines,
each naming the receipt's `key.judge` and no other member. A line of another kind at the
merge commit holds the make. On the tree that holds this section and no join the contract
check with `--check-claim` prints nothing and exits 0, and the receipt replay exits 0 with
no line.

This branch's own fifteen runs of 27 December were made for this note under the same run
ids. On the join that head's runs of those ids stand in their place, and this branch's
stand in its history, at the first parent of the merge commit.

**The fences.** Both sides hold five fence receipts of 27 December, and the join keeps
that head's. The probes at the merge commit are the campaign driver's to start, on a clean
tree, one fence at a time; the session that makes the commits starts none.

**Options.**

1. **The join is made, and the fifteen runs are made again once at the merge commit.**
   The runs take run ids that end `-1227b`, each new receipt is read against the receipt
   of that change's run of its own name, and the fifteen pairs above leave in the commit
   that adds their replacements. The make then stands ready when the judges answer on the
   remaining piece of the fourth change. Its risk: an answer that takes the three other
   changes without that piece removes three lines of the workspace's `Cargo.toml`, a
   hashed file, so the digest moves and the make is owed once more. Undo, ahead of a
   landing: the merge commit and the make's commit stand on this branch alone and are
   pushed nowhere while a receipt is stale. Undo, behind a landing: revert the merge,
   which makes every receipt written under the joined build stale in turn, and restore
   the retired pairs from the commit before their removal.
2. **The join and the make wait for the judges' answer.** Nothing is made twice. The four
   changes wait longer, and each further change of a hashed file ahead of them moves the
   digest under them again. Undo: nothing to undo.
3. **The four changes do not join.** Nothing goes stale. The tree keeps three frozen
   texts that name a script it does not hold, a tool `probe-fence` that keeps a command's
   whole output in memory and can refuse a command that ended in time, and a validator
   that takes a fence receipt with a negative `exit_status` as a refused probe's. Undo:
   nothing to undo.

**Recommendation.** Option 1, with its risk stated: one make at the merge commit serves
the three changes and the remaining piece together, and it is ready when the judges
answer. The fifteen pairs and the fences are the owner's to answer, or the named
delegate's, apart from the judges' sitting. Filing this section retires no pair, starts
no run and no probe, and lets no session push a tip that holds a stale receipt.

**What left the tree.** Nothing. No run, probe or sweep was made for this section, and no
pair was retired.

## Answer on the join, added on 2026-12-27

Both requests of the section above are answered. The answer of 2026-12-27 was given in the
owner's place, under the authority that this note's first answer names. The session that
wrote this section read the answer as it was given to it, at 15:20Z, and no record of a
vote. Its words:

> The fifteen pairs of the main branch's make that end `-1227` leave in the commit that
> adds the fifteen pairs that end `-1227b`, each replacing the pair of its own name; the
> five fence receipts are probed again at the merge commit ahead of the first run.

That is option 1. The pairs are the fifteen `-1227` pairs of the table under "What the
join makes stale", with their 34 receipts and 75 evidence files, and the answer names no
other pair. The make that the answer calls the main branch's is the other change's, whose
head `aa42625beef4df62741ebdbc17226b0a3c2f5e4c` the merge commit joins: that change stands
ahead of this one for `main`, and `main` did not hold that head when this section was
written.

**The order.** The answer was given ahead of the push of the section on the join. That
section was pushed alone at 15:37Z on the same day, at
`c39544fa013f8821d836fd4aee60f850e4f37472`, from a tip on which the contract check with
`--check-claim` and the receipt replay exit 0. The commit that holds this section is the
first behind it and changes this note and the log alone. The merge commit follows it, and
no tip that holds a stale receipt is pushed: the merge commit and what stands on it stay
unpushed until the make's commit passes the contract check.

**The fences.** The answer has each of the five fences probed again at the merge commit,
ahead of the first run. Those probes are the campaign driver's to start. The dated note of
`chaos/loop/log.md` on the make records each probe, its time and the commit that holds its
receipt.

**What the answer does not cover.** It retires pairs and orders probes. It approves no
diff: the remaining piece of the fourth change stands before the judges, as the section
above states, and the join lands only behind their answer.

**The judges' answer, added on 2026-12-27.** A second sitting of the judges approved each
of the four files by name on this day, as it applies to the other change's head with line
offsets alone, the fourth as the level of the tools crate alone. The session that wrote
this sentence read that as it was given to it, and no record of a vote. The dated note of
`chaos/loop/log.md` on the make names the merge commit, the commit of the five fence
receipts, each build and each run.
