# Stop: the follow of the chaos carrier's review rows changes frozen files and ledger texts, and the fifteen runs of record go stale

Receipts of record on `main`, read at `da229eb8659660b3fee989203f0dfab8e4247e65` on
2026-12-26, where the fifteen runs of 25 December 2026 stand; the note was first read at
`af7b4df165763786bbd7984b4aa8011c8bb70280` on 2026-12-24. Three requests, each its own answer:

1. Name the run and receipt pairs a session may retire, fifteen pairs with 34 receipts,
   for one make of those runs under new run ids.
2. Approve or refuse each of the first three ledger texts below, which is the choice
   between options 1 and 2. The edit of the invariant row's `oracle` is asked on its own,
   since `chaos/approval-policy.md` keeps a change to an invariant row for the owner. The
   fourth item below stands under the ruling Q550.
3. Say how the make treats the fence `ks-no-workflow-file-push`, whose `stale-probe`
   finding stands on `main`: a ruling that accepts the finding for this make, or the
   approval of a probe that clears it. The ruling Q415 covered the make of 17 December
   2026 and no later one.

The order of step 1 of "When the receipts of record are made again" of
`docs/agents/chaos.md` is not met. That step asks for the note pushed and answered ahead
of the commit that makes receipts stale, from a tip that passes the contract check. The
session that implements the change wrote this note after the change's commits and placed
it first on the branch, and the tip that holds the note alone prints the one line of
`main`, `stale-probe` of `ks-no-workflow-file-push`. Whether the late note is accepted is
the owner's to say, or the named delegate's. No tip that holds a stale receipt is pushed
ahead of that answer and of the remake.

## The change

The change repairs the rows that the review of the chaos carrier left for the next
freeze. It edits these paths that `frozen_paths` of `chaos/project.yaml` lists, and no
other frozen path:

- `crates/kestrike-tools/src/fixtures/quint.rs`, in code and in doc comments. The stop of
  a pooled job's group (`stopped`) reads the leader of a stop that was refused ahead of
  its first signal through a read that leaves it unreaped, and ends the group by the
  leader's id. The child of a pooled start reports itself by a process descriptor that it
  sends over a socket pair (`reporting`, `paired`, `above_streams`), and the cut signals
  through it. The start's thread hands its child over inside a `Handed`, whose drop stops
  and reaps a child that no worker took. `led` stops the group behind a failed read of
  the leader (`led_by`). A start that stayed out prints its own sentence. The limited
  Linux branch of `run_with_limit`, which the pool stopped calling, leaves the file.
- `crates/kestrike-tools/src/process.rs`: `stop_opened` returns the typed `Unstopped`,
  whose `Refused` is a stop that its leader's identity refused ahead of every signal and
  every wait that reaps; `sent_own` and `received` carry a child's process descriptor to
  its parent. `stop_group` returns the errors it returned.
- `crates/kestrike-tools/src/fixtures/write.rs`: the serial writer refuses a rewritten
  trace longer than its reader's bound, and returns a refusal where the parse of a trace
  finds no room.
- `scripts/tool.sh`: a refusal keeps its status under a caller's `printf` function, the
  launcher's two functions stay out of the binary's environment, a `--build` word that
  numbers a closed descriptor ends by the launcher's own refusal, and the link test of a
  fresh-build directory reads the path without its trailing slashes.
- Doc comments alone in `crates/kestrike-tools/src/chaos_judges/core/judge.rs`,
  `chaos_judges/core/decode.rs`, `chaos_contract/projection.rs`, `hook/table.rs` and
  `tools/chaos_validate_contract.rs`, and one doc line of a case's constant in
  `chaos_judges/core/run_record_tests.rs`, which lies outside the build digest.
- `chaos/project.yaml`: two items of `trusted_base` say what holds of the ruling on the
  invariant `ks-no-fill-admitted-after-close` and of the witness minimums, where
  `ks-escape-2075` counts 500 passes of each of its two histories since the worker's
  listing declares a pass for both.

