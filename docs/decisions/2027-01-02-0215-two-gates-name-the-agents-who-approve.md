# 2027-01-02. A fault run's package digest and the removal of a sweep root past its bound are each approved by two agents

Two guides held an act for an approval of the owner, who takes no part in a
run. Each now names the two agents who approve the act, and says that the
act stays undone where one of the two is missing. For these two places
words alone change: no line of the host stop controller, of a tool, of a
check or of a fixture.

## The two places

1. `docs/agents/ci.md`, "The host stop controller". The operator file
   named "the owner's approval of the package digest", its member
   `approval` changed "by the owner's word alone", and "the owner
   qualifies each alarm to signal the loss of its source". It says now:
   - Two agents make the approval, and neither of them built the package.
   - The lead of the ticket that asks for the run checks it first: the
     lead holds the digest against the package's bytes, and the package
     against its catalog row.
   - The driver of the campaign that starts the run then approves the
     digest, and `approver` of the member `approval` names both.
   - The driver, who approves, qualifies each alarm to signal the loss of
     its source within `observe_seconds`; the lead who checks the package
     holds that qualification against the alarm's configuration ahead of
     the approval; an alarm that nobody qualified admits no run.
   - Where either of the two is missing, no fault run is made. That is
     the default.
   - The operator file stays in the directory of the approval, and the
     member changes by the word of the one who approves alone, and only
     behind the check of the other.
2. `docs/agents/sim-hosts.md`, a sweep root whose suspect list has passed
   its upload bound. It said: "Keep the root and its build, and remove
   them only by an operator step the owner approves." It says now: the
   root and its build are removed only by an operator step; the driver of
   the campaign that holds the host decides that step; a second agent, who
   did not ask for it, checks it first and names each file with its digest
   and the place where its copy stands; where either cannot act, nothing
   is removed.

## What stands as it was

No safeguard went. An approval that stood with one person stands with two
agents, and with either of them missing the act stays undone. Every other term of
the host stop controller's part stands: one approval admits one run, the
spent mark, the directory of the operator file, and each refusal of the
controller. A narrower rule of `chaos/` binds beside the guide until that
text changes. The frozen paths keep their route of three judges, and a
gate on a credential keeps its approver. No byte of
`verification/obligations.json` changes.

## What this replaces

Each entry stays where it is in `docs/DECISIONS.md`. This decision replaces
the following words of three entries under "Guidance":

- The entry of 2026-12-27 that opens "The guides name an agent for each
  decision". Of its sentence "Three places keep their form" the second and
  the third place no longer keep theirs: "the operator file of a fault
  run, whose approval gates an account; and a sweep root past its upload
  bound, which is stored evidence". The first place, the chaos contract
  with its guide, keeps its form.
- The entry of 2026-12-03, in its clause "a gate on a credential, an
  account, stored evidence or a frozen path keeps its approver", and the
  entry of 2027-01-01, in its sentence "Each of them keeps its approver".
  For these two gates alone the approver is the pair of agents named
  above. Every other gate on a credential, an account, stored evidence or
  a frozen path keeps its approver, and the route of the entry of
  2026-12-10 stands.

One entry at the end of "Guidance" names this decision, since that page
keeps changes of the section on itself.

## Reason

The owner approves nothing during a run, so an act that waits for the
owner's approval stays undone for good, and the entry of 2026-12-27 left
these two gates in that state. An agent that approves its own request is
no replacement for that approval. So each gate names two agents: of a
fault run neither built the package, and of a removal the one who checks
did not ask for it. The act stays undone where one of the two is missing.

## Limits

No tool reads who filled `approver`, and the controller's checks of the
member are unchanged. The controller's help and two of its messages still
call the member the owner's approval; the guide says who fills it, and the
controller's words change with a change of the controller. No run was made
for this change.
