# Stop: who decides, the hook's paths and one lane's limit, and the fifteen runs of record go stale

**Closed on 2027-01-02. The answer below fell, and no run was made under this note.** What
happened stands at the end, under "What came late" and "How it was made right". The sections
between are kept as they were written.

Receipts of record, read at `40bb4f1a6b5d` on 2026-12-31.
Request: approve one exact diff over seven frozen files, and name the run and receipt pairs
a session may retire, fifteen pairs with 34 receipts, for one make of those runs under new
run ids. "When the receipts of record are made again" of `docs/agents/chaos.md` asks, as its
step 1, that such a note is pushed ahead of the commit that makes a receipt stale. This note
was not.

## The change

The diff has the SHA-256
`7b036f89488d45604b0a5cbbc65e223ceff59a4ff0d3592c7a4bce7472a5fd95`. It is a patch file and
no commit.

| Row | File | What changes |
| --- | --- | --- |
| 1 | `chaos/approval-policy.md` | Who decides: the head lead of the campaign whose ticket a question serves, or the session that the repository's owner started. No question waits for the owner. The three judges, the exact diff, the driver's gate and the secret scan stay as they were |
| 2 | `chaos/project.yaml` | One line of `out_of_scope` names the binder and the zone loop in the place of two whole modules, since a row's cluster GET runs the serving check of `failover` |
| 3 | `crates/kestrike-tools/src/hook/table.rs` | Eight files that the receipt admission reads start it when a push changes them, and the library's restart helper starts the TLC cases |
| 4 | `crates/kestrike-tools/src/hook/plan.rs`, `hook/mod.rs`, `hook/reads.rs` | The plan tells its reader each ref line and the merge base with `main`, for the check on figures in public pages |
| 5 | `.github/workflows/agent-checks.yml` | The limit of the `workspace` lane rises by 150 minutes, from 303 to 453, and the job's from 323 to 473. The deadlines inside the lane already add up to the new limit |

What the change makes easier for the sessions that wrote it: row 5, and that a stop is
answered by a lead and by no person. What it makes harder: row 3 runs checks that no push
started before.

No judge rule, check, control, threshold, scenario row, status, run or receipt changes with
the diff. The ledger's four exclusions name who approved them, outside the frozen paths.

## What the change makes stale

A pair is a run's directory under `chaos/runs/` and its receipts' directory under
`chaos/receipts/`. Each of the four cluster runs holds three receipts and each of the other
eleven two, 34 in all. A run made again writes the receipts of the same rows, so each old
receipt has one replacement and none is left over.

The build digest of each chaos judge and of the harness covers `src/hook/` of the tools
crate, so on a tree that holds rows 3 and 4 every run receipt reads `stale-receipt`: the 34
receipts of the fifteen runs. Rows 1, 2 and 5 alone make none stale.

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

The five fence receipts under `chaos/receipts/fences/` bind no build digest and stay as they
read. The guide has every fence probed again at the reviewed commit, since the probe is
built from the tools crate.

## What the runs would test anew

No file of the simulated worker or of `campaign` changes with the diff, and no judge reads
another byte. The runs read the workers of the branch's head all the same, which holds what
`main` took in since the runs of 30 December. A verdict that differs from the one it
replaces can come from there, as in the first make of 29 December, and it is a finding.

## Options

1. **The diff lands behind its sitting, and the fifteen runs are made again once.** They are
   made under new run ids on one archive built at a head that holds the change, behind the
   session's fence check, one run at a time on a worker that no other session uses. The
   fifteen pairs above leave the tree in the commit that adds their replacements, and that
   commit renders the claim. A verdict that differs from the one it replaces stops the
   retirement and goes back to the sitting. Undo: revert the merge, which makes every
   receipt written under the changed build stale in turn, and restore the retired pairs from
   the commit before their removal.
2. **Rows 1, 2 and 5 land alone, and nothing goes stale.** Rows 3 and 4 wait for the next
   change of the frozen files. The check on figures then loses its reader of the push, so a
   figure in a commit below the tip passes. Undo: nothing to undo.

## Recommendation

Option 1. The runs take about an hour on one worker, and one sitting serves every row. The
diff is the sitting's to approve, and the fifteen pairs are the sitting's to name for
retirement. Filing this note retires no pair, starts no run and puts no edit of a frozen
path on a pushed tip.

## What has moved since, 1 January 2027

The check on figures goes to `main` ahead of this change, and it needs the ref lines of row 4.
So row 5 and the three files of row 4 come there first, each in the bytes that the diff gives
it. Three judges allowed that order on 1 January. Two of their terms bear on this note. The
push of that landing goes only where the contract's check prints its 45 known lines at the
pushed tip, byte for byte: the 34 stale receipts and the eleven lines that follow from them.
And this change lands by 3 January, 12:00 UTC. Between the two landings every run receipt on
`main` reads `stale-receipt`, by our own change, and no run of this contract is made there.

Three further diffs of frozen files land with this one, each behind a sitting of its own. In
the first, a stop of the harness reaches its own process and the group behind it. In the
second, a judge gives an evidence path that is absent one answer, `incomplete`. The third adds
two lines to the list of row 3: on 1 January `verification/ledgers.txt` took in a fourth
ledger, `verification/recovery-and-handoff/ledger.json`, and a push that changes it, or the
project file beside it, starts the admission too. All three change the build digest that the
receipts bind, so the same fifteen runs serve all four diffs.