Outside the frozen paths the change edits three texts of `chaos/ledger.json`, which the
receipts bind by each row's digest:

- the scenario row `ks-closed-owner-admits-no-fill` opens its `source.ref` with "the
  ruling Q415 of the decision panel, made in the owner's place, on the stop note
  chaos/loop/stops/closed-owner-admits-no-fill.md", where it read "the answer of the
  owner's delegate to the stop note"; that stop note records the ruling;
- `restoration` of all six scenario rows, word for word alike, says when the harness
  reads each cgroup for `left_a_process`: the worker groups the run's sweep made when
  `campaign sweep` returned, the groups directly under the root beside `controller` and
  `sweep` when `campaign confirm` returned, and every other cgroup at the run's end,
  where it read "read at the run's end after every command exited" for all of them; and
  it says that `archive_verified` holds where `campaign sweep` returned by itself with
  exit 0 or 1 and the SHA-256 of the archive's `build` file, read again by the harness
  behind that return, equals the one it read ahead of its first command, where it read
  that the value restates the sweep's closing verification, read as the sweep's return;
- `oracle` of the invariant row `ks-no-fill-admitted-after-close` gains one sentence: a
  break of the row that fails every run of a scripted history that expects a pass leaves
  it no pass and no catch, so a sweep with at least 64 runs of it lists the history under
  `no_pass` and the run reads invalid and not broken, and such a run is read by hand;
- by the ruling Q550, made in the owner's place on 24 December 2026, the same row's
  `oracle` says when a double admission ends under the row's rule text, and its
  `control.how` names the history `k9-placement-judged-open` as the k9 check's control
  for a granted placement, of which the ledger counts no run. With them the check
  `closed_admits_nothing` of `crates/kestrike/src/net/world_tests/histories/keyops.rs`
  begins the fill of the second key behind either answer to the publication. The entry
  of 2026-12-24T18:14Z of `chaos/loop/log.md` records the ruling and its runs.

No other field of a row changes, and no status, judge rule, harness step, run, receipt
or claim. The one check that changes is the one Q550 names, and the row's structured
control stays the K5 one. No judge reads any of the changed fields. The chaos
judges, the harness and the validator call none of the changed functions of
`fixtures/quint.rs`, `fixtures/write.rs` and `process.rs`; the files stand in their build
digest because the tools share one library. The launcher starts each chaos tool, and its
four changes act where a call is refused, where a caller exports a function named
`refuse` or `launch`, and for a fresh build.

## What the change makes stale

The build script's `CHAOS_FILES` names the changed Rust files and the launcher, and each
chaos judge's and the harness's build digest covers them, so on a tree that holds the
change every run receipt reads `stale-receipt`: the 34 receipts of the fifteen runs
`upload-live-1225`, `upload-corrupted-1225`, `cluster-live-1225`,
`cluster-stale-read-1225`, `record-upload-1-1225`, `record-upload-2-1225`,
`record-cluster-1-1225`, `record-cluster-2-1225`, `reach-live-1225`,
`reach-control-1225`, `ordering-live-1225`, `ordering-premise-unmet-1225`,
`closed-owner-live-1-1225`, `closed-owner-live-2-1225` and
`closed-owner-open-fill-1225`. The ledger texts change the digest of each scenario row,
so each of the fifteen runs also reads `row-changed-after-run`. The five fence receipts
under `chaos/receipts/fences/` bind no build digest and no scenario row, so the validator
reports none of them as stale from this change. That is no leave to run: the change
edits files that the probe's launcher builds and runs (`scripts/tool.sh` and files under
`crates/kestrike-tools/`), so the session fence check of "Run a scenario" of
`docs/agents/chaos.md` probes the four other fences again at the reviewed commit and
commits their receipts ahead of the first run.

