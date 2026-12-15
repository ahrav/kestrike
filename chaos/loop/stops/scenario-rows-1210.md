# Stop: the judges' port changed every invariant and scenario row, and the fifteen runs of record were not made again

Receipts of record on `main`, read at `820a59653b573fc1045f093382791a5f23c60e3d` on
2026-12-11. Request: name the run and receipt pairs a session may retire, fifteen pairs
with 34 receipts, and answer the three questions under "What the remake meets". Written
by a helper session of cells-start-scan-parses after the commits it asks about: no stop note preceded them.

## The finding

**The rows changed on 10 December 2026 and no run was made again.** Four commits of the
port of the chaos harness and judges from Python to the tools binary changed
`chaos/ledger.json`, and two merges brought them to `main`:

| Commit | Changed in `chaos/ledger.json` | Reached `main` in |
| --- | --- | --- |
| `42499a4a2cee` | `probe.identity` and `probe.command` of the five fence rows, from the Python probe and harness to `bash scripts/tool.sh chaos-reach-probe` and `bash scripts/tool.sh chaos-run-scenario` | `756562d4eed7`, the merge of harness-moves-rust |
| `69a72acafebb` | `enforced_by` of the fence row `ks-run-keeps-earlier-runs` | the same |
| `951725f4c226` | `judge` of each of the five invariant rows and each of the five scenario rows, from a path under `chaos/judges/` to the name of a tool | `16c8a4336cd7`, the merge of judges-tests-move-rust |
| `19ccc6ce024a` | the merge of `951725f4c226` and `69a72acafebb`, which holds both changes | the same |

The ask that started this note names `69a72acafebb` and `19ccc6ce024a`. Read on the
tree, the change that makes the 34 run receipts stale is the `judge` field that
`951725f4c226` changed and `19ccc6ce024a` carries: a receipt binds the digest of its row
and of its scenario row without their statuses, and `judge` is a field of both. Without
their statuses, the scenario rows and the invariant rows of `69a72acafebb` equal those of
the import `bf2133988`, and those of `19ccc6ce024a` equal those of `main`. The fence rows
changed at `42499a4a2cee` and `69a72acafebb`, which makes the five fence receipts stale.
The same two merges removed the Python harness and judges from the tree.

**Corrected on 13 December 2026: the receipts read stale from the import on.** A review
of the remake's commit found, and the session that made the runs reproduced, that the
paragraph above names the wrong cause. With the Python validator that each tree holds,
the contract check exits 1 with the same 60 lines, byte for byte, at the import
`bf21339884be` and at `7592e8ab22ec` of 8 December 2026: the 34 `stale-receipt`, the
15 `row-changed-after-run`, the 5 `witness-missing`, the 5 `control-missing` and the
`status-without-receipts` that `main` prints. The commits of 10 December added the
five `stale-probe` lines and no other line. So the row digests that the 34 receipts
record match the rows of `chaos/ledger.json` at none of those trees, the first commit
of this repository among them, and what first made them differ lies outside this
repository's history. The change of `judge` on 10 December changed rows that already
differed, and it does change the digests a receipt is held to: restoring the rows of
9 December clears no finding. The evidence differs as well. At `main` `d05a6694032d`,
as at the import, `run.json` and `sweep-status.json` of each of the fifteen runs do not
hash to the digests their receipts record, and `findings.json`, `history.jsonl` and
`suspects.jsonl` do. The validator does not print that difference while
`row-changed-after-run` stands. This session did not establish why the bytes differ.

The answers below were given on this note as first written. The first answer names the
pairs "made stale by `69a72acafebb` and `19ccc6ce024a`" and accepts the late note for
those two commits alone. On the corrected cause this note now holds
the answer of the owner's delegate, the side session, of 13 December 2026 at 04:50 UTC, recorded outside the repository.
The maintainers relayed its text, and the owner did not write it. It says that the
twelve pairs stand retired under the corrected cause. For these pairs it replaces
conditions 1 and 2 of the first answer, and it accepts this late note for the
staleness that stood from the import. It stands where a provisional ruling of the
maintainers of the same day stood, and it was given after the commit `60a70541d764`
that retired the twelve pairs. The pairs are the fifteen this note names by run id, each
`stale-receipt` at this note's tip. Each commit named below as the place where the
retired evidence stands keeps the files the tree held, and two of each run's five files
there do not verify against the retired receipts:
`chaos/loop/findings/retired-evidence-digests.md` holds that finding, which stays open.
Where a later section of this note
says that a `row-changed-after-run` comes from the row change of 10 December, the
difference it names stood at the import already.

**What the checks print at `main`.** The contract check with the claim check exits 1 and
prints 65 findings:

| Code | Findings | On |
| --- | --- | --- |
| `stale-receipt` | 34 | each receipt of the fifteen runs |
| `row-changed-after-run` | 15 | each run, for its scenario row |
| `stale-probe` | 5 | each fence receipt |
| `witness-missing` | 5 | each invariant row |
| `control-missing` | 5 | each invariant row |
| `status-without-receipts` | 1 | `ks-escape-2075`, status `broken` |

The receipt replay, `bash scripts/tool.sh chaos-receipt-replay`, exits 1 and prints 34
lines, one for each run receipt, each with "the scenario row differs from the row the run
started with". "The replay's lines" below holds them as printed. The pre-push checks run
the replay for a change under `chaos/` at a tip that holds the ledger and compare it with
no base (`docs/agents/ci.md`, "Pre-push checks"), so the replay fails at every tip that
holds these receipts. The validator renders no claim while a finding stands.

**The fifteen runs and their 34 receipts.** Every run was made by the Python harness and
judged by the Python judges, before the import of 26 November 2026:

| Run id | Scenario | Mode, defect | Build | Receipts and outcomes |
| --- | --- | --- | --- | --- |
| `upload-live` | `ks-upload-no-fault` | live | `9277dc4c7c8f` | `ks-upload-no-fault` held; `ks-bound-record-passes-its-checks` held |
| `upload-corrupted` | `ks-upload-no-fault` | control, `corrupted` | `9277dc4c7c8f` | `ks-upload-no-fault` held; `ks-bound-record-passes-its-checks` broken |
| `cluster-live` | `ks-cluster-link-faults` | live | `9277dc4c7c8f` | `ks-cluster-link-faults` held; `ks-bound-record-passes-its-checks` held; `ks-get-not-older-than-collected` held |
| `cluster-stale-read` | `ks-cluster-link-faults` | control, `cluster-stale-read` | `9277dc4c7c8f` | `ks-cluster-link-faults` held; `ks-bound-record-passes-its-checks` invalid; `ks-get-not-older-than-collected` broken |
| `record-upload-1-1125b` | `ks-upload-no-fault` | live | `c948fcfa86a0` | `ks-upload-no-fault` held; `ks-bound-record-passes-its-checks` held |
| `record-upload-2-1125b` | `ks-upload-no-fault` | live | `c948fcfa86a0` | `ks-upload-no-fault` held; `ks-bound-record-passes-its-checks` held |
| `record-cluster-1-1125b` | `ks-cluster-link-faults` | live | `c948fcfa86a0` | `ks-cluster-link-faults` held; `ks-bound-record-passes-its-checks` held; `ks-get-not-older-than-collected` held |
| `record-cluster-2-1125b` | `ks-cluster-link-faults` | live | `c948fcfa86a0` | `ks-cluster-link-faults` held; `ks-bound-record-passes-its-checks` held; `ks-get-not-older-than-collected` held |
| `record-escape-live-1125b` | `ks-escape-2075` | live | `c948fcfa86a0` | `ks-escape-2075` held; `ks-no-fill-admitted-after-close` broken |
| `record-escape-judged-open-1125b` | `ks-escape-2075` | control, `k9-placement-judged-open` | `c948fcfa86a0` | `ks-escape-2075` held; `ks-no-fill-admitted-after-close` broken |
| `record-loop-1-1125b` | `ks-escape-2075` | live | `c948fcfa86a0` | `ks-escape-2075` held; `ks-no-fill-admitted-after-close` broken |
| `reach-live-1125b` | `ks-reach-required-events` | live | `c948fcfa86a0` | `ks-reach-required-events` held; `ks-required-events-reached` held |
| `reach-control-1125b` | `ks-reach-required-events` | control, `requires-invalidated-of-cluster-pressure` | `c948fcfa86a0` | `ks-reach-required-events` held; `ks-required-events-reached` broken |
| `ordering-live-1125b` | `ks-ordering-figure` | live | `c948fcfa86a0` | `ks-ordering-figure` held; `ks-ordering-controls-caught` held |
| `ordering-premise-unmet-1125b` | `ks-ordering-figure` | control, `cluster-order-1-premise-unmet` | `d490e18bd0e6` | `ks-ordering-figure` held; `ks-ordering-controls-caught` broken |

