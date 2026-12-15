# Stop: the fix of several-extent-fill-promised has no run under the contract's declared identity

Fix of several-extent-fill-promised, the refuse-promised-placement-after-close change, under the freeze
`71df2c967b1ab3e6cb99e1c3295db0bd35370600`. Request: a question for the owner, and four
texts of the contract that are wrong after the fix. The review of the refuse-promised-placement-after-close change at
`a44555e73` found the first two, which item 2 names. A review of the merged pull request,
read on `main` at `4929e5ad90f5`, found the other two, which item 3 names. This note was
written again on 2026-11-30 to name them, and commit `82f99ca0b` holds its first text.
Each text named below is frozen, so no pull request changes one before the next freeze:
`chaos/project.yaml` is a frozen path, and the freeze check lets a ledger row change only
in its status.

Note of 2026-12-14, added with the change that sets the status of `ks-escape-2075` to
`open`: from commit `47906d949d68` the committed status of the scenario is `open`, and the
sentence of item 1 that it "stays `broken`" describes the tree before that commit. The
three pairs of build `c948fcfa86a0` were retired on 13 December 2026, so the tree holds no
broken run of the scenario, and runs of the fixed build alone cannot record `fixed`, which
needs a broken receipt of another build. The question of this note, which record of the
fix replaces the pairs, stands. The entry of 2026-12-14T18:20Z in `chaos/loop/log.md` gives
the answer the change rests on and the freeze that corrects the `trusted_base` clause on
the status.

## The finding

**1. No run of record on the fixed build.** The refuse-promised-placement-after-close change fixes the cache and flips
the history `k9-placement-across-close` to a pass. A session of the workstream that
follows the contract's own made three runs of `ks-escape-2075` on the fixed build
(`016a24a66b00`, the archive of commit `5ead12bce`): each held `ks-escape-2075` and
`ks-no-fill-admitted-after-close`, with 397,881, 407,738 and 398,326 passes of the
history and 393,574, 401,697 and 393,446 of its twin. That session ran on a worker of
its own workstream, after its own fence check, under that worker's AWS role. The
contract declares one identity: `trusted_base` of `chaos/project.yaml` names "the Unix
user tsw with the AWS role bsw-ct1-worker-host", and the `enforced_by` of
`ks-fleet-object-storage-is-unreachable`, `ks-fleet-compute-is-unreachable` and
`ks-no-new-paid-resource` in `chaos/ledger.json` attributes the three refusals to that
role. The session's five fence receipts recorded the refusals for another role, and the
facts the fence rows state about the worker without a probe (the AWS profile it assumes,
a home with no SSH key, a configuration that names no bucket or instance of a live
fleet, the push path of git) were surveyed on the rehearsal's worker (`chaos/survey.md`)
and were never read on the other one. Receipts probed for one principal credit no run
under a contract that names another. The pull request therefore carries none of them:
the fence receipts stand as `main` has them, the three runs and their receipts are out
of the tree, and their evidence stays in the pull request's history at commit
`2118f8abf`. The committed status of `ks-escape-2075` stays `broken`, the claim prints
the two broken runs of build `c948fcfa86a0`, and no record `fixed` exists.

**2. The scenario row and one `trusted_base` item describe the history as declaring its
violation.** The `text` of `ks-escape-2075` says the history "declares its violation"
and counts "at least 500 caught runs of the first", and `trusted_base` says
"ks-escape-2075 counts 500 caught runs of its history and 500 passes of its twin". With
the fix the worker's listing declares a pass for the history, and the core validity
judge then applies the row's `load_delivery.min_passes_per_profile` of 500 to both
profiles (`chaos/judges/core/common.py`, the minimum of `validity`), as option 1 of
`chaos/loop/stops/2075-fix.md` states. The row's fields need no change; the two
sentences describe the build before the fix.