Read once on an aarch64 Linux host. On `af7b4df16576` the contract check exited 1 with one
line, `stale-probe` of `ks-no-workflow-file-push`; on `da229eb86596` it prints nothing and
exits 0. On a tree that holds the change it
exits 1 with 59 lines: 34 `stale-receipt`, 15
`row-changed-after-run`, and `witness-missing` and `control-missing` for each of
`ks-get-not-older-than-collected`, `ks-bound-record-passes-its-checks`,
`ks-no-fill-admitted-after-close`, `ks-required-events-reached` and
`ks-ordering-controls-caught`, whose live and control receipts are among the stale ones.

## The route

Two gates stand apart, and neither stands in for the other: the answers this note asks
for, and the approval of the exact frozen diff. An edit under `frozen_paths` waits for a
sitting of three judges, of two model families or more, that approves its exact diff by
name under the vote rule of the entry of 2026-12-10 under "Guidance" in
`docs/DECISIONS.md`. The order, for option 1 and for option 2 alike:

1. the answer that names the pairs a session may retire, the answer on the three ledger
   texts and the answer on the workflow fence;
2. the sitting's approval of the exact frozen diff;
3. the session fence check at the reviewed commit, with the four other fences' receipts
   committed ahead of the first run;
4. the fifteen runs, made again at the branch's head with `main` merged in, on the builds
   their rows state;
5. one commit that adds the replacements and removes the named pairs;
6. the contract check and the receipt replay on that tip. While `stale-probe` of
   `ks-no-workflow-file-push` stands, the contract check exits 1 and renders no claim;
7. the push of that tip, the ready mark by the ticket's lead and the merge by the driver,
   by hand, behind the driver's gate on `main`'s tip and a passing secret scan of the
   pull request's exact head (`chaos/approval-policy.md`, "Stops for the owner"). The
   full commit id of that merge is the next freeze.

No run starts from the changed tree before the sitting has approved, and the old pairs
stay in the tree until the commit of step 5.

## Options

1. **The change lands by the route above, and the fifteen runs are made again once.**
   The fifteen runs are made again under new run ids on the builds that "When the
   receipts of record are made again" states, behind the session's fence check, and the
   fifteen pairs above leave the tree in the commit that adds their replacements. The
   ledger texts ride with that make at no further run. Each remade receipt is read
   against the verdict of the receipt it replaces. Undo: revert the merge, which makes
   every receipt written under the changed build stale in turn, and restore the retired
   pairs from the commit before their removal.
2. **The Rust and launcher change lands as in option 1, and the first three ledger
   texts wait.** The rows keep a credit to the delegate that the stop note contradicts,
   two sentences on the cgroup count and on `archive_verified` that the harness does not
   bear out, and an oracle that leaves out how a break under a scripted history reads;
   no verdict depends on any of the three. The fifteen runs are made again all the same.
   Undo: as option 1.
3. **The change waits, and nothing goes stale.** A pooled fixture writer keeps a stop
   that leaves a job's group running where the first `waitid` on the stop's process
   descriptor is refused, a cut that holds a start's child by an id another job can
   take, and a child that its start returns to no reader and nobody reaps. Undo: nothing
   to undo.

## Recommendation

Option 1, since one make then serves every change. The diff is the sitting's to approve.
The fifteen pairs, the first three ledger texts and the workflow fence are the owner's
to answer, or the named delegate's, apart from the sitting. Filing this note retires no
pair, starts no run and lets no session edit a frozen path on a pushed tip.

## The note brought to the runs of 25 December, added on 2026-12-26

Read at `da229eb8659660b3fee989203f0dfab8e4247e65`. The pairs this note asks for are the
fifteen `-1225` pairs with their 34 receipts, the ones that
`chaos/loop/stops/record-guard-main-bound.md` lists row by row. This change and the change
of that note share one exact diff, one sitting and one make of the fifteen runs: each
edits files of the chaos tools' build digest, so either makes the same 34 receipts stale.