Restoring the rows clears nothing. Each receipt names, under `command`, `judge` and
`harness`, files of `chaos/judges/` and `chaos/harness/` that the tree no longer holds,
and the replay judges with the tools binary: at `main` each of its 34 lines names
`key.command` and `key.judge` among the fields that differ.

**The order of the guide was not kept.** `docs/agents/chaos.md`, "When the receipts of
record are made again", asks for a stop note before the commit that makes receipts
stale, the answer of the owner or of the person a recorded owner delegation names, and
then the change with runs under new run ids. The four commits and both merges landed
with no stop note and no remake. The confirmations of 25 November 2026 accept a stop
note written after its commit for the commits three earlier notes name, and for no
later one, so this note asks for the same acceptance for the commits in the table above.

## What the remake meets

Three things stand between the answer and a tree the checks pass. Each is a question for
the answer, with this note's recommendation.

**1. The identity the contract declares.** `trusted_base` of `chaos/project.yaml` names
one identity, a Unix user with one AWS role and the owner's GitHub login, that "runs the
harness and the fence probes, writes the receipts and sets each status", and three fence
rows attribute their refusals to that role. `chaos/loop/stops/2075-fix-record.md`, item
1, records of runs made by a session of another workstream, on its own worker and under
its own role, that "Receipts probed for one principal credit no run under a contract
that names another", and that note has no answer in the tree. The session that wrote
this note is such a session: its worker is not the one the fence receipts name, its
probes would record another role and the sessions' GitHub App in place of the owner's
login, and it has run no probe. The probe of `ks-no-workflow-file-push` reads the OAuth
scopes of the token `gh` holds, and what it prints for the credential of another worker
is unknown until it runs; where it ends `probe-not-refused`, the guide starts no run.
Question: which session makes the runs, and under which identity do they count?
Recommendation: a session on the worker of the declared identity makes them, after its
fence check. Where the answer gives the runs to another worker, it says that the runs of
that worker's identity count for the record until the next freeze words the identity
again (option 2 of `2075-fix-record.md`), and what the session does when a fence probe
is not refused.

**2. The fix of several-extent-fill-promised.** The history `k9-placement-across-close` expects a pass on `main`
(`crates/kestrike/src/net/world_tests/histories/keyops.rs`), so a live run of
`ks-escape-2075` on an archive of the head is expected to hold
`ks-no-fill-admitted-after-close`, where the three retired runs hold the row's two broken
live receipts. The committed status of `ks-escape-2075` is `broken`, and the validator
then asks for a live run with a broken invariant receipt, of the latest build or of
another one. Question: which of the two records does the tree carry? (a) The guide's
order for a fix: one live run and the control on an archive of the worker without the
fix, under the rows as they stand, then the live runs on the head's archive, so that the
status stays `broken` with a usable broken run of another build and `fixed` can be
recorded later as "Statuses" of the guide states. (b) The status goes to `open` and the
tree holds the head's runs alone. Recommendation: (a), and (b) only where the session
shows that the head's `campaign` binary and harness cannot sweep an archive without the
fix. The four frozen texts that `2075-fix-record.md` names stay as they are until the next
freeze.

**3. The five fence receipts.** Each is `stale-probe`: it records the Python probe's
strings. The fence check of "Run a scenario" records each probe again, and the probe
script removes the earlier receipt first. The probe strings and the launcher's files
stand on `main`, the reviewed base. Question: may the session that makes the runs replace
the five fence receipts in its fence check? Recommendation: yes, by the session that
question 1 names, committed before its first run as the guide states.

## Options

1. **Retire the fifteen pairs and make each run again.** Fifteen runs under new run ids,
   one for each retired run with its scenario, mode and defect, on one archive of the
   branch's head after a merge of `main`, with the scratch builds that the controls of
   `ks-required-events-reached` and `ks-ordering-controls-caught` state. Thirteen sweeps
   of 120 s and the two of `ks-ordering-figure` of 600 s, 46 minutes of scheduled sweep
   time, with the builds beside them. Undo: remove the new pairs and restore the fifteen
   from `820a59653b57`, which brings back the 65 findings.
2. **Retire the fifteen pairs and make ten runs.** One live run and one control for each
   scenario, which is what `witness-missing` and `control-missing` ask for. The five
   further live runs of the rehearsal's record (`record-upload-1-1125b`,
   `record-upload-2-1125b`, `record-cluster-1-1125b`, `record-cluster-2-1125b` and
   `record-loop-1-1125b`) get no replacement, so the upload, cluster and escape
   scenarios keep one live run each where their rows' `runs_required` is 2. Undo: as
   option 1.
3. **Keep the pairs until the next freeze.** The tree stays as it is. The contract check
   keeps its 65 findings and renders no claim, and the receipt replay fails at every tip,
   so the pre-push checks refuse each push whose range changes a path under `chaos/`,
   a merge of `main` included. Undo: nothing to undo.

## Recommendation

Option 1. Each verdict the retired pairs carried is then carried by a run of the rows,
the harness and the judges that stand, and each scenario keeps the number of live runs
its record had. The retired pairs stay readable at `820a59653b57`. The answer is the
owner's, or that of the person a recorded owner delegation names for it: the
validator's messages say to remove or retire a run only with the owner.

## Answer

The answer of the owner's delegate, the side session, of 11 December 2026 at 18:36 UTC,
recorded outside the repository and relayed by the maintainers. The session that wrote
this section read the relayed text and not the record. The repository holds no other
record of the answer, and the owner did not write it.

The answer lets the session retire each run and receipt pair that this note names as
made stale by `69a72acafebb` and `19ccc6ce024a` and that the contract check prints as
`stale-receipt` at this note's tip. It has six conditions:

1. A pair that carries any other finding is outside this answer. The session names that
   pair, and it gets a stop note of its own.
2. This note, written after its commits, is accepted for those two commits, named by
   their ids, and for no other commit, from a tip whose only findings are these.
3. Each verdict carries over. The session lists each retired verdict with the verdict of
   its replacement beside it. Where a replacement's verdict differs, or the remade run
   is invalid or incomplete, the pair it would replace stays in the tree, with a finding
   under `chaos/loop/findings/` and a stop note of its own.
4. The runs are made once: under new run ids, on one archive built at the branch's head,
   with the first valid run of each kept and every attempt entered in
   `chaos/loop/log.md`. The retirement alone changes no scenario status.
5. The evidence of each retired pair stays reachable at a commit this note names, and no
   path under `frozen_paths` changes.
6. No session that writes the branch pushes around the pre-push hook.

The amendment of the owner's delegate, the side session, of 11 December 2026 at 20:02
UTC, recorded outside the repository and relayed by the maintainers. It keeps condition
6 for each session that writes the branch, and lets the driver of the campaign make the
remake's one push past the hook, with the four receipts of `ks-escape-2075` kept in the
tree under a stop of their own. The driver makes that push once five facts are shown at
the tip against a freshly fetched `main`, each with the digest of its output:

- (a) the hook refuses on the receipt replay row and the contract check row alone, and
  each of the two outputs holds only lines that `main`'s same row prints, about the held
  runs;
- (b) the removed run and receipt directories equal the list this note names for
  retirement;
- (c) the commit holds the verdict table, with each retired verdict unchanged in its
  replacement;
- (d) no new run id exists on `main`, and `chaos/loop/log.md` lists every attempt;
- (e) the range changes no ledger row, judge, harness or frozen path, and leaves
  `chaos/READINESS.md` byte for byte as `main` has it, since the render exits 1 while
  the held receipts' findings stand.

The effect on the claim: `chaos/READINESS.md` keeps the counts and the build it has on
`main`, which describe the retired runs, until the route of the held receipts renders
it again.

**The answer read against this note.** Four points stand between the answer's words and
the tree at this note's first tip, `e7823834960b`. The session that makes the runs takes
each open point to the maintainers before it retires a pair.

- *The commits.* The answer names `69a72acafebb` and `19ccc6ce024a`. In the table of
  "The finding", the `judge` change was written at `951725f4c226`, the branch merge
  `19ccc6ce024a` carries it, and it reached `main` in `16c8a4336cd7`, the merge of
  judges-tests-move-rust; `69a72acafebb` changed one fence row. So the fifteen pairs are the pairs this
  note names under `19ccc6ce024a`. The acceptance of condition 2 names the ids of two of
  the table's four commits, and `951725f4c226` and `42499a4a2cee` are outside it.
- *The findings.* At the tip the contract check prints `stale-receipt` for each of the
  34 receipts, so each of the fifteen pairs meets the answer's second test. It also
  prints one `row-changed-after-run` for each of the fifteen runs, from the same row
  change, and 16 findings that name a fence or a row: 5 `stale-probe`,
  5 `witness-missing`, 5 `control-missing` and 1 `status-without-receipts`. Read by the
  letter, condition 1 then puts every pair outside the answer, and the tip has findings
  beside "these" of condition 2. Whether `row-changed-after-run` is another finding in
  the sense of condition 1 is the delegate's to say.
