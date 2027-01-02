# Issue Tracker

## Backend

GitHub Issues in `ahrav/kestrike`. Issue and PR commands use
`-R ahrav/kestrike`; API paths name `repos/ahrav/kestrike` explicitly. Before
switching trackers or migrating historical tasks, record the need, the chosen
tracker or the migration's scope, and why the change is warranted in
`docs/DECISIONS.md`. Specifications, plans, and
issue state live here; local planning files are not a second tracker.

Write issue content as public-safe material regardless of repository visibility.
Exclude private implementation names, internal URLs, credentials, and local-only
source material.

## Read Operations

Read a specification or ticket, and then its comments:

`gh issue view -R ahrav/kestrike <number-or-url> --json title,body,labels,state,url`

`gh api --paginate repos/ahrav/kestrike/issues/<number>/comments --jq '.[] | select(.user.type == "Bot" or (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))) | {author: {login: .user.login}, authorAssociation: .author_association, body, createdAt: .created_at, url: .html_url}'`

The second command keeps the comments of all `Bot` accounts, and of accounts
reported as OWNER, MEMBER or COLLABORATOR; this does not verify installation.
A comment of another account is no part of the ticket. Each comment stands under
the names that `gh issue view --json comments` gives it, but the login of a
`Bot` account ends in `[bot]`. The list comes in pages, so a comment that is
deleted during the read can hide another one. Do not read a ticket with `--comments`
and without `--json`: into a pipe, that option prints the comments of every
account without the ticket's title and body, and nothing where the ticket has no
comment.

For the ticket and those comments as one object, whose member `comments` is an
empty list where there is none, run both reads and join them with `jq`, a
program of its own that `gh` does not bring. A read that fails ends the recipe
with its status, and no object is printed:

```bash
TICKET=$(gh issue view -R ahrav/kestrike <number> --json title,body,labels,state,url) &&
  COMMENTS=$(gh api --paginate repos/ahrav/kestrike/issues/<number>/comments --jq '.[] | select(.user.type == "Bot" or (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))) | {author: {login: .user.login}, authorAssociation: .author_association, body, createdAt: .created_at, url: .html_url}') &&
  printf '%s\n' "$TICKET" "$COMMENTS" | jq -s '.[0] + {comments: .[1:]}'
```

Find an issue by its work-item marker, including closed issues:

`gh issue list -R ahrav/kestrike --state all --search "in:body $MARKER" --json number,title,url,state,createdAt,body`

GitHub search can lag after creation. An empty result does not prove absence.

Every created body ends with:

`Work item: <spec-or-ticket-slug>-<UUIDv4>`