The third request is settled. The make of 25 December 2026 probed
`ks-no-workflow-file-push` with the probe that reads the token of a GitHub App
installation, and the contract check prints no `stale-probe` on `main`, so the sentence
on that finding in step 6 of the route describes the tree of 24 December alone.

The diff put to the sitting carries these rows more, each in a frozen path this note or
the other one already names:

- `crates/kestrike-tools/src/process.rs`: the read of `self/status` opens with
  `O_NONBLOCK` and `O_NOCTTY` and refuses an entry that is no regular file; `pidfd`
  returns an error for a returned 0 and leaves that descriptor open, and `sent_own` sends
  no descriptor for one.
- `crates/kestrike-tools/src/fixtures/quint.rs`: a starter thread that ends with no
  answer makes one attempt to send SIGKILL through a process descriptor its child
  reported, and the error says what that attempt found; `above_streams` is visible to the
  pool's cases.
- `scripts/tool.sh`: the build counts as passed only where the command substitution that
  holds it returns status 0 and prints its own last line behind Cargo's exit 0, so a substitution that bash
  cannot make starts no binary of an earlier build; a fresh-build path whose last
  component is `.` is refused.
- `chaos/project.yaml`: the two items of `trusted_base` on unfenced reach give the one
  rule and the one word on bypass as github.com's response of 26 December 2026 held them,
  with the enforcement it named for the default branch, say that the response lists no
  bypass actor and that no probe reads it again, and name the token's permissions as
  those github.com stated at its making; no probe shows what a token with the permission
  administration or workflows could do. The first item says what the fence receipts show
  of the campaign's credential, the installation of a GitHub App, and that no probe reads
  whether a session holds a GitHub login elsewhere.
- `crates/kestrike-tools/src/chaos_harness/sweep.rs`, `hook/guard.rs` and `hook/mod.rs`:
  the copy of a refused sweep's standard error holds `<path>` and `<user>` for each
  absolute path and user's number that its replacements leave, as
  `chaos/loop/stops/record-guard-main-bound.md` states.

Two texts of `chaos/ledger.json` change with these rows, and neither is read by a judge
or bound by a receipt of a run. `enforced_by` of the fence `ks-no-workflow-file-push`
names the token's permissions as the item of `trusted_base` does; a fence receipt binds
its row's two probe strings alone. The detail of the claim's item on the seven lying
kinds says that no generated profile draws one, that the scripted control
`pc2-cache-hidden` plants the seventh, and that no run of record began it: each
`sweep-status.json` of the fifteen runs counts `begun` 0 for that history.

`chaos/READINESS.md` holds those two texts and the four changed items of `trusted_base`
in the form the render prints, brought there by hand, since the validator renders no
claim while a receipt is stale. The render behind the make is the check of those six
lines.

Beside the copy of a refused sweep's standard error, no harness step changes with these
rows, and no judge, status, run or receipt, and no ledger row's check, control or
threshold. Of the other
functions they change, the chaos tools call one: `process::pidfd`, which `started` of
`crates/kestrike-tools/src/chaos_harness/stopper.rs` calls for each command of a run.
`pidfd` answers as it did except for a returned 0. The kernel gives 0 as a new descriptor
only to a process whose descriptor 0 is closed, and the Rust standard library opens the
null device on each closed standard descriptor ahead of `main`, so the harness gets the
descriptor it got.

## Answers, added on 2026-12-26

The three requests at the head of this note are answered. The authority for the first two
is the one `chaos/loop/stops/closed-owner-admits-no-fill.md` states under "The authority":
the owner's direction hands each question that a rule of the repository keeps for him to a
decision panel in his place, whose record lies outside the repository. The session that
wrote this section read each answer as it was given to it with its task, and no record of
a vote.

**The pairs.** Entry Q593 of 2026-12-26 lets the fifteen `-1225` pairs with their 34
receipts leave in the one commit that adds all fifteen replacements, and names no other
pair. Its words stand under "Answer" in `chaos/loop/stops/record-guard-main-bound.md`.

