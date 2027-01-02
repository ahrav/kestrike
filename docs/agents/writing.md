# Writing

Apply these rules to chat, docs, comments, commit messages, review descriptions,
and agent handoffs. Preserve technical facts and uncertainty when shortening text.

Start with the answer or action. Use short sentences, active voice, concrete
nouns, and plain words. Remove filler, hype, stock phrases, fake friendliness,
and statements about the act of explaining. Use headings and lists only when
they improve scanning. State missing evidence instead of inventing certainty.
Preserve quoted text, code, commands, paths, identifiers, logs, diffs, and JSON
exactly. A quotation written into a tracked file follows
[the tracker rule](comments.md#tracker-references) for a tracker reference it
holds. [The comment rules](comments.md) govern source comments.

## Agent instructions

A writer who needs room in `AGENTS.md`, which a case holds to 32,768
bytes, moves the detail of the file's longest rule, word for word, into the
guide that the rule names, in the same pull request. The rule keeps its
trigger and its command and links the moved text. No rule's words change to
make room. A second case holds each line of the file to 2,000 UTF-16 code
units, and a writer breaks a longer line at the end of a sentence. The entry
of 2026-12-22 under "Guidance" in `docs/DECISIONS.md` names the loader
behind each bound.

When editing instructions, use `/writing-for-agents` if available. Otherwise:

- Name the consumer, load trigger, required action, and completion gate.
- Keep universal rules in `AGENTS.md`; link branch-specific detail from its
  trigger. Give each rule one home.
- A rule a check can enforce belongs in CI or a hook, not in a guide.
- Put approval boundaries before mutations. Missing tools or authority stop work.
- Report unrun behavioral tests; wording alone does not prove agent compliance.

Read the [review policy](../../REVIEW.md) before a code review.

## Figures of a run

This repository is public, and a page under `docs/` holds no time, rate or share
that a run of ours read: of the product, of a drive or of a host. Take such a
figure out and say what holds without it. A sentence that says what holds may
add "measured" with the SHA-256 of the record's file, as
[the decision on figures](../decisions/2026-12-31-0915-run-figures.md) states. A
bracket in the place of a number tells a reader nothing, so write none.

Five kinds of figure are free. Where the tool `scan-document-figures` refuses
one of them, set its mark. A mark stands alone on its line, with a blank line or
the page's start above it, at most three columns in, outside a quote and a
fence. It covers the one block directly below it: the lines up to the next blank
line, or, where the next line opens a fence, up to that fence's own closing line.
The block stands at the mark's column.

| Mark | The figure is |
| --- | --- |
| `<!-- figures: bound -->` | a number that the code or a stated configuration fixes |
| `<!-- figures: input -->` | what a run or a case was given: how much, how long, how many |
| `<!-- figures: tool-time -->` | a time of a tool, a test or a build |
| `<!-- figures: fault-outcome -->` | the outcome of a fault test, such as how much a crash lost |
| `<!-- figures: simulated MODULE::CASE -->` | a number that the named committed case gives again, digit for digit, at each start, with no drive and no host read |

The tool cannot check that a mark is true. It lists each sentence and row that
passed by a mark, so read that list in review. The pre-push hook runs it on a
push that changes `docs/`; run it yourself with
`bash scripts/tool.sh scan-document-figures --base origin/main`. Its help, `-h`,
states what it refuses and what it misses.

## Enforcement

`.github/workflows/agent-checks.yml` rejects comment-lint override markers
and runs, in its workspace suite, the hook's Rust cases and the
review-workflow contract cases, which also check that every link, every
anchor, and every backticked path that opens with a repository directory
in `REVIEW.md`, `AGENTS.md`, `docs/agents/` and the pages of
`docs/runbooks/failover/` resolves in a clean clone, but for the four
placeholders that the runbooks' `README.md` writes. They hold `README.md`,
`SECURITY.md` and each entry named `*.md` directly under `docs/` other than
`docs/DECISIONS.md`, whether `README.md` links to it or not, to the same
check, but for the one path that `README.md` names in an SPDK tree.
`.github/workflows/tracker-references.yml`, a workflow of one job on a
GitHub-hosted runner that starts on pull requests and on pushes to `main`,
rejects tracker references in the head's tree. Run the same checks locally:

```sh
bash scripts/forbid-comment-markers.sh
bash scripts/tool.sh tracker-references --commit HEAD
cargo test -p kestrike-tools --test tools -- agent_hooks:: pre_push_checks::
cargo test -p kestrike-tools --test tools -- review_workflow::
```

`git config --local core.hooksPath .githooks` enables the tracked hooks. The
pre-commit hook runs the marker check on staged additions, then the tool
`tracker-references` on each file the index changes, and then holds the whole
index to [the no-Python rule](tools.md#the-no-python-rule); the pre-push hook holds
each pushed tip to that rule, runs
[the pre-push checks](ci.md#pre-push-checks) through the tool
`pre-push-checks`, then a configured global
pre-push hook. Inspect existing hooks before
changing the hook path and keep their checks. Workstation steering hooks review
comments and prose; they can fail open, so follow the policy when none runs.
When the tracked hooks refuse a commit or push, they leave the index and the
worktree as they were. A
global pre-push hook answers for its own changes: the tracked hook runs it and
returns its status. Edits lost in an agent session come from tooling outside
the repository, such as a steering hook that refuses a whole shell command so
that the edits and the `git add` before its `git commit` never run.

Behind a refused commit of staged changes look at the index first, which still
holds them; behind `git commit -a` or a commit with paths the change stands in
the worktree. Staged content that no commit holds stays in the object store after
a later reset until `git gc` prunes it. `git fsck --lost-found` then writes, in
`git rev-parse --git-common-dir`, each dangling blob as a file and the ID of each
dangling tree below `lost-found/other/`, and the ID of each dangling commit below
`lost-found/commit/`. A commit that a hook refused has written the
tree of the staged files. One that Git itself refused has done so where it failed
behind that write, as for an empty message or a missing address, and not where it
failed ahead of it, as at a standing `index.lock`, an unmerged path or a pathspec
that matches nothing. Neither promises an entry there: a tree that an earlier
commit holds too does not dangle, and a commit that failed at its branch's own
lock dangles itself and holds its tree. `git ls-tree -r <ID>` lists the blobs of
such a commit or tree by path, and `git cat-file -p <blob ID>` prints one.
