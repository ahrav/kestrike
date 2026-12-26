# Stop: the workflow fence's probe and the form of the records change the harness, and the fifteen runs of record go stale

Read at `f2d1c6df654ef634013e70e947691225bf1a87a2` on 2026-12-24. Request: approve the
exact diff over `frozen_paths` that the commits behind this note hold. This note stands ahead
of them, as step 1 of "When the receipts of record are made again" of `docs/agents/chaos.md`
asks. The tip that holds this note alone prints one line of the contract check, `stale-probe` of
`ks-no-workflow-file-push`, which `main` prints too.

## What asks for the change

Three judges ruled in the owner's place on 24 December 2026, two of three, on two findings
that came ahead of one make of the fifteen runs. The session that wrote this file read the
ruling as it was given to it with its task, and no record of the vote.

1. **No run starts while the workflow fence's receipt is stale.** Its row's command reads a
   token's OAuth scopes. The token of a GitHub App installation reports none, so the command ends
   with exit 2 under every such token, and no receipt can follow. The probe is repaired first.
2. **A new record holds no value of the host.** `run.json` holds the paths of the worker, its
   user's name and that user's number, and a fence receipt holds the user's name. The records'
   new form goes into the same diff.

## The change

| Path under `frozen_paths` | What changes |
| --- | --- |
| `crates/kestrike-tools/src/chaos_harness/reach.rs` | `token-scope workflow` reads the right of an App's token from GitHub's answer to its making; both refusals open with the words "the token may not write workflow files"; the identity line names the kind of each credential, and whether it is reduced |
| `crates/kestrike-tools/src/chaos_harness/run.rs` | each path of `run.json` stands relative to the campaign's directory; a run whose archive or binary stands outside that directory is refused |
| `crates/kestrike-tools/src/chaos_harness/reach_tests.rs`, `run_tests.rs` | the cases of both |
| `crates/kestrike-tools/src/hook/guard.rs`, `mod.rs`, `plan.rs` | the pre-push guard refuses a new record with an absolute path or a user's number |
| `chaos/project.yaml` | `environment` and `trusted_base` name the worker's directory, user and role by what they are, and state what the new reading rests on |

Outside the frozen paths, `enforced_by` of four fence rows of `chaos/ledger.json` and
`probe.expect` of `ks-no-workflow-file-push`, the survey, the interview and the guides change
their words. No invariant row, scenario row, status, judge
or rule changes.

**What the repaired probe shows is a statement, and no refused act.** GitHub lists the
permissions of an installation's token when it makes the token. The token's maker keeps that
answer without the token, in a file that names the token by its SHA-256, and writes the file anew
at each making. So each probe reads the answer for the token that `gh` holds then.
A list without `workflows` is the refusal. `workflows` with `write` is none. An answer that is
absent, for another token, past its end or of an unknown form is an error, and no receipt follows.
The probe sends no write to GitHub. Whether a statement is enough for this fence is a question for
the judges who approve the diff.

**The control** was two makings on 24 December 2026, on the worker of the runs: one token with
`workflows: write` and one without it, alike in their other rights, which were to read. Read once
under each, the probe printed "the token may write workflow files" with exit 0 and "the token may
not write workflow files" with exit 1. Each token was made
for this control alone. The probe's cases hold both answers.

## What the change makes stale

`CHAOS_FILES` and `CHAOS_DIRECTORIES` of `crates/kestrike-tools/build.rs` name the five sources,
so the build digests of the judges and of the harness change, and all 34 receipts of the fifteen
runs read `stale-receipt`. They are the pairs of `closed-owner-live-1-1217b`,
`closed-owner-live-2-1217b`, `closed-owner-open-fill-1217b`, `cluster-live-1217b`,
`cluster-stale-read-1217b`, `ordering-live-1217b`, `ordering-premise-unmet-1217b`,
`reach-control-1217b`, `reach-live-1217b`, `record-cluster-1-1217b`, `record-cluster-2-1217b`,
`record-upload-1-1217b`, `record-upload-2-1217b`, `upload-corrupted-1217b` and `upload-live-1217b`.

Read once on an aarch64 Linux worker with the change in place: the contract check prints 45
lines, the one line above, 34 `stale-receipt`, and `witness-missing` and `control-missing` for
each of the five invariants. The receipt replay prints 34 lines, and each names `key.judge` alone
as the field that differs. So the judges read the stored records as they stand, and every verdict
stays as it is recorded.

## The route

The diff waits for the approval of three judges under the vote rule of the entry of 2026-12-10
under "Guidance" in `docs/DECISIONS.md`. Then the five fences are probed, and the fifteen runs are
made again once under new run ids. The fifteen pairs leave the tree in the commit that adds their
replacements. No `run.json` of the old pairs is edited.

## Options

1. **The change lands behind its approval, and one make follows.** Every fence then has a probe
   its credential can answer, and no new record names the worker. Undo: revert the change, which
   makes every receipt written under it stale in turn. The hook then refuses no old record.
2. **The change waits.** The fifteen pairs stay current, the workflow fence keeps its stale line,
   and by the ruling no run starts.

## Recommendation

Option 1. This note passes no probe, starts no run, retires no pair and approves no diff.