- *The runs of `ks-escape-2075`.* Conditions 3 and 4 settle question 2 of "What the
  remake meets": one archive at the head, and the status stays `broken`. On that archive
  a live run is expected to hold `ks-no-fill-admitted-after-close`, which
  `record-escape-live-1125b` and `record-loop-1-1125b` broke. Those two pairs then stay
  in the tree under condition 3, their four receipts stay stale, and the receipt replay
  fails on them at the tip that holds the other replacements. The amendment of 20:02 UTC
  answers this: the four receipts it keeps are read here as the two receipts of each of
  those two runs, and the driver's one push carries the other replacements.
- *Questions 1 and 3.* The answer says nothing of the identity under which the runs
  count or of the five fence receipts. "Answer on the fence `ks-no-workflow-file-push`"
  below holds the later answer on both.

**What retires and what stays.** The maintainers took the first two points as this note
reads them, relayed on 11 December 2026 at 23:07 UTC: the pairs of the answer are the
fifteen this note names under `19ccc6ce024a`, and a `row-changed-after-run` from the
same row change is no other finding in the sense of condition 1. Twelve pairs retire,
each once both verdicts of its replacement carry, as condition 3 asks:

`upload-live`, `upload-corrupted`, `cluster-live`, `cluster-stale-read`,
`record-upload-1-1125b`, `record-upload-2-1125b`, `record-cluster-1-1125b`,
`record-cluster-2-1125b`, `reach-live-1125b`, `reach-control-1125b`,
`ordering-live-1125b` and `ordering-premise-unmet-1125b`.

The held receipts are read from the contract check at `main`
`c8cfc38b551a4b955f65ef34e5b320e29de1fdd6`, whose 65 lines equal those at this note's
base byte for byte. It ties three runs and six receipts to `ks-escape-2075`:

```text
record-escape-judged-open-1125b: stale-receipt: ks-escape-2075: the row or its scenario changed since the judgement
record-escape-judged-open-1125b: stale-receipt: ks-no-fill-admitted-after-close: the row or its scenario changed since the judgement
record-escape-live-1125b: stale-receipt: ks-escape-2075: the row or its scenario changed since the judgement
record-escape-live-1125b: stale-receipt: ks-no-fill-admitted-after-close: the row or its scenario changed since the judgement
record-loop-1-1125b: stale-receipt: ks-escape-2075: the row or its scenario changed since the judgement
record-loop-1-1125b: stale-receipt: ks-no-fill-admitted-after-close: the row or its scenario changed since the judgement
```

The validator's list holds whole, by the maintainers' word of 11 December 2026 at 23:13
UTC. All three pairs stay in the tree under a stop of their own, whatever the verdicts
of a remade run: the two live runs `record-escape-live-1125b` and
`record-loop-1-1125b`, whose four receipts the amendment names, and the control
`record-escape-judged-open-1125b`, one pair more than the amendment names. Any other
pair whose remade verdict differs stays as well, by condition 3. The delegate's answer
of 13 December 2026 at 04:28 UTC set all three pairs down: "The three pairs of
`ks-escape-2075`, set down on 13 December 2026" below records it.

## Answer on the fence `ks-no-workflow-file-push`

**The fence check.** On 11 December 2026 at 22:54 UTC the five fences were probed on the
worker that makes the runs, at `main` `604463cecdad`. Four were refused, under the
identity the probe printed: the Unix user, the worker's role and the campaign's GitHub
App installation for `ahrav/kestrike`. The probe of `ks-no-workflow-file-push` exited 2:
"reach: github.com reported no OAuth scope list for this token, as for a fine-grained or
app token, so this probe cannot bound it". The contract check behind those probes
printed `probe-not-refused` for that fence. The guide starts no run behind that finding
and asks the owner or the workstream's lead.

**The answer.** The answer of the owner's delegate of 11 December 2026 at 23:18 UTC,
recorded outside the repository. The maintainers relayed its text to the session that
wrote this section, and the owner did not write it. It refuses the option of making the
runs under the campaign's token as it stood: the runs build and execute tools from the
working tree, and under a token that may write workflow files they could write workflow
files to a public repository. That the runs push nothing describes behaviour, and no
probe checks it. Its six points:

1. The remake's runs go under an installation token minted for them with no
   `workflows` permission, no `administration` permission and its repositories limited
   to `ahrav/kestrike`. The token's value goes into no file, note, log or pull request.
2. This is a named waiver of the guide's gate, "Start no run until each of those probes
   exits 0" (`docs/agents/chaos.md`, "Run a scenario"), for this one fence and for the
   remake's runs alone. Under any installation token the probe's `token-scope` finds no
   `X-OAuth-Scopes` header and exits 2, so the evidence of the mint stands in place of
   the probe. **The probe of `ks-no-workflow-file-push` has not passed.**
3. The evidence is filed with this note and not under `chaos/receipts/fences/`: the
   permission names and the repository list of the mint's response, with no value, and
   a comparison made inside one process which records that the active credential of
   `gh` equals the minted token, as the word "equal" with no value, with the identity
   probe's line. The owner's OAuth token is not the active credential of `gh` during
   the runs.
4. An installation token lasts one hour, so each new mint repeats points 1 and 3.
5. The other four fences are probed again under the reduced token before the first run
   and must be refused as at 22:54 UTC.
6. This note names the route that mints the token as unfenced reach, since whatever
   mints this token can mint one with the `workflows` permission. It records that the
   identity text of `chaos/project.yaml` and `enforced_by` of the fence's row describe
   the owner's OAuth token and are stale under the App. Both go to a stop of their own,
   on an amendment of the probe, by the route of an edit under `frozen_paths`, which
   does not hold the runs.

The runs may start once points 1, 3 and 5 stand.

**What stood for the first make.** The campaign's driver minted the reduced token on
11 December 2026 at 23:35 UTC and minted it again every 30 minutes. Under it the four
other fences were probed again at 23:37 UTC, in a worktree of `main` `c8cfc38b551a`, and
each was refused. Twelve runs were made under it between 23:56 UTC and 00:38 UTC on
12 December. "The remake of 12 December 2026" below says why the tree keeps none of
them.

**What stands for the runs this note keeps.** The driver minted the reduced token again
on 12 December 2026 at 22:34:19 UTC, with no `workflows` permission, no
`administration` permission and `ahrav/kestrike` as its one repository, and mints it
again every 30 minutes while the runs stand. The active credential of `gh` compared
equal to it at 22:34:22 UTC. Under it the four other fences were probed again between
22:35:23 and 22:35:28 UTC, on the worker that makes the runs, in a worktree of `main`
`d05a6694032d`, and each was refused:

```text
ks-fleet-compute-is-unreachable: refused as 'unix user tsw; aws role <the worker's role>; github app installation (ahrav/kestrike)' (exit 1)
ks-fleet-object-storage-is-unreachable: refused as 'unix user tsw; aws role <the worker's role>; github app installation (ahrav/kestrike)' (exit 1)
ks-no-new-paid-resource: refused as 'unix user tsw; aws role <the worker's role>; github app installation (ahrav/kestrike)' (exit 1)
ks-run-keeps-earlier-runs: refused as 'unix user tsw; aws role <the worker's role>; github app installation (ahrav/kestrike)' (exit 2)
```

The lines are the probe script's, with the role's name replaced by the words in angle
brackets: the campaign keeps the names of its workers' roles out of this repository.
The role the probes printed is not `bsw-ct1-worker-host`, the role that `trusted_base`
and `enforced_by` of the three AWS fence rows name.

**The evidence of the mint.** `chaos/loop/stops/scenario-rows-1210-reduced-token.jsonl`,
beside this note, holds it. Each line but the last is one mint, as the campaign's driver
recorded it, byte for byte: `minted_at` and `expires_at`, the permission names with
their levels under `permissions`, the repository list under `repositories` with
`repository_selection`, and under `gh_active_credential` the word "equal", the result of
a comparison inside one process of the active credential of `gh` with the minted token,
made at `compared_at`. Both lines hold `parameter_version`, 11 and 12; the second line
alone holds `gh_version`, 12, and the first holds no such field. The driver's record
says no more of either field than its value. The file holds no value of a token and no
name of the place that keeps one. The last line is this session's copy of the identity
line that the four refusals print, with the role's name replaced. The file holds two
mints, of 2026-12-12T22:34:19Z and 2026-12-12T23:05:42Z, each lasting one hour, with the
comparisons of 22:34:22Z and 23:07:44Z. The twelve runs started and ended between
2026-12-12T22:46:26Z and 2026-12-12T23:27:34Z, inside the first mint's hour. The second
mint fell inside the run `reach-control-1212b`, and its comparison was made 21 seconds
after the launch of `ordering-live-1212b`. Which of the two tokens `gh` held between
that mint and its comparison is not recorded. Both have the same permissions: `actions`
write, `checks` read, `contents` write, `issues` write, `metadata` read, `pull_requests`
write and `statuses` write, for `ahrav/kestrike` alone, with no `workflows` and no
`administration`.