**3. A second `trusted_base` item quotes a sentence the tree no longer holds, and the
witness of the invariant row describes the history as declaring its violation.** The
`trusted_base` item of `chaos/project.yaml` that states the ruling on OQ-12 quotes the
`storage::readiness` invariant ALLOCATION-READY as "Fills and builders admitted earlier
keep their reservations or escrowed extents in every state." and says that it "reads the
other way". The fix replaced that sentence. The module documentation of
`crates/kestrike/src/storage/readiness.rs` reads "Fills and builders admitted earlier
keep the reservations, escrowed charge and placed extents they hold until they end, and
claim nothing more under a hold whose read of the word refuses", and
`verification/intake/disagreement-fill-after-close.json` records the disagreement as
corrected by the fix's pull request. The ruling stands as made; the
item's quote and its "reads the other way" describe the module's text of 25 November
2026. `chaos/READINESS.md` prints the item with the rest of the trusted base.

The second text is `witness.check` of `ks-no-fill-admitted-after-close` in
`chaos/ledger.json`: "a run of a scenario whose history declares this violation: the
history reaches the defect of [several-extent-fill-promised] with no plant, so a live run of the unfixed cache is
broken through the row's rule". The bracket holds the incident's name where the ledger's text
gives its tracker number. With the fix the history expects a pass, so a live run of
`ks-escape-2075` on the fixed build witnesses the row by holding it, and the caught runs
under the row's rule come from the control `k9-placement-judged-open` alone. A search of
`chaos/judges/` and `chaos/harness/` finds no read of `witness.check`: the core invariant
judge takes `witness.obligation` and `control.expect` from the row, and the validator
asks only that the field hold text. The field belongs to the row's digest all the same,
which each receipt that names the row records.

## Options

1. **A run of record under the declared identity.** A session of the workstream that
   holds the declared role makes the live runs of `ks-escape-2075` on an archive of
   `main` after the refuse-promised-placement-after-close change merges, after its own fence check, and a pull request
   of that workstream records `fixed` as "Statuses" of `docs/agents/chaos.md` states.
   The frozen texts stay as they are until the next freeze. Undo: remove those runs.
2. **A new freeze that names the identity another way.** The fence rows' `enforced_by`
   and the `trusted_base` item state the role of whichever session probes, with no role
   name, or name each workstream's role, and say whether a session on another worker
   reads the unprobed worker facts again before its first run. A session of any
   workstream then makes the runs. A change to a fence row makes the receipts that name
   it stale, so the runs of record are made again, as "When the receipts of record are
   made again" of `docs/agents/chaos.md` states. Undo: restore the texts and the earlier
   runs.
3. **With either, at the next freeze:** word the four texts for a history that expects a
   pass. The `text` of `ks-escape-2075` and the `trusted_base` item on its counts state
   500 passes of each profile. The `trusted_base` item on OQ-12 states the ruling on the
   sentence as it read on 25 November 2026, beside the sentence the fixed tree holds.
   `witness.check` of `ks-no-fill-admitted-after-close` names a live run that holds the
   row over a history that expects a pass, with the row's caught runs from the control
   `k9-placement-judged-open`. The two ledger texts are fields of their rows' digests. In
   a scratch copy of `main` at `4929e5ad90f5`, the contract check with either one changed
   exits 1 and prints `stale-receipt` for `record-escape-live-1125b`,
   `record-loop-1-1125b` and `record-escape-judged-open-1125b`, so those three runs of
   record are made again with the change, as "When the receipts of record are made
   again" of `docs/agents/chaos.md` states. With one `trusted_base` item changed, the
   check prints `stale-claim` alone, and a new render of the claim clears it.
   Undo: restore the four texts and the earlier runs.

## Recommendation

Option 1 now, since it needs no freeze, and option 3 with the next freeze. Option 2 is
worth taking at that freeze if sessions of more than one workstream are to run the
contract, as "Who runs it" of `chaos/approval-policy.md` allows: a text that names one
role goes stale with each session of another. The answer is the owner's:
`chaos/approval-policy.md` stops the freeze and an edit under `frozen_paths` for the
owner.
