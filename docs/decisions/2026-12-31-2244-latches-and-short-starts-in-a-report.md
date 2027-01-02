# 2026-12-31. Where a latch, a kept status and a short start stand in a host's report

This narrows two entries of [the decisions](../DECISIONS.md) and changes no
code. Every sentence of the two that is not named here stands.

**The entry of 2026-12-22 that opens "The host report moved from schema 3 to
schema 4"**, in its rule REPORT-PER-PERIOD (`Agent::seal` of
`crates/kestrike/src/host/agent.rs`):

- **The place of a latch.** The entry puts a latch "in place of any entry its
  volume's fresh row would itself seal, or behind its pass's rows if the final
  status took the row". The latch of a hold on a collided or metadata-failed
  load stands at its volume's fresh row where that row would itself seal. Every
  other latch stands behind its pass's rows, whether its volume's row is fresh
  or stale.
- **A kept status goes ahead of a latch.** A volume gives a report one candidate
  at most: a final or last status that the agent kept of it for a later report,
  else its latch, else its row. So a report can leave out the entry of a latch
  that stands, also where it has free places.
- **A start that began short.** The entry says that a host whose processes send
  no entry seals an empty report. The agent makes an entry itself for a role
  this host owns whose last status is `Starting` or `Recovering`, names no
  tenure and carries no entry, where that status is labelled `held` or the role
  has begun more than once since it last served (`Agent::began_short`). It makes
  it at any age of the status: a fresh one at its row's place, a stale one
  behind the listed pass and its latches and ahead of the unlisted pass. The
  latch of a hold on a collided or metadata-failed load whose volume has no row
  that would itself seal follows both passes, as the entry says, and so follows
  such a start as well. A volume with a latch gives no such entry, and a report at
  `MAX_ENTRIES` can leave one out. The agent counts an incarnation as one start,
  at the first status of it that it takes while this host owns the role, where
  that status is not `Serving` with a tenure (`Agent::renews`). A `Serving`
  status with a tenure resets the count, and one that names no tenure does not.
  The final status of a hold on a collided or metadata-failed load is passed
  over, so a start of which the agent takes that status alone counts none. Two
  starts that meet in the status cell ahead of a take count once, and a
  `Serving` status that is overwritten there ahead of a take does not reset the
  count. Where this host gains the role, the count begins anew (`Agent::sync`):
  the role's last known incarnation counts as one start, also one that had
  served, so the next start that counts makes two unless the agent takes a
  `Serving` status with a tenure between them. Behind an incarnation that had
  served, an entry can then come earlier than the words "has begun more than once
  since it last served" have it. The starts ahead of that incarnation no longer
  count, so an entry can also come later. In each of these cases those words are
  not kept today.

**The entry of 2026-12-27 that opens "The held-restart latch stands through a
later incarnation's `Starting` status"**:

- The latch stands through the restart grace and ends on the agent's first turn
  past it (`Agent::expire`). The entry says that it ends one grace behind the
  first evidence of a later incarnation, and at that grace.
- The case that the entry names for the count is now
  `a_latch_carried_by_a_later_starting_status_ends_past_the_restart_grace_of_the_first_and_moves_no_health`.

Reason: a review of the latches held the two entries to the code, and these
clauses said less than it does. A reader who counts entries, or who waits for a
latch to end, takes a wrong answer from each.