**The ledger texts.** The ruling Q596 of 2026-12-26, made in the owner's place, in its
first paragraph, word for word:

> RULED, option 1, in the owner's place: the texts of `chaos/ledger.json` stand as
> `ledger-texts.diff` has them (result blob c0d873cb55), and the make binds them. The two
> rows on faults that no generated profile draws keep `approval: open`; this ruling
> approves how their words divide the faults and is cited as no approval of either
> exclusion.

`ledger-texts.diff` is the diff of `chaos/ledger.json` that was put to the ruling, and the
blob it names is that file's at `d74edad219129b865840922318b025921a20cf8d`. The ruling
covers the texts of the file as that commit held them, the three of this note's second
request and the two of the section of 26 December above among them.

**One clause changed behind the ruling, ahead of the first probe.** The ruling asked that
a reader who did not write the texts hold them to the code ahead of the first probe, and
that a sentence under which one history can still pass be written for the histories it
holds. On 2026-12-26 the reader held four texts to the code at
`d74edad219129b865840922318b025921a20cf8d`, by file and line and by reading alone, with
nothing built or run: the `restoration` text, the sentence the `oracle` of
`ks-no-fill-admitted-after-close` gained, `enforced_by` of `ks-no-workflow-file-push` and
the two rows on faults that no generated profile draws. Three stand as they read. The
sentence of the `oracle` was too wide. Five histories declare the row's violation and
count such runs as caught, `k5-open-fill-judged-closed`, `k9-placement-judged-open`,
`k9-promise-judged-kept`, `k9-grant-judged-refused` and `k9-promise-judged-open`, so a
named control reads broken, as the row's control run of record does. The sentence now
opens: "A break of this row that fails every run of a scripted history that expects a pass
leaves it no pass and no catch, so a sweep with at least 64 runs of it lists the history
under no_pass, and the run reads invalid and not broken;". The rest of the sentence
stands, and no other text of `chaos/ledger.json` changes with it. The commit that holds
this section holds that clause, ahead of the first probe and the first run of the make, so
each run binds the row as it reads now. The third item of the list of ledger texts under
"The change" gives the sentence in this form.

The reader also read the fifteen runs of record for the scripted control
`pc2-cache-hidden`: none scheduled it. Each `sweep-status.json` lists it with `begun` 0 and
`runs` 0, and no `run.json` names it among the profiles of its sweep. The session that
wrote this section read the same in the fifteen `-1225` directories.

**The open approval.** The loss of a volatile cache on a device that reports its cache
honestly is held by neither a generated profile nor a scripted history.
`pc3-cache-reported` shows only that the attach to such a device is refused. The device's
own unit cases cut such a device with no Kestrike volume above it. The earlier text of the
row named this loss with no limit; no text claims coverage of it now.

**The text of `ks-escape-2075`, changed with the replacements.** `text` of the scenario
row `ks-escape-2075` said that `k9-placement-across-close` declares its violation and that
the sweep counts at least 500 caught runs of it. The simulation harness lists that history
as one that expects a pass (`crates/kestrike/src/net/world_tests/histories/keyops.rs`), as
the item of `trusted_base` on the witness minimums says. By entry Q598 (A) of 2026-12-26,
given in the owner's place, that one field changes in the commit that adds the fifteen
replacements. It now says that the sweep counts at least 500 passing runs of each of the
two histories, and that it counted at least 500 caught runs of the first while the listing
declared that history's violation. No run and no receipt of record names that row, among
the fifteen pairs that leave or among their replacements, so the change makes no receipt
stale. With it no text that this note names is open.

**The workflow fence.** The third request is settled as the section of 26 December above
states: the contract check prints no `stale-probe` on `main`, and the session fence check
of "Run a scenario" of `docs/agents/chaos.md` probes each of the five fences ahead of the
first run.
