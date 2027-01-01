# 2026-12-31. An agent role holds each open policy item of the failover readiness record

`verification/readiness/failover.json` left its open policy items to the
project owner. Each of them now names an agent role, in the `owner` of a
gate or the `gap_owner` of an item. The label in brackets behind a role,
as `O-7`, names the open question behind the item, and it stays.

| Role | Gates | Items |
|---|---|---|
| failover readiness lead | `authority`, `evidence-age` | `wave-authorization` |
| game-day package leads, each for its package | `budgets` | `recovery-budgets` and the 26 items that wait for the deferred live game-day runs |
| failover operations lead | none | `support-model`, `oncall-coverage`, `vendor-escalation`, `operator-training`; beside the work `zone-status-alarms`, `alarm-basis` and `safety-alarm-routing-production` |
| capacity lead | none | `provider-quotas` |
| independent security reviewer | none | `security-review` |

- The lead of a game-day package sets that package's budgets, each with
  its reason in a reviewed change of the catalog. The failover readiness
  lead settles a budget that several packages share, as
  `re-enrollment-drain` and `origin-load` are today.
- The failover readiness lead sets each maximum evidence age and records
  the two roles of `authority`, in a reviewed change.
- The author of a change does not approve it. A not-applicable item
  needs the approver that the text of the readiness module asks for.
- A role's title gives no authority. It says who does the work on an
  item. It approves no launch, accepts no risk, lifts no gate and grants
  no access.
- The launch rule stays as it is until a change of its own. A named human
  authorizes each wave, as the receipt of `readiness judge` says. `launch`
  and `risk` name two different roles, a null one keeps the verdict at
  NOT READY, and the launch authority is neither a wave's change author
  nor its only risk accepter.

This change sets no value. Every budget, every `max_age_days`, every
`approver` and both roles of `authority` stay null, no `lifted` moves,
and `readiness check` prints what it printed before, `NOT READY` among
it.

Reason: the entry of 2026-12-27 under "Guidance" of
[Decisions](../DECISIONS.md) that opens "The guides name an agent for
each decision" says that agents decide each matter, so an item that
waits for the owner's answer stays open for good. The record was no part
of that entry.

This replaces no decision. The entry of 2026-12-12 there that opens "A
record names the work that owns a gap" stands: an item whose gap is a
piece of work still names that work.
