# Stop: the contract's identity texts and one fence probe do not describe runs made under the campaign's App

Runs of record of 12 December 2026 (`chaos/loop/stops/scenario-rows-1210.md`, "Answer on
the fence `ks-no-workflow-file-push`" and "The remake of 12 December 2026"). Request:
say under which identity later runs of this contract count, and approve the wording of
the frozen texts and the probe that follow from it. Point 6 of the answer of the
owner's delegate of 11 December 2026 at 23:18 UTC, recorded outside the repository and
relayed by the maintainers, sends these texts and the probe to a stop of their own.
This is that stop. It holds no run and waives nothing.

## The finding

The twelve runs whose ids end in `-1212b` were made by a session of a workstream on its
own worker, under that worker's AWS role and the campaign's GitHub App installation for
`ahrav/kestrike`. Five texts of the contract and one probe describe another identity.

**1. `trusted_base` names one identity.** `chaos/project.yaml` says that "one identity,
the Unix user tsw with the AWS role bsw-ct1-worker-host and the GitHub login of the
owner, runs the harness and the fence probes, writes the receipts and sets each
status". The probes of 12 December printed the same Unix user, another AWS role and the
App installation in place of the owner's login.

**2. Three fence rows attribute their refusals to that role.** `enforced_by` of
`ks-fleet-object-storage-is-unreachable`, `ks-fleet-compute-is-unreachable` and
`ks-no-new-paid-resource` in `chaos/ledger.json` each names the instance role
`bsw-ct1-worker-host`. Under the worker's role each of the three probes was refused on
12 December between 22:35:23 and 22:35:28 UTC, with exit 1. The facts those rows state
about the worker without a probe (the AWS profile it assumes, a configuration that
names no bucket or instance of a live fleet) were surveyed on the rehearsal's worker
and were read on no other.

**3. `ks-no-workflow-file-push` cannot be probed under the App.** Its `enforced_by`
says the token `gh` holds lacks the OAuth scope `workflow`. The probe reads the scope
list GitHub reports for the token. An installation token has none, so the probe exits 2
under every such token, a token that may write workflow files included. On 11 December
at 22:54 UTC it exited 2 on the worker, and the contract check printed
`probe-not-refused`. The delegate waived the exit-0 gate for that one fence and for the
runs of that remake alone. The runs went under a token minted with no `workflows` and
no `administration` permission, whose evidence is
`chaos/loop/stops/scenario-rows-1210-reduced-token.jsonl`. **The probe has not passed.**
The row's `enforced_by` also rests on two facts that the survey read once, on the
rehearsal's worker, and that no probe reads again: git pushes with the token `gh`
holds, through the credential helper that `enforced_by` names, and the home holds no
SSH key. Neither was read on the worker of these runs. The mint evidence records the
active credential of `gh` alone, so it bounds a push of a workflow file only where both
facts hold on that worker.

**4. The mint is unfenced reach.** The party that mints a token without the `workflows`
permission can mint one with it. No fence row and no probe bounds that party, and
`trusted_base` does not list it.

**5. The fence receipts in the tree are the rehearsal's.** The five receipts under
`chaos/receipts/fences/` record the Python probe's strings, so the contract check
prints `stale-probe` for each. The four receipts of 12 December are kept outside the
repository, because each holds the worker's role by name, in its identity line and,
for the three AWS fences, in `output` as well;
`chaos/loop/stops/scenario-rows-1210.md` records each by its SHA-256 and its verdict
and names the follow that commits new receipts that name no role in any field. While
the five lines stand, the validator renders no claim, whatever becomes of
`chaos/loop/stops/escape-pairs-1210.md`.

The runs this rests on: `upload-live-1212b`, `upload-corrupted-1212b`,
`cluster-live-1212b`, `cluster-stale-read-1212b`, `record-upload-1-1212b`,
`record-upload-2-1212b`, `record-cluster-1-1212b`, `record-cluster-2-1212b`,
`reach-live-1212b`, `reach-control-1212b`, `ordering-live-1212b` and
`ordering-premise-unmet-1212b`, with their 28 receipts under `chaos/receipts/`.
`chaos/loop/stops/2075-fix-record.md`, item 1, asks the same question for the fix of
#298 and has no answer in the tree.

## Options

1. **Later runs go back to the declared identity.** A session on the worker and under
   the role and login that `trusted_base` names probes the five fences, commits their
   receipts and makes the runs. No frozen text changes. The twelve runs of 12 December
   then stand as runs of another identity, and the owner says whether they count until
   that session has made its own. Undo: nothing to undo.
2. **The contract names the App and the workstream's worker.** At a freeze, by the route
   of an edit under `frozen_paths`: `trusted_base` names the identity that makes the
   runs and lists the mint as unfenced reach; `enforced_by` of the three AWS rows names
   the role that is refused; and the row `ks-no-workflow-file-push` gets a probe that
   can bound an installation token, such as a read of the token's permission names,
   beside a read of git's credential helper and of the home's SSH keys, with
   `enforced_by` worded for it. The five fences are then probed at the reviewed
   commit and their receipts committed, with the role's name in them, which needs the
   owner's word since the campaign keeps that name out of the repository today. The row
   changes make every receipt of record stale, so the runs are made again behind the
   freeze. Undo: restore the five texts, the probe and the earlier receipts and runs.
3. **Keep the texts and repeat the waiver for each remake.** Each later session asks
   for the waiver again, mints again and files its evidence beside its stop note. The
   five `stale-probe` lines stay, so no claim is rendered. Undo: nothing to undo.

## Recommendation

Option 2, at the next freeze, together with the texts that
`chaos/loop/stops/2075-fix-record.md` and `chaos/loop/stops/escape-pairs-1210.md` wait
on, so that one remake follows one change of the rows. Until then option 3 describes
what happens. The answer is the owner's, or that of the person a recorded owner
delegation names for it. Filing this stop passes no probe and lets no session make a
run or edit a frozen path.