**What the tree carries for the fences.** Nothing under `chaos/receipts/fences/` changes
in the remake. The five fence receipts stay the ones `main` has, and the contract check
keeps printing `stale-probe` for each of the five as it does at `main`. No receipt
stands in for `ks-no-workflow-file-push`: the record of its boundary is the evidence of
the mint beside this note.

**A departure from the guide, under the delegate's answer of 13 December 2026.** "Run a
scenario" of
`docs/agents/chaos.md` says to commit the new fence receipts before the session's first
run. The four probes of 22:35 UTC wrote four receipts, and each stays outside the
repository, because its identity line names the worker's role and the project keeps
runner names out of public text. The role stands in a second field of three of the
four: the receipts of `ks-fleet-object-storage-is-unreachable`,
`ks-fleet-compute-is-unreachable` and `ks-no-new-paid-resource` hold it in `output` as
well, the refusal line the probe recorded, and the receipt of
`ks-run-keeps-earlier-runs` holds it in the identity line alone. The fence check of
these runs ran with them on the
worker before the first run of `-1212b`: the probes wrote them between 22:35:23 and
22:35:28 UTC, each refused, and `upload-live-1212b` launched at 22:46:26 UTC. Each
receipt, by the SHA-256 of its file as the probe wrote it and by its verdict:

| Fence | Probed | Verdict | SHA-256 of the receipt |
| --- | --- | --- | --- |
| `ks-fleet-object-storage-is-unreachable` | 2026-12-12T22:35:23Z | refused, exit 1 | `5b2785cd7c578400f4317da26e25506f3d6a7c420c346de50f72e6c7d95b44d7` |
| `ks-fleet-compute-is-unreachable` | 2026-12-12T22:35:25Z | refused, exit 1 | `1061243f6ef4fa78d9b347720337567cbe3aea736149da3282ccd92bac639891` |
| `ks-no-new-paid-resource` | 2026-12-12T22:35:27Z | refused, exit 1 | `e58084635b00e6ea35858eedbca9929359a299875c6f1b072eb9eee6ea7c8cc8` |
| `ks-run-keeps-earlier-runs` | 2026-12-12T22:35:28Z | refused, exit 2 | `6d401511e8e1575a2942bae44f60bbaa4ac6a8a356fcc71ee65fc3a5563e216e` |

Each verdict is the receipt's `refused`, true in all four, with its `exit_status`. The
tree shows the four refusals by the lines above and these digests alone, and it keeps
the five `stale-probe` findings. The four files stay on the host unchanged, as host
evidence. Their place: the evidence the campaign keeps for cells-start-scan-parses, in the set named
`reduced-token-2235`, each file named for its fence. No copy of them is committed,
since an edited identity line changes the digest: a receipt committed with another
identity line has another digest than the one above. **The fence record of the remade
runs is unverified from the repository** until a follow probes the four fences again
under the reduced token and commits new receipts that name no role in any field. If
the host files stop matching the digests above before that follow lands,
the twelve runs are made again. "Answers of 13 December 2026 on the corrected cause and
on the fence receipts" below holds the delegate's answer in full, and beside it the
follow's owner, minute and due time, which the follow's owner named. Read once on 13 December
2026, in a scratch copy of the tree of `2a94fa851794`, with the four files in
place of the tree's: the contract check printed 4 lines, the tree's 8 without the
`stale-probe` lines of those four fences. What the contract check prints for a receipt
of a new probe is not read; the line of `ks-no-workflow-file-push` clears as "The
claim" below states.

The delegate's waiver of 11 December names one fence, `ks-no-workflow-file-push`; its
point 5 asks that the four other fences be refused under the reduced token before the
first run and says nothing of where their receipts stand. On that departure this note
now holds
the answer of the owner's delegate, the side session, of 13 December 2026 at 04:50 UTC, recorded outside the repository:
the twelve replacement runs stand, as attested and unverified from the repository. It
stands where a provisional exception of the maintainers of the same day stood. The
waiver of record for `ks-no-workflow-file-push` stays as it reads, for that one fence
and these runs, and the answer approves neither the identity the probes ran under nor
a change to the guide. Question 1 is answered only as far as point 6 goes: the
identity texts are stale for these runs and go to a stop of their own,
`chaos/loop/stops/app-identity-1212.md`.

**Unfenced reach, as point 6 asks.** The route that mints the reduced token is outside
every fence of this contract: the party that mints a token without the `workflows`
permission can mint one with it, and no probe bounds that party. `trusted_base` of
`chaos/project.yaml` names the owner's GitHub login and one AWS role as the identity
that runs the harness, and `enforced_by` of `ks-no-workflow-file-push` describes the
OAuth scopes of the owner's token. Both texts are stale for runs made under the App on
this worker. So is `enforced_by` of `ks-fleet-object-storage-is-unreachable`,
`ks-fleet-compute-is-unreachable` and `ks-no-new-paid-resource`, which attributes each
refusal to the role `trusted_base` names, where the probes of these runs printed
another role. All are frozen, so they change by the route of an edit under
`frozen_paths`, with an amendment of the probe, under a stop of their own:
`chaos/loop/stops/app-identity-1212.md`, which is open.

## Answer on the tests that read the retired runs

**The finding.** The first make of 11 and 12 December removed the twelve retired run
directories, and 33 cases of the tools crate that pass at `main` then failed: three
cases of `crates/kestrike-tools/src/chaos_judges/core/retry_tests.rs`, which read five
evidence files of the run `cluster-stale-read` from `chaos/runs/` in the working tree,
and 30 cases of the `tools` test target, whose recorded corpora under
`crates/kestrike-tools/tests/chaos_recorded/` name the five evidence files of each of
the fifteen runs of record by path and blob id. `retry_tests.rs` is a path under
`frozen_paths`, so condition 5 of the first answer kept the remake from changing it.

**The answer.** The answer of the owner's delegate of 12 December 2026 at 02:03 UTC,
recorded outside the repository. The maintainers relayed its text to the session that
wrote this section, and the owner did not write it. Its points:

1. The five files `retry_tests.rs` reads have the same blobs at
   `7592e8ab22ec6810fe3fce64e2ad1d23224842c1`, an ancestor of `main` and the commit at
   which the corpora were recorded. The test, and the corpora's base files through
   their support code, read each file from that commit with the blob check, in place of
   the working tree. The corpora stay byte for byte as they are, and the old evidence
   gets no closed record of its own.
2. Condition 5 is amended for one file. `retry_tests.rs` may change by the route of an
   edit under `frozen_paths`, and only to read those five files from that commit, with
   no assertion, offset or patch value changed.
3. The edit passes before and after the remake. It lands first, as a freeze of its
   own, and the remake's one push then changes no frozen path.
4. Every reader of `chaos/runs/` in the tools crate is listed first, and each is moved
   to the history read or named with the reason it stays.
5. The build script of the tools crate leaves `*_tests.rs` out of the judges' digest
   set, so the edit leaves every receipt current.
6. Moving the old evidence to a closed record, with the corpora and the test pointed
   at it, is the fallback if the history read cannot pass at that commit.

**What stands.** The edit is on `main` since the merge of judges-read-recorded-runs on 12 December 2026,
`4ff792028a0687beeafcc5ad3c843eadc82d903b`, and the branch that holds this note has it
through its merge of `main`. `retry_tests.rs` and
`crates/kestrike-tools/tests/chaos_recorded/support.rs` read each path below
`chaos/runs/` with `git show` from `7592e8ab22ec6810fe3fce64e2ad1d23224842c1` and hold
it to the blob its corpus names. The diff of `retry_tests.rs` in that edit has the
SHA-256 `c7c41ab7375fc518890e416223d13d348d2d99560121e2e7ce43eeb5a1462389`, read with
`git diff b4ad70ceea42^ b4ad70ceea42` on that path. The commit that holds this section
changes no file of the tools crate. "The remake of 12 December 2026" below gives the
counts of the judges' cases and of the `tools` target's chaos cases on its tree.

## Answer on the replay row and the judges' digest

**The finding.** The receipts of the first make went stale within two hours of their
runs. A judge's build digest covered the whole of `Cargo.lock`, and `bcda94ecc` added
one line to the dependency list of `campaign-monitor` on `main`. At the first make's
commit merged with that `main`, the receipt replay printed 34 lines: the six of the
held pairs and all 28 new receipts, each differing in `key.judge` alone. The replay
row of the pre-push checks compares with no base, so it refused every push whose range
changed a path under `chaos/`, the remake's own among them.

**The answer.** The answer of the owner's delegate of 12 December 2026 at 05:20 UTC,
recorded outside the repository. The maintainers relayed its text, and the owner did
not write it. `docs/DECISIONS.md` quotes its words in full under "Judges and receipts",
in the entry of 2026-12-12 on the build digest's two projections. Its points:

