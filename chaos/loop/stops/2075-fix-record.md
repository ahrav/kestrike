# Stop: the fix of #298 has no run under the contract's declared identity

Fix of #298, pull request #2326, under the freeze
`71df2c967b1ab3e6cb99e1c3295db0bd35370600`. Request: a question for the owner, and two
texts of the contract that are wrong after the fix. Found by the review of pull request
#2326 at `a44555e73`. Each text named below is frozen, so the pull request changes none
of them: `chaos/project.yaml` is a frozen path, and the freeze check lets a ledger row
change only in its status.

## The finding

**1. No run of record on the fixed build.** Pull request #2326 fixes the cache and flips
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

## Options

1. **A run of record under the declared identity.** A session of the workstream that
   holds the declared role makes the live runs of `ks-escape-2075` on an archive of
   `main` after pull request #2326 merges, after its own fence check, and a pull request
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
3. **With either, at the next freeze:** word the `text` of `ks-escape-2075` and the
   `trusted_base` item for a history that expects a pass, 500 passes of each profile.
   Undo: restore the two sentences.

## Recommendation

Option 1 now, since it needs no freeze, and option 3 with the next freeze. Option 2 is
worth taking at that freeze if sessions of more than one workstream are to run the
contract, as "Who runs it" of `chaos/approval-policy.md` allows: a text that names one
role goes stale with each session of another. The answer is the owner's:
`chaos/approval-policy.md` stops the freeze and an edit under `frozen_paths` for the
owner.
