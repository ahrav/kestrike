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
| What moves with every wave | 2: `provider-quotas`, `clock-prerequisite` | 7 | For the quotas, a change of a class's peak demand, of its recovery concurrency or of a limit, also where the quota listing reads as before. For the clock, each host that joins or is updated: step 12 of [RB-activation](../runbooks/failover/RB-activation.md) is read on that host | Headroom moves with every wave and with every other user of the account, and a host can be replaced on any day. A new reading is a comparison of numbers, or the checks of one step on each host |
| People and authority | 6: `support-model`, `oncall-coverage`, `vendor-escalation`, `operator-training`, `safety-alarm-routing-production`, `wave-authorization` | 30 | A change of the support hours, of an escalation path, of a provider's contact, of a pager's route or of its recipient; an engineer who joins the rota; an authority that is no longer independent; a changed decision procedure | Names and rotas change from month to month, and a new reading is short. `wave-authorization` reviews the authority and the procedure. Each writable wave still needs its own decision, also on the day after the review |
| Game days | 28: each item of the kind `staging`, over thirteen packages | 30 | A change of the staging zone's settings, routes or hosts; a guardrail that fires or changes after the run; a later run that contradicts it | It asks for one set of runs for a release candidate, which then waits no longer than a month |
| Reviewed texts | 4: `recovery-budgets`, `outcome-catalog`, `alarm-basis`, `security-review` | 90 | For the security review, an advisory on a part that it accepted; a changed report authentication, credential source or command path of the deploy gate; a reviewer who takes the acceptance back | The three others read texts of the repository. A reviewer's entry holds for one revision, so the days bound a revision that stays in service |
| Rehearsals | 3: `runbook-coverage`, `operator-procedures`, `unknown-write-tabletop` | 90 | A changed console or command that a step names; for `unknown-write-tabletop`, which reads the run record of its package, a guardrail as for a game day | A digest holds the runbook's bytes, so the days bound the practice of the people. A rehearsal takes several people from other work. `operator-procedures` names no source yet, and its number waits for one |
| Evidence from outside the repository with no date that the judge reads | 5: `end-contract`, `store-qualification`, `real-path`, `hit-latency`, `fis-pause` | 90 | Withdrawn or changed terms of the provider; a store, a volume or an instance that behaves otherwise than on the day of the run | No age bounds these grades today. The number says at which distance the readiness lead reads the evidence again by hand |
| Evidence inside the repository | 73: each item of the kinds `simulation` and `model`, and `suffix-damage` | 365 | No event that a date would show | No age bounds these grades today. What a run shows of its revision does not change with the days, so the distance to the next reading by hand is the longest |

## What an age does, and what it does not

`readiness judge` ages a `VERIFIED` grade where its evidence carries a
date: a reviewer's entry (the source `review`, 12 items), the run record
of a game day (`gameday:`, 29 items) and a rehearsal of a runbook
(`runbooks`, the item `runbook-coverage`). The grade stands through the
last day of the age and reads `STALE` from the next. Evidence with no
date, or with one after the judging day, reads `UNVERIFIED`. The earliest
of these limits also bounds the receipt's `valid_until`.

- Each value is a policy and rests on no measurement.
- An age confers no credit and lifts no gate. An item with no evidence
  stays `MISSING` at any number, the gate `evidence-age` keeps `lifted`
  false, and the verdict stays NOT READY.
- For 79 of the 121 items the judge reads no age today: 22 name a source
  of another kind, and 57 name none.

An age replaces no other bound. A reviewer's entry for another revision
reads `STALE` on its first day, and a rehearsal holds for the runbook's
bytes alone.

Inside its age, the judge sees no change that the supplied evidence does
not show. The fourth column names the changes for which the holder of an
item brings new evidence on the day of the change; no program watches for
them. Where an event shows that a value is too long, a reviewed change
shortens it.

A new item may hold null until the readiness lead sets its value. The
lift of `evidence-age` is a change of its own.

## The first day on which a limit falls due

For the evidence that stands on 1 January 2027 there is none, because no
dated evidence stands. Each of the 36 entries of
`docs/runbooks/failover/index.json` reads `DRAFT` with a null `rehearsal`,
and the tree holds no run record of a game day and no reviewer's entry.

A limit starts with the first dated evidence. Evidence of day D under a
limit of N days counts through day D + N. For evidence dated 1 January
2027 that gives:

| Days | The last day that it counts | `STALE` from |
|---|---|---|
| 7 | 8 January 2027 | 9 January 2027 |
| 30 | 31 January 2027 | 1 February 2027 |
| 90 | 1 April 2027 | 2 April 2027 |

So for evidence dated on this day or later, 8 January 2027 is the first
day on which a limit can fall due: for `provider-quotas` and
`clock-prerequisite`.

A limit changes nothing on a day by itself. A run of `judge` past it
reads the item `STALE`, and the item then keeps the verdict at NOT READY
unless an accepted exception covers it; no exception covers an item of a
floor. New evidence of a later day starts its own count.