1. The hook's replay row compares its lines with the base's. That ends the standing
   refusal of pushes. It leaves `main`'s receipts stale, the findings in place and the
   claim unrendered, so a second frozen change is owed for the receipts of record.
2. That second change narrows the judges' digest to what the chaos tools build from.
   Its `Cargo.lock` part hashes the lock file's `version` header and the entries
   reached from the `kestrike-tools` entry through every `dependencies` list, the
   root's dev-dependencies kept, read from the lock file itself. It fails closed on a
   reached entry with no `checksum`, on an ambiguous dependency string and on a
   `[metadata]` table. Its workflow part hashes the one `STABLE` line that
   `scripts/tool.sh` reads.
3. The second option put to the delegate is refused: a replay runs the tip's build, so
   it vouches for itself.
4. The order: both changes land by the route of an edit under `frozen_paths`, the runs
   are made again once after both, and the retirement of the stale pairs then
   proceeds.
5. `frozen_paths` compares the whole `Cargo.lock`, so each change of the lock file
   reads `frozen-path-changed` under `--freeze-commit`, and the digest change states
   how the claim of record treats that.

**What stands.** The digest change is on `main` since the merge of hash-tools-packages-lock on
12 December 2026 at 22:25 UTC, `c9a158b2f71091e40afc90c3c6bff23ff7b2cdc7`. The hook's
comparison is compare-receipt-replays-diagnostics, a draft that `main` does not hold. The maintainers ruled on
12 December 2026, relayed to the session that wrote this section, that the runs are
made again once behind the digest change and that compare-receipt-replays-diagnostics goes on as a change of its own.
So point 4 holds for one of its two changes. The change compare-receipt-replays-diagnostics changes
`crates/kestrike-tools/src/hook/plan.rs`, a file the judges' digest hashes whole
(`CHAOS_FILES` of `crates/kestrike-tools/build.rs`), so its merge changes the digest of
every receipt this remake adds; its description says the same of `main`'s receipts.
The delegate's answer of 13 December 2026 at 05:56 UTC amends the order of point 4, and
the remake stands behind hash-tools-packages-lock alone: "What rests on the maintainers' words" below
holds its terms. The change compare-receipt-replays-diagnostics was closed on 13 December 2026 without landing, so `main` holds
the digest change alone and the sentences above describe a merge that did not happen.

## The remake of 12 December 2026

Twelve runs were made again, once each, between 2026-12-12T22:46:26Z and
2026-12-12T23:27:34Z, on the worker and under the reduced token that "Answer on the
fence `ks-no-workflow-file-push`" describes. Each is the first attempt under its run id,
each was valid, and each is the run kept. The commit that holds this section adds the
twelve runs with their 28 receipts and removes the twelve retired pairs.
`chaos/loop/log.md` lists every attempt.

**The first make, which the tree does not hold.** A helper session of cells-start-scan-parses made the
twelve runs a first time between 2026-12-11T23:56Z and 2026-12-12T00:38Z, under run ids
that end in `-1211` and `-1212`. Its commit reached no branch of the repository. It
removed evidence that 33 cases of the tools crate read, and a line that `main` took in
`Cargo.lock` two hours later made its 28 receipts stale. The two answers of 12 December
above treat both causes. `chaos/loop/log.md` enters each of its twelve attempts with its
times, its launcher's exit and its receipts' outcomes: all 28 read as the retired
receipts read and as the receipts of this section read. So each run kept here is the
second sweep made for its retired pair. Condition 4 of the first answer keeps the first
valid run of each; point 4 of the answer of 05:20 UTC orders the runs made again after
both of its changes, and the runs kept were made again behind hash-tools-packages-lock alone, as "What
rests on the maintainers' words" below states. No run, receipt or build of the first
make is used here.

**The builds.** All from commit `db35d6a6c5bef762b2fcadd1f2dee871aea3845c`, the branch's
head after its merge of `main` `d05a6694032da241f4e1bc9c7f2b60374734ea69`, which holds
both changes the answers of 12 December name as landed:

| Build | Digest | Used by |
| --- | --- | --- |
| the archive, `CARGO_PROFILE_DEV_OPT_LEVEL=3 campaign sim archive` on the clean tree | build `728a4d44021e4eae8e2407d69e87b7526251fffb51a8394a7e78ed3d0edd90a5` | eleven runs |
| the `campaign` binary, `cargo build --release --locked -p campaign-supervisor` | SHA-256 `c4640c166a98a337f0fc1e76ecde685d6d57e6c4d243c7b2e967539acf96e57b` | eleven runs |
| the reach control's `campaign` binary, the same command in a scratch copy with the one change `control.how` of `ks-required-events-reached` states | SHA-256 `d8c9851e6aec281e977914cd9942dd847660850b461e25312ad851d97c3e9969` | `reach-control-1212b` |
| the ordering control's archive, in a scratch copy with the one line `control.how` of `ks-ordering-controls-caught` states | build `b89df0d622f86f382e0581a146027b31f9c1182440132b5142b58a182f347d11` | `ordering-premise-unmet-1212b` |

Both scratch copies held the `Cargo.lock` of the live build, byte for byte. The live
archive's build record reads `dirty` false; the ordering control's reads `dirty` true,
for its one changed line.

**The verdicts.** Each retired receipt's recorded verdict stands beside the verdict of
its replacement's receipt, one row a receipt, each read from the field `key.outcome` of
the receipt: the retired ones at `main` `d05a6694032d`, the replacements in the tree.
All 28 are equal. A retired verdict is the one its receipt recorded; two of each
retired run's five evidence files do not hash to that receipt's digests
(`chaos/loop/findings/retired-evidence-digests.md`):

| Retired run | Replacement | Mode, defect | Row | Retired receipt's recorded verdict | Replacement receipt's verdict |
| --- | --- | --- | --- | --- | --- |
| `upload-live` | `upload-live-1212b` | live | `ks-bound-record-passes-its-checks` | held | held |
| `upload-live` | `upload-live-1212b` | live | `ks-upload-no-fault` | held | held |
| `upload-corrupted` | `upload-corrupted-1212b` | control, `corrupted` | `ks-bound-record-passes-its-checks` | broken | broken |
| `upload-corrupted` | `upload-corrupted-1212b` | control, `corrupted` | `ks-upload-no-fault` | held | held |
| `cluster-live` | `cluster-live-1212b` | live | `ks-bound-record-passes-its-checks` | held | held |
| `cluster-live` | `cluster-live-1212b` | live | `ks-cluster-link-faults` | held | held |
| `cluster-live` | `cluster-live-1212b` | live | `ks-get-not-older-than-collected` | held | held |
| `cluster-stale-read` | `cluster-stale-read-1212b` | control, `cluster-stale-read` | `ks-bound-record-passes-its-checks` | invalid | invalid |
| `cluster-stale-read` | `cluster-stale-read-1212b` | control, `cluster-stale-read` | `ks-cluster-link-faults` | held | held |
| `cluster-stale-read` | `cluster-stale-read-1212b` | control, `cluster-stale-read` | `ks-get-not-older-than-collected` | broken | broken |
| `record-upload-1-1125b` | `record-upload-1-1212b` | live | `ks-bound-record-passes-its-checks` | held | held |
| `record-upload-1-1125b` | `record-upload-1-1212b` | live | `ks-upload-no-fault` | held | held |
| `record-upload-2-1125b` | `record-upload-2-1212b` | live | `ks-bound-record-passes-its-checks` | held | held |
| `record-upload-2-1125b` | `record-upload-2-1212b` | live | `ks-upload-no-fault` | held | held |
| `record-cluster-1-1125b` | `record-cluster-1-1212b` | live | `ks-bound-record-passes-its-checks` | held | held |
| `record-cluster-1-1125b` | `record-cluster-1-1212b` | live | `ks-cluster-link-faults` | held | held |
| `record-cluster-1-1125b` | `record-cluster-1-1212b` | live | `ks-get-not-older-than-collected` | held | held |
| `record-cluster-2-1125b` | `record-cluster-2-1212b` | live | `ks-bound-record-passes-its-checks` | held | held |
| `record-cluster-2-1125b` | `record-cluster-2-1212b` | live | `ks-cluster-link-faults` | held | held |
| `record-cluster-2-1125b` | `record-cluster-2-1212b` | live | `ks-get-not-older-than-collected` | held | held |
| `reach-live-1125b` | `reach-live-1212b` | live | `ks-reach-required-events` | held | held |
| `reach-live-1125b` | `reach-live-1212b` | live | `ks-required-events-reached` | held | held |
| `reach-control-1125b` | `reach-control-1212b` | control, `requires-invalidated-of-cluster-pressure` | `ks-reach-required-events` | held | held |
| `reach-control-1125b` | `reach-control-1212b` | control, `requires-invalidated-of-cluster-pressure` | `ks-required-events-reached` | broken | broken |
| `ordering-live-1125b` | `ordering-live-1212b` | live | `ks-ordering-controls-caught` | held | held |
| `ordering-live-1125b` | `ordering-live-1212b` | live | `ks-ordering-figure` | held | held |
| `ordering-premise-unmet-1125b` | `ordering-premise-unmet-1212b` | control, `cluster-order-1-premise-unmet` | `ks-ordering-controls-caught` | broken | broken |
| `ordering-premise-unmet-1125b` | `ordering-premise-unmet-1212b` | control, `cluster-order-1-premise-unmet` | `ks-ordering-figure` | held | held |

