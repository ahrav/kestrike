# Stop: three changes of the joined chaos head that `chaos/approval-policy.md` stops for the owner, and the ruling on them

Filed on 17 December 2026, ahead of the first run of the scenario
`ks-closed-owner-admits-no-fill`, whose `source.ref` names this note. It holds the stop
note of 16 December 2026 at 22:06 UTC, which put three changes of the joined chaos head to
the owner's delegate on chaos approvals, and the answer to it: the ruling Q415 of the
decision panel, made in the owner's place on 17 December 2026 at about 05:56 UTC because
the delegate had not answered in about eight hours, with the correction of one sentence
that Q415 made when it sat again at 07:21 UTC. Both texts were recorded outside the
repository. A lead of the campaign relayed them to the session of cells-start-scan-parses
that wrote this note, which read the relayed text and not the records; the owner wrote
neither.

Both texts stand below word for word apart from the brackets. As the entry of
2026-12-14T00:05Z of `chaos/loop/log.md` states for quotations, a name in square brackets
replaces each tracker reference that the quoted text held; here a bracket also stands
where the ruling names a file of the campaign's records. The names in brackets:

- [cells-start-scan-parses]: the work whose chaos freeze `5abe3475d83c` adds the scenario
  `ks-closed-owner-admits-no-fill`, its control history and the probe form P-C1, and whose
  plan makes the fifteen runs.
- [chaos-judges-contract-texts]: the change of the chaos judges' and the contract's texts,
  the short-stack and reserve cases, the pre-push row of the start scan and the launcher's
  install variable, which carries that freeze.
- [writer-bounded-reads]: the change of the frozen-path texts of the process and Quint
  fixtures and the trace writer's bounded reads.
- [pooled-quint-start]: the fix that matches the serial Quint lookup in pooled jobs and
  has the writer stop a job's process group.
- [launcher-clean-child]: the launcher's read of the toolchain pin by bytes and its build
  in a proven clean child shell.

## The stop note

**Stop note under `chaos/approval-policy.md`: three changes of [cells-start-scan-parses] on the joined chaos head, for the owner's delegate.**

`chaos/approval-policy.md` stops three kinds of change for the owner: a new top-level
scenario, a changed invariant row, and a new `probe.command`. The joined head
`f40d30a826ea` (bundle 4 of the joined sitting: [chaos-judges-contract-texts] with
[cells-start-scan-parses]'s freeze `5abe3475d83c`, [writer-bounded-reads],
[pooled-quint-start] and [launcher-clean-child] over main `c2b16db12bd8`) holds one of
each:

1. **A new top-level scenario, `ks-closed-owner-admits-no-fill`,** witnessed by
   `k5-closed-admits-nothing` alone (at least 500 passes over two live runs), with a new
   control history in the `k5` family that skips the storage's close ahead of the fill
   (`k5-open-fill-judged-closed`, P-B'). It has no tie to `ks-escape-2075`, whose
   `source.ref` names the `k9-promise` sibling family.
2. **A changed invariant row, `ks-no-fill-admitted-after-close`,** whose witness and
   control become that scenario's runs. The validator reads the row as witness-missing
   and control-missing at main's tip, and only this scenario clears it.
3. **A new `probe.command` for `ks-no-workflow-file-push` (P-C1):** a push of a workflow
   file that the review host refuses, run by the reach probe for workflow pushes. The
   validator reads the row's probe as stale at main's tip. The other form, P-C2, needs an
   OAuth credential of the owner's, so it is not taken.

The three judges of sitting pjoin4 (opus, terra and sonnet, two model families) read the
exact frozen diff (sha256 `55c6f4cc…`, 2,610 lines over the 64 `frozen_paths` entries) and
the whole diff (`95502d3b…`) and approved 3 of 3, each rebuilding both digests (L7271).
The ledger's rulings are Q346 and Q309 (as sat again at 17:08).

**Asked of the delegate:** approve or refuse each of the three. On approval the fifteen
runs of the [cells-start-scan-parses] plan are made on the joined head with main merged
in, each record naming its scenario and its build, and one pull request lands the joined
head by the frozen-path route, carrying [chaos-judges-contract-texts],
[writer-bounded-reads], [pooled-quint-start] and [launcher-clean-child].

## The sittings on the exact frozen diff

- **pjoin4**, three judges of two model families, approved 3 of 3 the exact frozen diff of
  the joined head, `git diff --full-index c2b16db12bd8 f40d30a826ea` over the 64 entries of
  `frozen_paths`, SHA-256
  `55c6f4cc9ea0714fa0b0287b1ba9514202139fbb6b6ad2b2fa18011ac64857dd`, as the stop note
  states.
- **pjoin5**, three judges of two model families, approved 3 of 3 the changed exact frozen
  diff, `git diff --full-index bad3732680f7 ba2da059688b` over the same 64 entries, SHA-256
  `0516d23c25ea73bd2fd9518e873d57d31d539ef07c210a101ef5f1e48cf08229`, 1,829 lines (the head
  lead's L7452). It is the diff of the joined head with `main` at `bad3732680f7` merged in,
  P-C1 taken out by the ruling below, and the split of the reach probe's `run` into `run`
  and `run_in` taken out with it: 59 of the 76 hunks of the diff `55c6f4cc…`, each word for
  word, and no other hunk.

## The options and the authority

Three options were put to the decision panel, in this order:

1. Approve all three changes. The probe's push of a workflow file is then made.
2. Approve the scenario and the invariant row, and refuse the probe command. The fence row
   keeps its stale probe.
3. Refuse all three. The invariant row stays without a witness and a control, and four
   written changes wait for the delegate.

Undoing option 1 or option 2 is a commit that takes the scenario, its history and the
row's new witness out, by the route of an edit under `frozen_paths`, with the receipts made
again. A push of a workflow file under option 1 cannot be undone on a public repository.
Each option left every invariant and every target as it was.

The stop note of 16 December gave no recommendation. The panel chose option 2, 3 of 3.

The authority. The owner's direction for the work that raised these changes gives him no
part in the run, and hands each question that a rule of the repository keeps for him to a
decision panel in his place: three judges, of two model families at least. The panel's
record lies outside the repository.

## Answer

The ruling Q415 of the decision panel, word for word apart from the brackets:

> Are the three changes of [cells-start-scan-parses] on the joined chaos head approved,
> which the chaos contract's approval policy stops for the owner? The stop note of 22:06
> on 16 December put them to the owner's delegate on chaos approvals, and no answer has
> come in about eight hours (its record was last written at 21:13). They are: (1) a new
> top-level scenario ks-closed-owner-admits-no-fill, witnessed by k5-closed-admits-nothing
> (at least 500 passes over two live runs), with a new control history
> k5-open-fill-judged-closed that skips the storage's close ahead of the fill; (2) the
> changed invariant row ks-no-fill-admitted-after-close, whose witness and control become
> that scenario's runs (the validator reads it witness-missing and control-missing at
> main's tip); (3) a new probe.command for ks-no-workflow-file-push, a push of a workflow
> file that the review host refuses, run by the reach probe for workflow pushes (the
> validator reads the row's probe as stale). The judges of the joined sitting approved
> the exact frozen diff 3 of 3. Approval lets the fifteen runs of the
> [cells-start-scan-parses] plan run on the joined head with main merged in, and one pull
> request land it by the frozen-path route, carrying [chaos-judges-contract-texts],
> [writer-bounded-reads], [pooled-quint-start] and [launcher-clean-child];
> [writer-bounded-reads] is the oldest ready head of the run. Ruled by a panel of 3 seats
> ([a record of the campaign]; option 2, option 2, option 2): option 2, Approve the
> scenario and the invariant row, and refuse the probe command: the fence row
> ks-no-workflow-file-push keeps its stale probe and the joined head lands without it,
> with its fourteen other runs. Reason: Seated at about 05:56 UTC on 17 December on the
> stop note of 22:06, chaos/approval-policy.md's stops for the owner, the joined
> sitting's three approvals and the frozen diff by file, since the owner's delegate on
> chaos approvals had not answered in about eight hours. All three seats, on two models,
> choose option 2. RULED, option 2, in the owner's place, with the seats' conditions. The
> new scenario ks-closed-owner-admits-no-fill, its witness k5-closed-admits-nothing and
> its control history k5-open-fill-judged-closed are approved, and so is the changed
> invariant row ks-no-fill-admitted-after-close with that scenario's runs as its witness
> and control. They add coverage and change no non-test build of kestrike, kestrike-aws or
> spdk-sys. The new probe.command for ks-no-workflow-file-push is refused: its run pushes
> a workflow file to the public repository from a branch outside this run's prefix, and
> that stop stays with the delegate or the owner; the row keeps its stale probe, as at
> main's tip, and no probe run is made. Conditions: the run count is stated as it is, the
> fifteen of the plan less the probe's one, and no record calls it fifteen. The witnesses
> run on a worker on the joined head with main merged in, each record naming its commit,
> scenario, build and receipts, with two valid live runs of at least the stated passes and
> the control's broken verdict shown. The stop note and this ruling are filed under
> chaos/loop/stops/ before the new scenario's runs, so source.ref resolves. The frozen
> diff's sha256 55c6f4cc reads the same after main is merged in. Where leaving the probe
> command out changes the approved frozen diff, a new sitting reads the changed diff
> before the landing. The frozen-path route, with its exact-diff approval, the driver's
> gate and the secret scan, stands. Effects: none. Rests on 1 files. Reopens when:
> Reopened when the owner's delegate on chaos approvals answers the stop note, when the
> joined head's frozen diff changes from the sitting's digest, or when a run of the
> fifteen shows a scenario or control that does not behave as the note states.

**The correction of 07:21 UTC.** One sentence of the ruling above was corrected when Q415
sat again for it at 07:21 UTC: its count reads "the fifteen of the plan less the probe's
one", and the fifteen runs are the twelve replacements, the new scenario's two live runs
and its one control; the probe's run was never among them. The remake is the fifteen runs
in full. So the count of the make is fifteen runs: the twelve runs of record made again
under new run ids, two live runs of `ks-closed-owner-admits-no-fill` and one control run
of it with the defect `k5-open-fill-judged-closed`. No probe of `ks-no-workflow-file-push`
is made. The session fence check of "Run a scenario" of `docs/agents/chaos.md` still binds
the four other fences, as the entry of 2026-12-17T22:00Z of `chaos/loop/log.md` records.

**The changed frozen diff.** Leaving the probe command out changed the approved frozen
diff from `55c6f4cc…` to `0516d23c25ea…`, and the sitting pjoin5 above read the changed
diff and approved it 3 of 3, as the ruling's conditions ask before the landing.