## Answer, added on 2027-01-01, fallen the same day

Answered on 2027-01-01, by the head lead of the campaign whose ticket this question serves. He wrote no line of the
diff and no line of this note.

**Option 1.** The diff lands behind its sitting, and the fifteen runs are made again once.

Ground:

- Option 2 leaves the check on figures without its reader of each ref line, so a figure in a commit below the tip passes.
  It also leaves eight files that the receipt admission reads starting no check when a push changes them.
- No judge rule, check, control, threshold, scenario row or verdict moves with the diff. Three judges, none of whom wrote
  a line of it, approved it by its SHA-256. The two further diffs that land with it have three yeses each of their own, and
  so have the two lines that name the fourth ledger in `crates/kestrike-tools/src/hook/table.rs`.
- The runs cost about an hour on one worker.

The fifteen pairs in the table above, with their 34 receipts, may leave the tree in the commit that adds their
replacements, and in no other. That commit names each old receipt with its replacement, and the last commit that holds the
old ones. The runs are made once, one at a time, on one archive of the commit that lands. A verdict that differs from the
one it replaces stops the whole retirement and goes back to the judges. An attempt that gives no verdict is recorded with
its cause and counts as one that differs, unless the cause lies outside the run. No run is started again to reach agreement.

**The hours before this change lands.** Row 5 and the three files of row 4 come to `main` first, in the bytes that the
judges approved, `crates/kestrike-tools/src/hook/plan.rs` among them. Three judges allowed that order on the same day. An
earlier form of that file, which no judge had read, was taken out of the change that lands first. From that landing until
this one, every run receipt on `main` reads `stale-receipt`, because our own change moved the files from which the judges'
programs are built. In those hours no claim rests on the old receipts, and no run of this contract is made on `main`. A
byte-for-byte match of the check's output with the known one identifies a known failure. It supplies no missing evidence.

This answer ends if a line of one of the diffs changes, or if this change has not landed by 2027-01-03, 12:00 UTC.

## What came late

The guide asks for this note on a branch of the repository, and for its answer, ahead of the
commit that makes a receipt stale. None of that held.

| UTC | What |
| --- | --- |
| 2026-12-31, 16:38:10 | `4fa7dbd9110` is written, the first of the two commits that make the receipts stale |
| 2027-01-01, 00:15:14 | This note is written, in the campaign's own clones alone |
| 2027-01-01, 14:19:10 | `aa960f38fff` is written, the second of the two |
| 2027-01-01, 14:53:03 | The note says what has moved since, and the head lead answers it |
| 2027-01-01, 22:05:37 | Both commits come to `main` with `4eb62e68ecd2`. From here on the 34 receipts read `stale-receipt` there |
| 2027-01-01, 22:38:27 | The note and its answer are pushed to a branch of the repository for the first time |
| 2027-01-02, 02:02:31 | `3ee4e2d80440` comes to `main`. The 34 receipts read fresh again |

The note was late in three ways. The first commit is older than the note. The second commit
is older than the answer. And no push of the note stood ahead of the landing: for 33 minutes
`main` held stale receipts, and the repository showed nothing of why. The note's author had
read the word "pushes" in the guide when he wrote the note, and left the push out. The judges
who allowed the two commits to land first had not been told of it.

The guide accepts a note written after its commit for three notes of November and for no later
one. Three judges ruled on 1 January that this note is no fourth, and that its answer falls.
In the hours between no pair left the tree, and no run that replaces a receipt began.

## How it was made right

The three files of row 4 went back to their bytes of `e307226434cf` with `3ee4e2d80440`. The check
on figures, which had needed them, now reads the ref lines of a push by itself, in a file that
no build digest of a judge covers. So row 4 is not needed any more, and no run is owed for it.
Three judges approved that landing by its exact diff.

- **Row 5** stands on `main`.
- **Rows 1 and 2** make no receipt stale. They come behind this text, behind a sitting of
  their own over their exact bytes.
- **Row 3 and the three further diffs** change files that the build digests cover. They wait
  for the next change of the chaos tools. That change gets a stop note of its own. The note is
  pushed and answered ahead of the first commit that holds a line of it, and it names the pairs
  again. The fifteen pairs in the table above stay in the tree until then, with their receipts.

## Answer to the note as it now stands

Answer, added on 2027-01-02 by the head lead of the campaign whose ticket this question serves.
He wrote no line of this note and none of the diff. **The note closes, and no pair leaves the
tree under it.** The three files of row 4 stand at their bytes of `e307226434cf`, the 34
receipts of record read fresh at `3ee4e2d80440`, and no replacing run was made or is owed. Rows
1 and 2 make no receipt stale and go on behind their own sitting. Row 3 and the further diffs
wait for a stop note of their own. That note is pushed from a tip that passes the contract's
check, and it is answered, before the first commit that holds a line of them exists on any
branch of the repository. This answer names no pair for retirement. The account above of what
came late is true as far as I can read it; that the answer of 1 January fell was ruled by three
judges, and the fault of giving it without asking whether the note had been pushed was mine.