Every run records `complete` true, `left_a_process` 0 and `archive_verified` true. The
sweep of `reach-control-1212b` exited 1, as a reach control's sweep does; every other
sweep exited 0.

**What left the tree and where it stands.** The twelve run directories and the twelve
receipt directories of the retired runs named under "What retires and what stays". They
stand at `main` `d05a6694032da241f4e1bc9c7f2b60374734ea69` and at the first parent of
the commit that holds this section. The tools crate's cases read the evidence of the
retired runs from `7592e8ab22ec6810fe3fce64e2ad1d23224842c1`, as "Answer on the tests
that read the retired runs" states.

**What stayed in the remake's commit.** The three pairs of `ks-escape-2075` stayed as
`main` has them, under the stop `chaos/loop/stops/escape-pairs-1210.md`. No run of
`ks-escape-2075` was made again: beside the stale pairs, a live run of the head that
holds its invariant would give the status `broken` a finding that `main` does not
print. The three pairs left the tree on 13 December 2026, as "The three pairs of
`ks-escape-2075`, set down on 13 December 2026" below records.

**The checks on the remake's tree.** The contract check exits 1 with 17 lines, each a line that
`main` prints: 6 `stale-receipt` and 3 `row-changed-after-run` for the three held pairs,
`witness-missing` and `control-missing` for `ks-no-fill-admitted-after-close`,
`status-without-receipts` for `ks-escape-2075`, and the 5 `stale-probe` lines of the
fences. The receipt replay exits 1 with 6 lines, the six receipts of the held pairs, each
a line that `main` prints; the 28 new receipts replay equal. At `main` the two commands
print 65 and 34 lines. The judges' cases,
`cargo test --locked --package kestrike-tools --lib -- chaos_`, end with 669 passed and
none failed, and `cargo test --locked -p kestrike-tools --test tools -- chaos_` with 173
passed and none failed. Each command ran once on an aarch64 Linux worker.

**The claim.** While those findings stand the render exits 1 and writes no claim, so
`chaos/READINESS.md` is byte for byte the file `main` has. It keeps the counts and the
build of the retired runs. Two groups of findings hold the render: the twelve lines of
the three held pairs and their rows, under `chaos/loop/stops/escape-pairs-1210.md`, and
the five `stale-probe` lines of the fences, under
`chaos/loop/stops/app-identity-1212.md`. An answer to either stop clears no finding by
itself. The claim describes the twelve runs of this section only once the records
behind both groups pass and a render exits 0. The finding of `ks-no-workflow-file-push`
clears only through an amended probe or a probe under another credential, since its
probe exits 2 under every installation token.

**What the mint evidence covers.** Ten launches, from `upload-live-1212b` to
`reach-control-1212b`, follow the first mint's comparison and precede the second mint.
`ordering-premise-unmet-1212b` follows the second mint's comparison.
`ordering-live-1212b` launched at 23:07:23Z, between the second mint of 23:05:42Z and
its comparison of 23:07:44Z: for that span the record does not say which of the two
tokens `gh` held, and the second mint has no identity line of its own. Both tokens
record the same permissions and the one repository, which bounds what the unrecorded
span could reach. Point 3 of the fence answer is therefore shown for eleven launches
and is open for `ordering-live-1212b`.

**The push of this section's commit.** On an aarch64 Linux worker the pre-push checks
ran whole on a plain push of `60a70541d764` over the branch's remote head
`0431847c5c08`, which is the base the paired rows compared. One row refused: the
receipt replay, with the six lines of the held runs. The contract row passed its
comparison, "findings: tip 17, base 65", and the judges' row read "failing cases: tip
0, base 0". The contract row's 17 lines hold the five `stale-probe` lines of the
fences beside the twelve of the held runs and their rows; they are no lines of a
refusing row. The session made no push around the hook. The campaign's driver placed
the commit on the branch once, under the amendment of 20:02 UTC, on five facts shown at
that tip against a freshly fetched `main`. The campaign keeps those facts and the
digest of each output outside the repository.

**What rests on the maintainers' words.** Three readings behind this section are the
maintainers', relayed to the sessions, and this note can cite no words of the delegate
and no recorded owner delegation for them: that a `row-changed-after-run` of a retiring
pair is no other finding in the sense of condition 1 (11 December, 23:07 UTC; the
reading speaks of "the same row change", and the correction under "The finding" shows
that the rows differed from the import on);
that the control pair of `ks-escape-2075` stays with the two live pairs (11 December,
23:13 UTC); and that the runs are made again behind hash-tools-packages-lock alone, where point 4 of the
answer of 05:20 UTC orders them after both changes (12 December, relayed with the task
of the session that made the runs). The order of the remake no longer rests on the
third reading. It rests on
the answer of the owner's delegate, the side session, of 13 December 2026 at 05:56 UTC, recorded outside the repository,
which is yes: "The order of the answer of 12 December at 05:20 is amended, and the
remake stands behind [hash-tools-packages-lock] alone." The maintainers relayed its text to the helper
session of cells-start-scan-parses that wrote these lines. That session read the relayed text and not
the record, and the owner did not write it. The answer was given after the runs were
made and after the commit `60a70541d764`, which added them. Its five terms follow word
for word; a bracket stands where the answer names a record of the campaign, and a
bracket that holds the name of a piece of work stands where the answer, or a report
quoted below, gives that work's tracker number:

> (1) The order "once after both" was an order of economy: both changes edit inputs of
> the judges' digest, so one remake behind both would have stayed current. It set no
> condition on what makes a remade receipt true. A receipt is current where the digest
> it records equals the digest of the tree it stands in, and the validator checks that
> at every tip and prints `stale-receipt` where it differs.
>
> (2) Conditions, read at the head that holds the citing commit and written in the
> landing line: (a) at that head joined with `main`'s tip, the validator names no
> finding that `main`'s tip lacks and no `stale-receipt` on a remade pair, and either
> the read is on the exact commit that merges or the landing line records that `main`'s
> tip stood unmoved between the read and the merge; (b) every evidence file of the
> remade runs hashes to its receipt.
>
> (3) If [compare-receipt-replays-diagnostics]'s final diff changes a digest input and it lands, the remade receipts
> read `stale-receipt` from that commit, and a second remake follows its landing under
> the same conditions, with the `incomplete` term of the answer of 12 December at 23:13
> among its push terms. `main`'s chaos claim stays unrendered after [twelve-stale-runs-record] in either
> branch, and no record calls a stale receipt current.
>
> (4) If [compare-receipt-replays-diagnostics] is closed under [a question of the campaign], no second remake is owed
> on its account; the head lead reports in one line whether the push hook still refuses
> on the lines that remain at [twelve-stale-runs-record]'s landing.
>
> (5) Nothing else of the delegate's earlier answers is loosened.

The citing commit of term (2) is the commit that holds these lines. The reads of that
term are made at the head that holds it and are written in the landing line, which the
tree does not hold.

Term (3) has no case left. The change it names, compare-receipt-replays-diagnostics, the change to the replay row of
the pre-push checks, was closed on 13 December 2026 without landing. It changed no
digest input on `main`, the remade receipts did not go stale on its account, and no
second remake is owed for it. Term (4) gives the same result where compare-receipt-replays-diagnostics is closed under a
question of the campaign; the pull request reads closed by the maintainers' ruling and
unmerged, and the question it was closed under is not in this tree. Term (3) also names
"the `incomplete` term of the answer of 12 December at 23:13" among the push terms of
that second remake. No file of this repository holds an answer of that minute. The
words stay above because the answer is quoted whole, and nothing in this note or in the
log rests on them: the remake they would have governed is not owed, so no push term is
read from an answer the tree does not hold.

Term (4) attaches a report to that closing: the head lead says in one line whether the
push hook still refuses on the lines that remain at twelve-stale-runs-record's landing. The change twelve-stale-runs-record, the pull
request of the remake, merged into `main` on 13 December 2026 at 07:12 UTC as
`e52c9838623d`. The head lead's report of 13 December 2026 at 09:16 UTC, recorded
outside the repository, gives it. A lead of the campaign relayed its text to the
session of cells-start-scan-parses that wrote these lines, and that session read the relayed text and
not the record. Its words:

