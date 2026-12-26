# Ruling: the three rows of the hook's table land, and the fifteen runs are made again once

Three judges gave this ruling in the owner's place on 24 December 2026. It answers
`chaos/loop/stops/loss-fence-model-hook-table.md`, which stands beside it, and takes that
note's option 1. The session that wrote this file read the ruling's points as they were
given to it with its task, and no record of the vote.

## What was asked

1. Whether the exact diff of the hook's table may land. It adds the three files of the loss
   fence model to `TLA_CHECK_READS` of `crates/kestrike-tools/src/hook/table.rs`.
2. Whether the fifteen runs whose receipts the diff makes stale may be made again, and
   which run and receipt pairs a session may retire for that.
3. What becomes of the fence `ks-no-workflow-file-push`. Its receipt was written for an
   earlier probe command, so the contract check names it `stale-probe`.

## The vote

| Question | Votes | Result |
| --- | --- | --- |
| The diff, and the runs made again | three of three | approved |
| The repair of the stale probe | two of three | the fence is probed by its row's present command ahead of the runs |

## The points

1. **The diff.** The table lands as blob `74fc4fde80a148b4ebc46b7989de7dc15ae8babd`. The
   diff over `frozen_paths` on the merge candidate has SHA-256
   `68924d23551134181459a9d4b19537a7c88b3e6a87b263d507a6dcf6179b0277`. That merge changes no
   other frozen path.
2. **The stop note** stands on the remote ahead of the table's commit, from a tip that
   passes the contract check, and this ruling is filed beside it.
3. **The retirement** covers the fifteen run and receipt pairs that the stop note names,
   with their 34 receipts, and no other pair. They leave the tree in the commit that adds
   all fifteen replacements. No `run.json` is edited.
4. **The fences are five:** the four credential fences and `ks-run-keeps-earlier-runs`. Each
   is probed once, one at a time, at the reviewed revision, on the worker that makes the
   runs. The five receipts are committed ahead of the first run.
5. **The workflow fence** is probed by the command its row holds now, which is read first,
   under a login that has no right to workflow files. No workflow file is pushed. The old
   receipt is kept beside until the new one stands. A probe that is not refused starts no
   run, and the question goes back to the lead of the ticket.
6. **The runs** are made once, one at a time, on a worker that this work alone uses. They
   are made on the joined tree, with the archive and both control builds from the same
   commit. The log names the order, the modes, and the old and new run ids. The new records
   hold no value of the worker: no host name, no path, no user and no account. If the
   harness writes such a value into a record, the work stops ahead of the first kept run.
7. **Each verdict** is compared with the one it replaces, row by row. Another verdict stops
   the work and keeps the old records.
8. **At the merge candidate** the case of the hook's table that fails without the diff
   passes. The cases of the hook, the TLC runner and judge, the judge digests and the chaos
   libraries pass. The receipt replay prints no line, and the contract check prints no
   finding on a fence.
9. **The leave ends with the digest's inputs.** A change to an input of the build digest
   between the runs and the landing spends this leave, so the runs come last.

## What a second ruling of the same day changed

The present command of the workflow fence can be refused under no token of a GitHub App
installation: such a token reports no OAuth scopes, so the command ends with exit 2. And the
harness writes paths of the worker and its user's number into `run.json`. The three judges
sat again on both findings on 24 December 2026, and two of three ruled:

- **Point 5:** no run starts while the workflow fence's receipt is stale, so its probe is
  repaired first.
- **Point 6:** the form of the records changes in the same diff as the probe, so that a new
  record holds no value of the worker.

That diff is a change of its own, with its own approval and its own stop note,
`chaos/loop/stops/workflow-probe-and-record-form.md`. It lands together with the hook's table,
the loss fence model and the fifteen new runs. It changes the build digest as well, so the
digest that the first stop note gives for the table alone is not the one the new receipts name.

## Read against the tree

The tip that holds the stop note prints one line of the contract check, the `stale-probe`
line of `ks-no-workflow-file-push` that `main` prints too. The note states it. Point 5 is
what clears that line.

## What this file changes

It is text alone. It retires no pair, probes no fence, starts no run, and changes no frozen
path, status or claim.
