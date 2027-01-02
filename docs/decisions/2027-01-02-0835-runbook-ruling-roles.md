# 2027-01-02. An agent role rules each place of the failover runbooks that waited for an owner ruling

Ten places of five failover runbooks left a step or a question shut
because no owner ruling named an exit, a command, an approver or an
authority. Two places of the runbooks' README said the same in other
words: a fact that the owner has not fixed, and values that wait until
the owner sets them. Four places of three more runbooks held the
sentences that the README's second place sums up. Each place now names
the agent role that rules it, in a reviewed change of its runbook, and
the role that takes the question over. The roles are those of the
readiness record, `verification/readiness/failover.json`. The label
`O-12` or `O-13` behind a place names the open question, and it stays.

| Runbook | Place | What is not decided | Rules it | Takes it over |
|---|---|---|---|---|
| RB-correlated-hold | row Decision authority; step X2, Action | the exit of a shard at its last generation, and who decides it | failover operations lead | failover readiness lead |
| RB-hold-device | rows Decision authority and Execution ownership; step V4, Action | the decision to enable I/O on an impaired volume, its approver, its executor and its observer | failover operations lead | failover readiness lead |
| RB-hold-device | step M1, Action | the command of a host's reboot and its approver | failover operations lead | failover readiness lead |
| RB-orphan-cleanup | step 5, Action | the authority of a volume's delete | failover operations lead | failover readiness lead |
| RB-orphan-cleanup | step 3, Deviation | who may order a detach first, and by which command | failover operations lead | failover readiness lead |
| RB-attach-slots | step E1, Deviation | who may order a force-detach, and by which command | failover operations lead | failover readiness lead |
| README | Rules every runbook follows, "An unknown fact blocks" | a command, threshold, output or approver that the merged code and a reviewed change of the runbook have not fixed | failover operations lead | failover readiness lead |
| README | Parameters, "A row lifts no block" | the deadline of a handoff request, the supervisor's rerun period, the batch size of a zone's return and the controller's contract | failover operations lead | failover readiness lead |
| RB-handoff | step 2, Timeout, two sentences | the deadline of a handoff request, and the escalation bound of the wait for a command's decision | failover operations lead | failover readiness lead |
| RB-unknown-write | step 4, Timeout | the supervisor's rerun period | failover operations lead | failover readiness lead |
| RB-emergency-stop | row Decision authority; step 1, Action | the controller's contract (`O-12`) | failover operations lead | failover readiness lead |
| RB-activation | step 6, Deviation | three questions on a registration table that counts above its bound | failover readiness lead | failover operations lead |

- The first role rules its place in a reviewed change of that runbook.
  The second is its successor for the question: it takes the question
  over at a hand-over and rules it the same way.
- The author of such a change does not approve it.
- A role's title gives no authority. It says who does the work on a
  place. It approves no launch, accepts no risk, lifts no gate and grants
  no access. It orders no act of a runbook, approves none and stands in
  for no person of a step: `{oncall}`, `{approver}` and
  `{escalation_owner}` stay the persons of the operator file, an operator
  who meets such a step stops and escalates as before, and a step of two
  persons stays a step of two.
- The failover operations lead has every row but the last, since each
  asks who may order an act, who approves it or which value a step of an
  operator waits for. The failover readiness lead has the three
  questions of RB-activation, since step 13 of the activation decides
  with the answers.
- Step 1 of RB-emergency-stop keeps to its bound of words: it says that
  a reviewed change fixes the controller's contract, and the runbook's
  row on decision authority names the runbook and the two roles.

This change opens no step and sets no value. Every
`TBD - BLOCKS EXECUTION` of the eight runbooks and of the README stands
where it stood, in the header rows as in the steps: 13 in
RB-correlated-hold, 23 in RB-hold-device, 12 in RB-orphan-cleanup, 30 in
RB-attach-slots, 50 in RB-activation, 46 in RB-handoff, 3 in
RB-unknown-write, 21 in RB-emergency-stop and 6 in the README, before
and behind. Each sentence on what no code, no command and no production
binary does stays, and no place gains an approver, a command or an
exit. The word table
`crates/kestrike-tools/tests/readiness_words/tables/ruling-roles.json`
holds each place to its mark and its two roles.

Two searches went with the change, each over `docs/` and
`verification/` at the commit the change starts from, upper and lower
case alike. The first, for "owner ruling", "owner's ruling" and "the
owner's word", found 22 lines, 20 under `docs/` and 2 under
`verification/`.

| Where | Word |
|---|---|
| eight lines: the places of the first five runbooks that hold one of the phrases (the two force-detach places hold the label alone) | changed here |
| eight lines: entries of `docs/DECISIONS.md` | a record of the past |
| one line: RB-handoff, "an owner's ruling for this feature": a ruling that was made, on which no step waits | a record of the past |
| one line: `verification/invariants/findings-policy.md`, the owner's words of the enrollment | a record of the past |
| one line: `docs/agents/ci.md`, the `approval` member of the host stop controller's operator file | a safeguard that stays |
| one line: RB-zone-hold step 1, where a clear waits for the word of the wave's owner, a person of that step | a safeguard that stays |
| one line: RB-shard-unserved, "the owner's word `status`": a command word of the owner's program | stays: another sense, no ruling |
| one line: `verification/obligations.json`, the `reference` of `full-above-holds-before-the-bump`, which said that step F2 of RB-hold-device leaves a removal to an owner ruling. It now says what that step says: the step holds the removal's command at `TBD - BLOCKS EXECUTION`. It names no role, since the step names its two persons itself, and the record's `invariant` stays as it was | changed here |

The second, for "until the owner", "the owner sets" and "the owner
fixes", found 50 lines, 33 under `docs/` and 17 under `verification/`.
The first place of the README holds none of the six phrases and was
found beside them.

| Where | Word |
|---|---|
| five lines: the second place of the README and the four places of RB-handoff, RB-unknown-write and RB-emergency-stop | changed here |
| nine lines: entries of `docs/DECISIONS.md` | a record of the past |
| five lines: records under `verification/intake/` | a record of the past |
| two lines: two `reference` members of `verification/obligations.json` that withhold a case from credited receipts "until the owner clears the gate" | a safeguard that stays |
| one line: `docs/agents/ci.md`, where "the owner" is the platform owner of a hardware row, a lead | stays: another sense, no ruling |
| twenty-eight lines, where "the owner" is the owner process of a shard: eighteen in the hosted client's guide, the client host's page, the sizing page and six runbooks, and ten under `verification/` | stays: another sense, no ruling |

Reason: the entry of 2026-12-27 under "Guidance" of
[Decisions](../DECISIONS.md) that opens "The guides name an agent for
each decision" says that agents decide each matter, so a place that
waits for an owner's ruling stays shut for good, and nobody reads it as
his own. [The decision of 2026-12-31 on the readiness record](2026-12-31-2349-readiness-roles.md)
closed the same gap there, and the runbooks were no part of it.

This replaces no decision.
