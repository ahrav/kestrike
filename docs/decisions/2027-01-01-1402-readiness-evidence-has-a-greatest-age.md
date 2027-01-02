# 2027-01-01. Each item of the failover readiness record holds a greatest age for its evidence

Each of the 121 items of `verification/readiness/failover.json` held
`max_age_days` null. Each now holds a number of days, set for seven
groups. [The entry on the readiness roles](2026-12-31-2349-readiness-roles.md)
gives these values to the failover readiness lead, in a reviewed change,
and this is that change. It replaces no decision.

Reason: with a null, dated evidence never turned stale by its date. A
review of an on-call rota from last year would have read the same as one
of this week.

| Group | Items | Days | What asks for new evidence at once, whatever the age | Why this many days at most |
|---|---|---|---|---|
| What moves with every wave | 2: `provider-quotas`, `clock-prerequisite` | 7 | For the quotas, a change of a class's peak demand, of its recovery concurrency, of a limit, or of what is used or reserved at any scope that the limit counts, also where the quota listing reads as before. For the clock, a host that comes into the step's scope, a changed time source, a changed bound of its error, and each other change that the retake rule of step 12 of [RB-activation](../runbooks/failover/RB-activation.md) names under **Retry or reconcile**. The step is then taken again for every host that the rule names | Headroom moves with every wave and with every other user of the account, and a host can be replaced on any day. A new reading is a comparison of numbers, or the checks of one step on each host |
| People and authority | 6: `support-model`, `oncall-coverage`, `vendor-escalation`, `operator-training`, `safety-alarm-routing-production`, `wave-authorization` | 30 | A change of the support hours, of an escalation path, of a provider's contact, of a pager's route or of its recipient; an engineer who joins or leaves the rota; a shift with nobody on it; a named authority or an owning team that changes or stands vacant; an authority that is no longer independent; a changed decision procedure; for the production test page, a repeat that is not delivered, or evidence that the intended recipient did not acknowledge the page cited | Names and rotas change from month to month, and a new reading is short. `wave-authorization` reviews the authority and the procedure. Each writable wave still needs its own decision, also on the day after the review |
| Game days | 28: each item of the kind `staging`, over thirteen packages | 30 | A change of the staging zone's settings, routes or hosts; a change of the filled package that the evidence relies on, or of a prerequisite of its exercise; a guardrail that fires or changes after the run; a later run that contradicts it | It asks for one set of runs for a release candidate; a run older than 30 days cannot count as fresh evidence |
| Reviewed texts | 4: `recovery-budgets`, `outcome-catalog`, `alarm-basis`, `security-review` | 90 | For the security review, an advisory on a part that it accepted; a changed report authentication, credential source or command path of the deploy gate | The three others read texts of the repository. A reviewer's entry holds for one revision, so the days bound a revision that stays in service |
| Rehearsals | 3: `runbook-coverage`, `operator-procedures`, `unknown-write-tabletop` | 90 | A change of the runbook or of what its index entry binds, a cited section and the source of an action among it; a change of a file that a rehearsed step runs, loads or hands to, in the tree or deployed, whether the index binds it or not ([Recording a rehearsal](../runbooks/failover/README.md#recording-a-rehearsal) names these files); a changed console or command that a step names; a later rehearsal or drill that contradicts the result: the holder stops using the earlier one on that day and does not wait until the contrary one is recorded; for `unknown-write-tabletop`, which reads the run record of its package, also a changed script or ground truth, a guardrail, the filled package or a prerequisite as for a game day | Digests hold the runbook and what its entry binds, so the days bound the practice of the people. A rehearsal takes several people from other work. `operator-procedures` names no source yet, and its number waits for one |
| Evidence from outside the repository with no date that the judge reads | 5: `end-contract`, `store-qualification`, `real-path`, `hit-latency`, `fis-pause` | 90 | Withdrawn or changed terms of the provider; a changed configuration of the qualified service, platform or volume; a qualification with another result; a store, a volume or an instance that is seen to behave otherwise than on the day of the run | No age bounds these grades today. The number says at which distance the readiness lead reads the evidence again by hand |
| Evidence bound to a revision, with no date that the judge reads | 73: each item of the kinds `simulation` and `model`, and `suffix-damage` | 365 | Another revision. At the same revision as well, a later result that contradicts a cited simulation, model, lane or acceptance result; for `suffix-damage`, also a new handoff of the hit gate or a qualification with another result | No age bounds these grades today. The evidence is bound to a revision, and the days alone do not change what it shows of that revision, so the distance to the next reading by hand is the longest |

## What an age does, and what it does not

Where dated evidence grades `VERIFIED`, ahead of the rule on a package
with no judge of its own, `readiness judge` lowers the grade to `STALE`
once the judging day stands more than N days after the evidence's date. An
age raises no grade and keeps none. The dated evidence is a reviewer's
entry (the source `review`, 12 items), the run record of a game day
(`gameday:`, 29 items) and a rehearsal of a runbook (`runbooks`, the item
`runbook-coverage`).

Through day N the age lowers nothing, and every other check still applies.
A `FAILED` grade stays `FAILED` on both sides of the limit. An otherwise
`VERIFIED` run of a package with no judge of its own reads `UNVERIFIED`
through that day and `STALE` from the next. Where the days cannot be
counted, because the inputs name no judging day or the evidence names no
date or a later one, a grade that would read `VERIFIED` reads
`UNVERIFIED`. The earliest limit among the items that read `VERIFIED` also
bounds the receipt's `valid_until`.

- Each value is a policy and rests on no measurement.
- An age confers no credit and lifts no gate. The gate `evidence-age` keeps
  `lifted` false, and the verdict stays NOT READY.
- No number stands in for what is missing. `judge` refuses a reviewer's
  entry with no date, ahead of any receipt. An item that applies and names
  no source, or an applicable item of the source `review` with no entry,
  reads `MISSING`. A runbook that an alarm names and that is a `DRAFT` with
  no rehearsal reads `UNVERIFIED`.
- For 79 of the 121 items the judge reads no age today: 22 name a source
  of another kind, and 57 name none.

An age replaces no other bound. A reviewer's entry for another revision
reads `STALE` on its first day, and a rehearsal holds only while the
runbook and what its index entry binds stay as they were, a cited section
and the source of an action among it.

Inside its age, the judge sees no change that the supplied evidence does
not show. The fourth column names the changes for which the holder of an
item brings new evidence on the day of the change. No program watches for
them between two runs; `check` and `judge` find some of them when they
run. For every review, the holder stops using an entry that its reviewer
withdraws or corrects, and brings the correction on that day, at the same
revision as well: the judge reads the entry that it is given and asks for
no later one. Where an event shows that a value is too long, a reviewed
change shortens it.

While the gate `evidence-age` is not lifted, a new item may hold null until
the readiness lead sets its value, and `check` lists the item. Once the
gate is lifted, a new item comes with its number, or its change opens the
gate again; else `check` refuses the record. The lift is a reviewed change
of its own.

## The first day on which a limit falls due

No evidence that the tree holds starts a limit. On 1 January 2027 each of
the 36 entries of `docs/runbooks/failover/index.json` reads `DRAFT` with a
null `rehearsal`, and the tree holds no run record of a game day and no
reviewer's entry.

Evidence that a caller supplies to `judge` can start one, and its date sets
the days. For evidence of day D under a limit of N days the last day of
the age is D + N, and the first stale day is the next. For evidence dated
1 January 2027 that gives:

| Days | The last day of the age | The first stale day |
|---|---|---|
| 7 | 8 January 2027 | 9 January 2027 |
| 30 | 31 January 2027 | 1 February 2027 |
| 90 | 1 April 2027 | 2 April 2027 |

So for evidence of that date the earliest last day is 8 January 2027 and
the first stale day is 9 January, for `provider-quotas` and
`clock-prerequisite`. For evidence of a later date both days move with it.

A limit changes nothing on a day by itself. Where a run of `judge` past it
reads an item `STALE`, the item keeps the verdict at NOT READY unless an
accepted exception covers it; no exception covers an item of a floor.
