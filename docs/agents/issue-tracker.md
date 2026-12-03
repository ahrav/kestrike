# Issue Tracker

## Backend

GitHub Issues in `ahrav/kestrike`. Every command below carries
`-R ahrav/kestrike`. Use another tracker or migrate historical tasks only with
the approval of the approver that [the mutation gate](#mutation-gate) names,
on record ahead of the first use or write, and with the decision and its
reason recorded in `docs/DECISIONS.md`; a migration's writes pass that gate.
The change that records the decision rewrites this section and the commands
of this guide for the new backend, ahead of the first use, so the guide
names one tracker at every commit. Specifications,
plans, and issue state live here;
local planning files are not a second tracker.

Write issue content as public-safe material regardless of repository visibility.
Exclude private implementation names, internal URLs, credentials, and local-only
source material.

## Read Operations

Read a specification or ticket, including comments:

`gh issue view -R ahrav/kestrike <number-or-url> --comments`

Use `--json title,body,comments,labels,state,url` when structured output is
needed.

Find an issue by its work-item marker, including closed issues:

`gh issue list -R ahrav/kestrike --state all --search "in:body $MARKER" --json number,title,url,createdAt`

GitHub search can lag after creation. An empty result does not prove absence.

Every created body ends with:

`Work item: <spec-or-ticket-slug>-<UUIDv4>`

Generate one UUID per item with `uuidgen` or
`python3 -c 'import uuid; print(uuid.uuid4())'`. Show every marker in the
mutation preview. Before approval, search for each marker and require zero
hits. Never reuse a marker across items or approval rounds.

## Create A Specification

Create a temporary body file outside the worktree:

`BODY_FILE=$(mktemp "${TMPDIR:-/tmp}/issue-body.XXXXXX")`

Write the approved body, ending with its work-item marker, to `$BODY_FILE`.
Hold the approved title in `TITLE`, then run:

`gh issue create -R ahrav/kestrike --title "$TITLE" --body-file "$BODY_FILE"`

Capture the issue URL printed by the command as the stable reference. Remove
`$BODY_FILE` on every success, failure, or ambiguous exit path.

## Create An Implementation Ticket

Create blockers before blocked tickets so later bodies can link their issue
URLs.

For each approved ticket, create a fresh temporary body file:

`BODY_FILE=$(mktemp "${TMPDIR:-/tmp}/issue-body.XXXXXX")`

Write the approved body, ending with its work-item marker, to `$BODY_FILE`.
Hold the approved title in `TITLE`, then run:

`gh issue create -R ahrav/kestrike --title "$TITLE" --body-file "$BODY_FILE"`

Capture the printed issue URL as the stable reference. Remove `$BODY_FILE` on
every exit path.

## Update Existing Items

Title and body updates require the approver's approval of an exact preview,
as [the mutation gate](#mutation-gate) states it: issue numbers and URLs,
current title/body hashes, replacement titles, full body diffs, preserved
state, labels, relationships and work-item markers, and execution order.
Approval covers only that unchanged set. Apply serially. Immediately before each
write, re-fetch that exact issue and compare its title/body hashes and preserved
metadata with the approved preview. Stop before writing if anything differs.

Use an atomic conditional update only when the endpoint's support is verified;
bind it to the version just checked and stop on a precondition failure. Without
that support, the pre-write read and write still race. Disclose this limit in the
preview, so that the approval covers it, before proceeding. Never claim
that a later readback prevents lost concurrent edits.

Read each issue back after writing to verify approved content and preserved
metadata. Stop on the first failure, observed concurrent edit, or unknown outcome.
Reconcile by exact issue number and readback; never retry blindly. Re-preview
the remaining set and resume once the approver has approved that preview. Keep temporary manifests
and journals outside the worktree and remove them after reconciliation. Do not
edit comments.

## Parent Relationship

Every implementation ticket body contains:

`## Parent Specification`

`<specification issue URL>`

## Blocking Relationship

Every implementation ticket body contains:

`## Blocked By`

Use one blocker issue URL per bullet, or:

`None (can start immediately)`

## Agent-Ready State

Every implementation ticket body contains:

`**Status:** ready-for-agent`

No GitHub readiness label is configured. Setup and publishing workflows must
not create one.

## Mutation Gate

No tracker mutation is implied by a coding request. State changes, labels,
assignments, and relationships also require the approver's approval of the
exact target and change, followed by readback. Do not add, edit, or delete comments. Never
stage, commit, push, or run an automatic repository sync as a tracker step.

Every mutation in this guide has one approver, a seat other than the agent
that writes: the campaign's lead, or, where the lead is the agent that writes,
another seat of its campaign. Where no such seat approves, the mutation is not
made; a run outside any campaign has no approver and makes none. The approver
approves an exact mutation set by its digest, the SHA-256 of the preview's
text as shown. The approval is a record ahead of the first write: the approver
writes the digest and the word `approved` where the campaign keeps its
records. Immediately before the first write the agent computes the digest of
the set again and mutates only where it equals the approved one. An approver
that refuses says so, and the set is not applied. For the chaos loop
`chaos/approval-policy.md` stays the narrower rule: there an edit or a close
of an existing issue waits for the owner's approval of the exact change, and
the owner stands in the approver's place for that mutation. The preview, its
digest and the record ahead of the first write stay as this gate states them.
A guide that has an agent draft a ticket, as
[the design guide](design.md#accretive-design) does for a debt it leaves,
sets its own condition on that ticket and lifts none of this gate: the ticket
is published only with this gate's approver, and a run with no approver
reports the draft and publishes none.

Before any create command, show every title, complete body including its
work-item marker, parent link, blocker edge, and execution order. Require one
explicit approval of the approver for that exact mutation set.

A reference to an item in the same set does not exist before publication.
Show it as `<ref: <marker>>`, where `<marker>` is the referenced item's
work-item marker. Approval covers replacing exactly that placeholder with the
created issue URL. Any other body change requires a new preview and a new
approval.

## Failure Recovery

After any partial failure, make no further tracker write before the recovery
below. Report every created issue URL, every
uncreated item, and every item whose outcome is unknown. A timeout, lost
connection, or successful exit without a printed URL produces an unknown
outcome. Never retry creation blindly.

Resolve each unknown item by its exact marker:

1. Run the marker search from Read Operations. One hit resolves the item to
   that URL. Two or more hits mean the marker was reused; report every URL and
   ask the approver which issue to keep. A close of another one is a state
   change under [the mutation gate](#mutation-gate).
2. Zero hits do not prove failure because GitHub search lag has no documented
   bound. Also run:

   `gh issue list -R ahrav/kestrike --state all --author @me --limit 20 --json number,title,url,createdAt,body`

   Resolve only an issue whose body contains the exact marker line. Matching
   title or creation time alone is insufficient.
3. If both checks fail, report the marker, exact title, and attempt time.
   Keep the outcome unknown. Recreate only after the approver confirms the
   issue is absent from reads by number, which do not depend on the search
   index: every issue from the newest number down to one created before the
   attempt time, none of which holds the marker line. The recreation takes a
   new preview that shows those reads.

Resume only after every unknown outcome is resolved, the remaining mutation
set is recomputed, and the approver approves that remaining set. Never repeat the
full create loop.