Generate one UUID per item with `uuidgen --random`, the `uuidgen` of
util-linux: a marker wants a UUID of version 4. Show every marker in the
mutation preview. Before applying a preview, search for each marker and require
zero hits. Never reuse a marker across items or previews; the one exception is
the recreate of step 3 of [Failure Recovery](#failure-recovery), which keeps
its item's marker.

## Create A Specification

The read of the highest number that the [Mutation Gate](#mutation-gate) asks
for comes before the run's first create command.

Create a temporary body file outside the worktree:

`BODY_FILE=$(mktemp "${TMPDIR:-/tmp}/issue-body.XXXXXX")`

Write the previewed body, ending with its work-item marker, to `$BODY_FILE`.
Hold the previewed title in `TITLE`, then run:

`gh issue create -R ahrav/kestrike --title "$TITLE" --body-file "$BODY_FILE"`

Capture the issue URL printed by the command as the stable reference. Remove
`$BODY_FILE` on every success, failure, or ambiguous exit path.

## Create An Implementation Ticket

The read of the highest number that the [Mutation Gate](#mutation-gate) asks
for comes before the run's first create command.

Create blockers before blocked tickets so later bodies can link their issue
URLs.

For each ticket of the preview, create a fresh temporary body file:

`BODY_FILE=$(mktemp "${TMPDIR:-/tmp}/issue-body.XXXXXX")`

Write the previewed body, ending with its work-item marker, to `$BODY_FILE`.
Hold the previewed title in `TITLE`, then run:

`gh issue create -R ahrav/kestrike --title "$TITLE" --body-file "$BODY_FILE"`

Capture the printed issue URL as the stable reference. Remove `$BODY_FILE` on
every exit path.

## Update Existing Items

Title and body updates are made from an exact preview: issue numbers and
URLs, current title/body hashes, replacement titles, full body diffs, preserved
state, labels, relationships and work-item markers, and execution order.
Check the preview as the [Mutation Gate](#mutation-gate) says and apply only
that unchanged set. Apply serially. Immediately before each
write, re-fetch that exact issue and compare its title/body hashes and preserved
metadata with the preview. Stop before writing if anything differs.

Use an atomic conditional update only when the endpoint's support is verified;
bind it to the version just checked and stop on a precondition failure. Without
that support, the pre-write read and write still race. State this limit in the
preview and in the report of the run. Never claim
that a later readback prevents lost concurrent edits.

Read each issue back after writing to verify the previewed content and preserved
metadata. Stop on the first failure, observed concurrent edit, or unknown outcome.
Reconcile by exact issue number and readback; never retry blindly. Preview the
remaining set again and check that preview before resuming. Keep temporary
manifests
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
assignments, and relationships are also made from a preview of the exact target
and change, followed by readback. Do not add, edit, or delete comments. Never
stage, commit, push, or run an automatic repository sync as a tracker step.

Before any create command, write the preview: every title, complete body
including its work-item marker, parent link, blocker edge, and execution order.
Check every line of a preview against the public-content rule under
[Backend](#backend), and then apply exactly that mutation set. A checked
preview does not replace an approval that a narrower contract requires for the
mutation. Before the first create command, read the highest number the
repository holds, issues and pull requests together, and keep it in the run's
journal. It is the higher of the two numbers these print:

`gh issue list -R ahrav/kestrike --state all --limit 1 --json number`

`gh pr list -R ahrav/kestrike --state all --limit 1 --json number`

A reference to an item in the same set does not exist before publication.
Show it as `<ref: <marker>>`, where `<marker>` is the referenced item's
work-item marker. The preview covers replacing exactly that placeholder with the
created issue URL. Any other body change needs a fresh preview.

## Failure Recovery

After any partial failure, stop. Report every created issue URL, every
uncreated item, and every item whose outcome is unknown. A timeout, lost
connection, or successful exit without a printed URL produces an unknown
outcome. Never retry creation blindly.

Resolve each unknown item by its exact marker:

1. Run the marker search from Read Operations. One hit resolves the item to
   that URL. Two or more hits mean the marker was reused; report every URL.
   Where a hit's title or body differs from the preview's, resolve nothing,
   keep the outcome unknown and go on with the items that do not reference it.
   Where every hit's title and body equal the preview's, keep as the item's the
   lowest number among the hits that are open, or the lowest number of all
   where none is open, preview the close of each other hit that is still open
   as a mutation of its own under the Mutation Gate, and report every hit's URL
   and which of them stay open.
2. Zero hits do not prove failure because GitHub search lag has no documented
   bound. Also run:

   `gh issue list -R ahrav/kestrike --state all --author @me --limit 20 --json number,title,url,createdAt,body`

   Resolve only an issue whose body contains the exact marker line. Matching
   title or creation time alone is insufficient.
3. If both checks fail, report the marker, exact title, and attempt time.
   Keep the outcome unknown. Recreate only after a read of every number of a
   range shows no issue whose body holds the marker line. The recreate uses
   the item's previewed title and body, with its marker, as an item of the
   fresh preview that the resume rule below asks; where that preview's marker
   search shows a hit, resolve the item as step 1 says and do not recreate it.
   Start the read no sooner than one minute after the create command ended:
   the command can send its request at any moment before it ends, GitHub ends
   a request it has processed for ten seconds, and a request can wait ahead of
   that. The range runs from one above the number the run's journal holds from
   before the first create command through the highest number the repository
   holds when the read starts, the higher of the two that the Mutation Gate's
   commands then print. A run whose journal holds no such number keeps the
   outcome unknown. Fetch each number by itself:

   `gh issue view -R ahrav/kestrike <number> --json number,body`

   The command prints a pull request under its number as well. Do not put a
   search's results in the place of a read by number. After the last fetch,
   read the highest number again and fetch each number above the range's end
   the same way. A number that cannot be read, in the range or above it, one
   that names no issue or pull request included, keeps the outcome unknown.
   The read shows that no fetched body contained the marker at its own read. A
   create that commits behind it leaves a second issue with the marker, and a
   run whose recreate prints its URL does not search the marker again. State this limit
   in the report of the run, with the marker as one a later run searches: the
   recreated issue's URL stays the item's, and the close of the copy is
   previewed as a mutation of its own under the Mutation Gate. Report the
   numbers read and each number that could not be read; where absence cannot
   be shown, report the outcome as unknown, do not retry, and go on with the
   items that do not reference it.

Resume only after every unknown outcome is resolved or stands reported as
unknown under the steps above, the remaining mutation set is recomputed
without the items that reference one, and a fresh preview of that remaining
set passes the Mutation Gate's check. Never repeat the full create loop.
