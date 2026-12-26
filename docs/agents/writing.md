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

A third case holds `REVIEW.md` to 10,000 UTF-16 code units, the characters
that Kilo's review service loads of it. No hook counts them:
`wc -m REVIEW.md` prints the count while the file holds ASCII alone, and the
last command of the block under [Enforcement](#enforcement) runs the case.

When editing instructions, use `/writing-for-agents` if available. Otherwise:

- Name the consumer, load trigger, required action, and completion gate.
- Keep universal rules in `AGENTS.md`; link branch-specific detail from its
  trigger. Give each rule one home.
- A rule a check can enforce belongs in CI or a hook, not in a guide.
- Put approval boundaries before mutations. Missing tools or authority stop work.
- Report unrun behavioral tests; wording alone does not prove agent compliance.

Read the [review policy](../../REVIEW.md) before a code review.

## Enforcement

`.github/workflows/agent-checks.yml` rejects comment-lint override markers
and runs, in its workspace suite, the hook's Rust cases and the
review-workflow contract cases, which also check that every link,
anchor, and backticked repository path in `REVIEW.md`, `AGENTS.md`, and
`docs/agents/` resolves in a clean clone.
`.github/workflows/tracker-references.yml`, a workflow of one job on a
GitHub-hosted runner that starts on pull requests and on pushes to `main`,
rejects tracker references in the head's tree. Run the same checks locally:

```sh
bash scripts/forbid-comment-markers.sh
bash scripts/tool.sh tracker-references --commit HEAD
cargo test -p kestrike-tools --test tools -- agent_hooks:: pre_push_checks::
cargo test -p kestrike-tools --test tools -- review_workflow::
```

`git config --local core.hooksPath .githooks` enables the tracked hooks. Each
hook starts its tools through [the launcher](tools.md#the-launcher), whose
build prints nothing unless it fails: the first commit in a checkout that
holds no build of the tools waits for that build, whose time
[the lane's reads](tools.md#the-lanes-reads) state, and no line is printed
until it ends. The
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
that the edits and the `git add` before its `git commit` never run. Staged
content that no commit holds stays in the object store after a later reset
until `git gc` prunes it. `git fsck --lost-found` writes each dangling blob as
a file, and the ID of each dangling tree, under `lost-found/other/` in
`git rev-parse --git-common-dir`. A refused commit leaves such a tree, which
holds the staged blobs: `git ls-tree -r <ID>` lists them by path and
`git cat-file -p <blob ID>` prints one.