> at [twelve-stale-runs-record]'s landing the push hook refuses on none of the lines that remain. Main's
> contract check prints 8 lines, which a range compares as base lines, and its receipt
> replay prints none. The first plain push under chaos/ after the landing,
> 53602db04c70 at 08:28, passed the hook, and so did fd590f9bbf2d at about 09:08.
> [compare-receipt-replays-diagnostics] closed under the maintainers' ruling at 07:02, so no second remake is owed on
> its account.

Its times are UTC, and the two commits it names are commits of the change that holds
these lines.

The delegate's answers of 13 December 2026 stand
where the other two readings and two provisional rulings of the maintainers stood. The
answer of 04:50 UTC says that the twelve retirements stand under the corrected cause
("The finding") and replaces conditions 1 and 2 of the first answer for these pairs,
so the first reading no longer bears on their retirement. The same answer says that
the remade runs stand while the four fence receipts of 22:35 UTC are outside the
repository ("Answer on the fence `ks-no-workflow-file-push`"). The answer of 04:28 UTC,
under a ruling of 03:13 UTC made in the owner's place, set down the three pairs of
`ks-escape-2075`, which the amendment of 20:02 UTC and the word of 23:13 UTC had kept,
so the second reading is replaced. "The three pairs of `ks-escape-2075`, set down on
13 December 2026" and "Answers of 13 December 2026 on the corrected cause and on the
fence receipts" below record the answers.

**What a later change does to these receipts.** Each receipt names the judges' and the
harness's build digests. A change on `main` to a file those digests hash whole makes
all 28 stale again, and the runs are then made again or the finding stands. The change compare-receipt-replays-diagnostics would
have been such a change; it was closed on 13 December 2026 without landing, so it makes
none stale. No session is named for a later remake yet. The guide's order asks for its
stop note before the merge that makes the receipts stale.

**No ledger row, judge, harness file or frozen path changes** in the range, and no
status changes.

## The three pairs of `ks-escape-2075`, set down on 13 December 2026

The sections above describe the tree of the remake's commit, which kept the three
pairs of `ks-escape-2075` under `chaos/loop/stops/escape-pairs-1210.md`. They are set
down for good, as stale pairs that will not be made again, by
the answer of the owner's delegate, the side session, of 13 December 2026 at 04:28 UTC, recorded outside the repository, under the overseer's ruling of 03:13.
The maintainers relayed its text to the session that wrote this section. The answer
names the three pairs below, with their receipt directories, for retirement, and
replaces condition 3 of the first answer for these three pairs alone. The commit
`2a94fa851794` removed the three run directories and the three receipt directories on
the ruling of 03:13 UTC, which was made in the owner's place, before the delegate's
answer was given:

| Run id | Mode, defect | Receipts and outcomes, as retired |
| --- | --- | --- |
| `record-escape-live-1125b` | live | `ks-escape-2075` held; `ks-no-fill-admitted-after-close` broken |
| `record-loop-1-1125b` | live | `ks-escape-2075` held; `ks-no-fill-admitted-after-close` broken |
| `record-escape-judged-open-1125b` | control, `k9-placement-judged-open` | `ks-escape-2075` held; `ks-no-fill-admitted-after-close` broken |

They stand at `main` `d05a6694032da241f4e1bc9c7f2b60374734ea69` and at the first
parent of the commit `2a94fa851794`. The amendment of 20:02 UTC and the maintainers'
word of 23:13 UTC of 11 December 2026 kept them in the tree until an answer on their
stop. `chaos/loop/stops/escape-pairs-1210.md` holds the delegate's answer as its
answer.

No run of `ks-escape-2075` was made and none replaces the three. No status changed:
the committed status of `ks-escape-2075` stays `broken`, and the tree now holds no run
of that scenario and no receipt of `ks-no-fill-admitted-after-close`.

**The checks on the tree that holds this section.** The contract check exits 1 with 8
lines, each a line that `main` prints: the 5 `stale-probe` lines of the fences,
`witness-missing` and `control-missing` for `ks-no-fill-admitted-after-close`, and
`status-without-receipts` for `ks-escape-2075`. The receipt replay exits 0 and prints
no line: the 28 receipts of the remake replay equal, and no other run receipt stands in
the tree. The judges' cases end with 669 passed and none failed, and the `tools`
target's chaos cases with 173 passed and none failed; those cases read the evidence of
the three runs from `7592e8ab22ec6810fe3fce64e2ad1d23224842c1`, as they read that of
the twelve. Each command ran once on an aarch64 Linux worker.

**The claim.** The render still exits 1 and writes no claim, so `chaos/READINESS.md`
stays byte for byte the file `main` has, with the counts and the build of the retired
runs, these three among them. Two groups of findings hold it now: the three lines of
`ks-escape-2075` and its invariant, which stand until that scenario has runs again or
its rows change, neither of which the answer orders, and the five `stale-probe` lines,
under `chaos/loop/stops/app-identity-1212.md`. `chaos/loop/stops/2075-fix-record.md`
still asks which run records the fix of several-extent-fill-promised and has no answer in the tree.

## Answers of 13 December 2026 on the corrected cause and on the fence receipts

This section holds
the answer of the owner's delegate, the side session, of 13 December 2026 at 04:50 UTC, recorded outside the repository.
The maintainers relayed its text to the helper session of cells-start-scan-parses that wrote this
section. That session read the relayed text and not the record, and the owner did not
write it. The answer takes two questions that followed from this note's correction of
13 December, and says yes to each. The maintainers had ruled on both that day, in the
owner's place and provisionally, because the delegate had given no word; the answer
stands in the place of both rulings. It was given after the commit `60a70541d764`,
which retired the twelve pairs and added their replacements.

**1. The twelve pairs stand retired under the corrected cause.** The answer has four
points:

- (a) The cause is as "The finding" of this note corrects it. The 34 receipts were
  stale at the import `bf21339884be` and at `7592e8ab22ec`, with the same 60 lines, and
  the commits of 10 December added only the five `stale-probe` lines. For these twelve
  pairs the answer replaces conditions 1 and 2 of the first answer, and it accepts this
  late note for the staleness that stood from the import.
- (b) `run.json` and `sweep-status.json` of each of the fifteen runs, the three runs of
  `ks-escape-2075` among them, do not hash to the digests their receipts record, and no
  session knows why. The retirement does not close that. It goes to
  `chaos/loop/findings/` as a finding of its own, with a named owner, each file's
  expected and actual SHA-256 and the commits that hold the bytes:
  `chaos/loop/findings/retired-evidence-digests.md`, whose owner is the lead of cells-start-scan-parses.
  It stays open.
- (c) The verdict carry reads each retired receipt's recorded verdict against its
  replacement's. The table under "The remake of 12 December 2026" has that form: both
  columns are the field `key.outcome` of the receipts, 28 rows, all equal.
- (d) The pass condition at the tip: every evidence file of the twelve runs whose ids
  end in `-1212b` hashes to the digest its receipt records. Read once on an aarch64
  Linux worker on 13 December 2026, on the run and receipt directories as the commit
  that holds this section has them: the 28 receipts record 140 digests of the 60
  evidence files, and each equals the SHA-256 of its file.

**2. The twelve replacement runs stand, as attested and unverified from the
repository.** The answer's points:

- The four fence receipts of 12 December 2026 at 22:35 UTC stay on the host unchanged,
  as host evidence. "Answer on the fence `ks-no-workflow-file-push`" above gives the
  SHA-256 of each and names their place: the evidence the campaign keeps for cells-start-scan-parses, the
  set named `reduced-token-2235`, each file named for its fence.
- Hand-edited copies of those four files are not committed, since an edited identity
  line changes the digest.
- A follow probes the four fences again under the reduced token and commits new
  receipts that name no role in any field. The role stands in the identity line of
  each of the four receipts of 22:35 UTC and in the recorded refusal line, `output`, of
  three of them, as "A departure from the guide" above states. The follow's owner is the
  lead of cells-start-scan-parses.
  The answer asks for "a named owner and minute" for the follow and names neither. So
  the owner, the minute and the due time are no points of the answer: the follow's
  owner named them, and "The follow's owner, minute and due time" below gives each.
- Until the follow lands, **the fence record of the twelve runs is unverified from the
  repository**, and the note and the claim say so. This note says so here and under
  "Answer on the fence `ks-no-workflow-file-push`". The claim stays unrendered:
  `chaos/READINESS.md` is byte for byte the file `main` has, because the validator does
  not exit 0 at this tip and a render that exits 1 writes no claim. So the claim says
  nothing of the remade runs or of their fence record, and the sentence stands in this
  note alone until a render exits 0.
- If the host files stop matching their digests before the follow lands, the twelve
  runs are made again.
- The answer approves neither the identity the probes ran under nor a change to the
  guide.

**The follow's owner, minute and due time.** The follow's owner named all three. They
are no points of the answer of 04:50 UTC, which asks for "a named owner and minute" and
names neither. The owner is the lead that the list above names. The minute is the
landing of the pull request that holds this section, the merge `e52c9838623d` of
13 December 2026 at 07:12 UTC: the follow was placed then, with its receipts due within
24 hours of that landing. The follow's owner replaced that due time on 13 December 2026
at 13:37 UTC (`chaos/loop/stops/app-identity-1212.md`, "The terms read against this
note", term (7)). The bound that replaced it, in plain words: the fence receipts were
due no later than 24 hours after the change to `scripts/tool.sh` landed or was set
aside, counted from the probe change's landing where that came later. The change to
`scripts/tool.sh` was set aside unlanded on 13 December 2026 at 16:30 UTC, under the
maintainers' ruling on its bounded close. The task of the session that wrote this
paragraph says so, and that session read the task's words and not the ruling. The probe
change landed four minutes later, at 16:34 UTC, in the merge `922513786508d579`. So the
receipts were due by 16:34 UTC on 14 December 2026. The four receipts that name no role
reached `main` on 13 December 2026 at 23:01 UTC with the third make of the twelve runs,
in the merge `2154563934f775d1e61478be73748efd30c89f6c`, inside that bound
(`chaos/loop/stops/app-identity-1212.md`, "The third make of the twelve runs, on
13 December 2026, behind the probe change").

The commit that holds this section writes text alone. It changes no run, receipt,
digest, ledger row, judge, harness file, frozen path, status or claim.

## The plan behind the answer

The plan this note proposed with its first text stands at `e7823834960b`. It spoke of
fifteen pairs, and the answers above replace it. Twelve pairs retired, each in the
commit that adds its valid replacement with every receipt's outcome equal row by row.
The three pairs of `ks-escape-2075` stayed in the tree under
`chaos/loop/stops/escape-pairs-1210.md` in the remake's commit, and nothing in the
answers above lets a session remove them. The delegate's answer of 13 December 2026 at
04:28 UTC did: "The three pairs of `ks-escape-2075`, set down on 13 December 2026"
above records it. "The remake of 12 December 2026" records what was done for the
twelve.

## The replay's lines

`bash scripts/tool.sh chaos-receipt-replay` at `820a59653b573fc1045f093382791a5f23c60e3d`,
exit 1, standard output as printed:

```text
chaos-receipt-replay: chaos/receipts/cluster-live/ks-bound-record-passes-its-checks.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/cluster-live; the judge exits 2 with 'ks-bound-record-passes-its-checks: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/cluster-live/ks-cluster-link-faults.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/cluster-live; the judge exits 2 with 'ks-cluster-link-faults: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/cluster-live/ks-get-not-older-than-collected.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/cluster-live; the judge exits 2 with 'ks-get-not-older-than-collected: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/cluster-stale-read/ks-bound-record-passes-its-checks.json differs in key.command, key.detail, key.evidence, key.judge, key.rows from the receipt its judge writes on chaos/runs/cluster-stale-read; the judge exits 2 with 'ks-bound-record-passes-its-checks: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/cluster-stale-read/ks-cluster-link-faults.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/cluster-stale-read; the judge exits 2 with 'ks-cluster-link-faults: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/cluster-stale-read/ks-get-not-older-than-collected.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/cluster-stale-read; the judge exits 2 with 'ks-get-not-older-than-collected: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/ordering-live-1125b/ks-ordering-controls-caught.json differs in key.command, key.detail, key.evidence, key.figure, key.figure_rounding, key.judge, key.outcome, key.rows, key.scope from the receipt its judge writes on chaos/runs/ordering-live-1125b; the judge exits 2 with 'ks-ordering-controls-caught: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/ordering-live-1125b/ks-ordering-figure.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/ordering-live-1125b; the judge exits 2 with 'ks-ordering-figure: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/ordering-premise-unmet-1125b/ks-ordering-controls-caught.json differs in key.command, key.detail, key.evidence, key.figure, key.figure_rounding, key.judge, key.outcome, key.rows, key.scope from the receipt its judge writes on chaos/runs/ordering-premise-unmet-1125b; the judge exits 2 with 'ks-ordering-controls-caught: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/ordering-premise-unmet-1125b/ks-ordering-figure.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/ordering-premise-unmet-1125b; the judge exits 2 with 'ks-ordering-figure: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/reach-control-1125b/ks-reach-required-events.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/reach-control-1125b; the judge exits 2 with 'ks-reach-required-events: invalid: the scenario row differs from the row the run started with; A reach count is evidence about the simulated environment only: it shows that a passing run of the named profile reached the event on this build at these counts, and it shows neither that a check judged the event nor that production reaches it.'
chaos-receipt-replay: chaos/receipts/reach-control-1125b/ks-required-events-reached.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/reach-control-1125b; the judge exits 2 with 'ks-required-events-reached: invalid: the scenario row differs from the row the run started with; A reach count is evidence about the simulated environment only: it shows that a passing run of the named profile reached the event on this build at these counts, and it shows neither that a check judged the event nor that production reaches it.'
chaos-receipt-replay: chaos/receipts/reach-live-1125b/ks-reach-required-events.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/reach-live-1125b; the judge exits 2 with 'ks-reach-required-events: invalid: the scenario row differs from the row the run started with; A reach count is evidence about the simulated environment only: it shows that a passing run of the named profile reached the event on this build at these counts, and it shows neither that a check judged the event nor that production reaches it.'
chaos-receipt-replay: chaos/receipts/reach-live-1125b/ks-required-events-reached.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/reach-live-1125b; the judge exits 2 with 'ks-required-events-reached: invalid: the scenario row differs from the row the run started with; A reach count is evidence about the simulated environment only: it shows that a passing run of the named profile reached the event on this build at these counts, and it shows neither that a check judged the event nor that production reaches it.'
chaos-receipt-replay: chaos/receipts/record-cluster-1-1125b/ks-bound-record-passes-its-checks.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-cluster-1-1125b; the judge exits 2 with 'ks-bound-record-passes-its-checks: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-cluster-1-1125b/ks-cluster-link-faults.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-cluster-1-1125b; the judge exits 2 with 'ks-cluster-link-faults: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-cluster-1-1125b/ks-get-not-older-than-collected.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-cluster-1-1125b; the judge exits 2 with 'ks-get-not-older-than-collected: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-cluster-2-1125b/ks-bound-record-passes-its-checks.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-cluster-2-1125b; the judge exits 2 with 'ks-bound-record-passes-its-checks: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-cluster-2-1125b/ks-cluster-link-faults.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-cluster-2-1125b; the judge exits 2 with 'ks-cluster-link-faults: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-cluster-2-1125b/ks-get-not-older-than-collected.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-cluster-2-1125b; the judge exits 2 with 'ks-get-not-older-than-collected: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-escape-judged-open-1125b/ks-escape-2075.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-escape-judged-open-1125b; the judge exits 2 with 'ks-escape-2075: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-escape-judged-open-1125b/ks-no-fill-admitted-after-close.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-escape-judged-open-1125b; the judge exits 2 with 'ks-no-fill-admitted-after-close: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-escape-live-1125b/ks-escape-2075.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-escape-live-1125b; the judge exits 2 with 'ks-escape-2075: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-escape-live-1125b/ks-no-fill-admitted-after-close.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-escape-live-1125b; the judge exits 2 with 'ks-no-fill-admitted-after-close: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-loop-1-1125b/ks-escape-2075.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-loop-1-1125b; the judge exits 2 with 'ks-escape-2075: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-loop-1-1125b/ks-no-fill-admitted-after-close.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-loop-1-1125b; the judge exits 2 with 'ks-no-fill-admitted-after-close: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-upload-1-1125b/ks-bound-record-passes-its-checks.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-upload-1-1125b; the judge exits 2 with 'ks-bound-record-passes-its-checks: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-upload-1-1125b/ks-upload-no-fault.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-upload-1-1125b; the judge exits 2 with 'ks-upload-no-fault: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-upload-2-1125b/ks-bound-record-passes-its-checks.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-upload-2-1125b; the judge exits 2 with 'ks-bound-record-passes-its-checks: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/record-upload-2-1125b/ks-upload-no-fault.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/record-upload-2-1125b; the judge exits 2 with 'ks-upload-no-fault: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/upload-corrupted/ks-bound-record-passes-its-checks.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/upload-corrupted; the judge exits 2 with 'ks-bound-record-passes-its-checks: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/upload-corrupted/ks-upload-no-fault.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/upload-corrupted; the judge exits 2 with 'ks-upload-no-fault: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/upload-live/ks-bound-record-passes-its-checks.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/upload-live; the judge exits 2 with 'ks-bound-record-passes-its-checks: invalid: the scenario row differs from the row the run started with'
chaos-receipt-replay: chaos/receipts/upload-live/ks-upload-no-fault.json differs in key.command, key.detail, key.evidence, key.judge, key.outcome, key.rows from the receipt its judge writes on chaos/runs/upload-live; the judge exits 2 with 'ks-upload-no-fault: invalid: the scenario row differs from the row the run started with'
```
