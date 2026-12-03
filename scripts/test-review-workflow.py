#!/usr/bin/env python3
"""Check the security and posting contract of the Claude review workflow."""

import base64
import json
import math
import os
import re
import subprocess
import tempfile
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
WORKFLOW = ROOT / ".github/workflows/claude-code-review.yml"
RUST_LANES = ROOT / ".github/workflows/agent-checks.yml"
REVIEW_POLICY = ROOT / "REVIEW.md"
CRATES = sorted(ROOT.glob("crates/*/Cargo.toml"))

REPO = "ahrav/kestrike"
NUMBER = "574"
HEAD_SHA = "414eae0afb864a912c79455ca4c85341214c507e"
HEAD_SHA_EXPR = "${{ github.event.pull_request.head.sha }}"
BASE_SHA = "bd835fdb85c6521a5a1558c7209c5fe6360d8575"
BASE_SHA_EXPR = "${{ github.event.pull_request.base.sha }}"
STABLE = "1.99.0"
RUNNER_TEMP = "/home/runner/work/_temp"

# Kilo's review service truncates REVIEW.md past this many characters and loads
# only the prefix, so every rule past the limit is lost to that reviewer.
KILO_GUIDANCE_LIMIT = 10_000

# The entry points and agent guides an agent reads before work; each named path
# must exist in a fresh clone.
GUIDANCE = [ROOT / "REVIEW.md", ROOT / "AGENTS.md", *sorted((ROOT / "docs/agents").rglob("*.md"))]

# Paths `.gitignore` keeps out of every clone; guidance may name them as local
# working records.
LOCAL_ONLY = ("docs/lessons/", "docs/policies/", "docs/specs/", "docs/superpowers/")
LOCAL_ONLY_MARK = "local-only: "
OUTSIDE_MARK = "outside the repository: "

POLICY_POSTING_BANS = (
    "Stay read-only.",
    "Return review findings without posting comments or mutating issues.",
)


def render(text):
    """Substitute the workflow expressions with one concrete pull request."""
    return (
        text.replace("${{ github.repository }}", REPO)
        .replace("${{ github.event.pull_request.number }}", NUMBER)
        .replace(HEAD_SHA_EXPR, HEAD_SHA)
        .replace(BASE_SHA_EXPR, BASE_SHA)
        .replace("${{ env.STABLE }}", STABLE)
        .replace("${{ runner.temp }}", RUNNER_TEMP)
        .replace("${{ github.event.action }}", "synchronize")
    )


def split_rules(value):
    """Split an --allowedTools or --disallowedTools value on commas outside parentheses."""
    rules, depth, current = [], 0, ""
    for char in value:
        if char == "," and depth == 0:
            rules.append(current.strip())
            current = ""
            continue
        depth += {"(": 1, ")": -1}.get(char, 0)
        current += char
    rules.append(current.strip())
    return [rule for rule in rules if rule]


DEFAULT_BRANCH = "main"
LOWER_BRANCH = "stack/lower"
# A run cancels the pending and running runs of its own group and of no other,
# so a run in NOOP_GROUP leaves the review of the same pull request untouched.
REVIEW_GROUP = f"claude-code-review-{NUMBER}"
NOOP_GROUP = f"{REVIEW_GROUP}-noop"
TITLE_EDIT = {"title": {"from": "an earlier title"}}


def retarget_from(branch):
    """Return the `changes` object of an `edited` event that moved the base off branch."""
    return {"base": {"ref": {"from": branch}, "sha": {"from": BASE_SHA}}}


def pull_request_event(action, base=DEFAULT_BRANCH, changes=None, draft=False, head_repo=REPO):
    """Return the expression context of one `pull_request` event on pull request NUMBER.

    `base` is the base branch once the event has happened. `changes` is the
    payload's `changes` object, which GitHub sends with an `edited` event alone.
    """
    event = {
        "action": action,
        "pull_request": {
            "number": int(NUMBER), "draft": draft,
            "base": {"ref": base}, "head": {"repo": {"full_name": head_repo}},
        },
        "repository": {"default_branch": DEFAULT_BRANCH},
    }
    if changes is not None:
        event["changes"] = changes
    return {"github": {"repository": REPO, "event": event}}


EXPRESSION_TOKEN = re.compile(r"\s*(&&|\|\||==|!=|[()]|'(?:[^']|'')*'|[A-Za-z_][\w.-]*)")
EXPRESSION_LITERALS = {"null": None, "true": True, "false": False}


def evaluate(expression, context):
    """Return the value GitHub gives an Actions expression in a context of nested dicts.

    Reads property paths, quoted strings, `null`, `true`, `false`, `==`, `!=`,
    `&&`, `||` and parentheses, and refuses every other text. An absent
    property is null, which `==` and a rendered `${{ }}` do not tell from the
    empty string; `&&` and `||` return one of their operands; `==` follows `same`.
    """
    text, tokens, position = expression.strip(), [], 0
    while position < len(text):
        token = EXPRESSION_TOKEN.match(text, position)
        if token is None:
            raise AssertionError(f"the expression model cannot read {text[position:]!r}")
        tokens.append(token.group(1))
        position = token.end()
    tokens.reverse()

    def take(expected=None):
        token = tokens.pop() if tokens else None
        if token is None or expected not in (None, token):
            raise AssertionError(f"the expression model cannot read {text!r}")
        return token

    def operand():
        token = take()
        if token == "(":
            value = either()
            take(")")
            return value
        if token.startswith("'"):
            return token[1:-1].replace("''", "'")
        if token in EXPRESSION_LITERALS:
            return EXPRESSION_LITERALS[token]
        if re.fullmatch(r"[A-Za-z_][\w.-]*", token) is None:
            raise AssertionError(f"the expression model cannot read {text!r}")
        value = context
        for name in token.split("."):
            value = value.get(name) if isinstance(value, dict) else None
        return value

    def equality():
        value = operand()
        while tokens and tokens[-1] in ("==", "!="):
            equal = take() == "=="
            value = same(value, operand()) == equal
        return value

    def both():
        value = equality()
        while tokens and tokens[-1] == "&&":
            take()
            right = equality()
            value = right if truthy(value) else value
        return value

    def either():
        value = both()
        while tokens and tokens[-1] == "||":
            take()
            right = both()
            value = value if truthy(value) else right
        return value

    value = either()
    if tokens:
        raise AssertionError(f"the expression model cannot read {text!r}")
    return value


def truthy(value):
    """Return whether GitHub reads value as true: all but null, false, 0 and the empty string."""
    return value is not None and value != 0 and value != ""


def same(left, right):
    """Return whether GitHub's `==` holds between two values.

    Two strings compare without case. An object or array equals itself alone.
    Every other pair compares as numbers, where null is 0, a string that is no
    number is NaN, and NaN equals nothing.
    """
    if isinstance(left, str) and isinstance(right, str):
        return left.lower() == right.lower()
    if isinstance(left, (dict, list)) or isinstance(right, (dict, list)):
        return left is right
    return number(left) == number(right)


def number(value):
    """Return value as GitHub casts it for a comparison of unlike types."""
    if not isinstance(value, str):
        return float(value or 0)
    try:
        return float(value.strip() or 0)
    except ValueError:
        return math.nan


def interpolate(template, context):
    """Return template with each `${{ }}` expression replaced by its value; null renders empty."""
    def value(match):
        result = evaluate(match.group(1), context)
        return "" if result is None else str(result)
    return re.sub(r"\$\{\{(.*?)\}\}", value, template)


class ReviewWorkflow(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.text = WORKFLOW.read_text()
        cls.lines = cls.text.splitlines()
        cls.prompt = render(cls.block_after("prompt: |"))
        cls.rules = split_rules(render(cls.flag_value("--allowedTools")))
        cls.denied = split_rules(render(cls.flag_value("--disallowedTools")))

    @classmethod
    def flag_value(cls, flag):
        match = re.search(flag + r' "([^"]*)"', cls.text)
        if match is None:
            raise AssertionError(f"workflow does not pass {flag}")
        return match.group(1)

    @classmethod
    def block_after(cls, header):
        """Return the indented block that follows a header line, each line stripped."""
        start = next(i for i, line in enumerate(cls.lines) if line.strip() == header)
        indent = len(cls.lines[start]) - len(cls.lines[start].lstrip())
        body = []
        for line in cls.lines[start + 1:]:
            if line.strip() and len(line) - len(line.lstrip()) <= indent:
                break
            body.append(line.strip())
        return "\n".join(body)

    def step(self, uses_prefix):
        """Return the text of the step whose `uses:` starts with uses_prefix."""
        start = next(i for i, line in enumerate(self.lines) if f"uses: {uses_prefix}" in line)
        return self.step_from(start)

    def step_named(self, name):
        """Return the text of the step whose `- name:` equals name."""
        start = next(i for i, line in enumerate(self.lines) if line.strip() == f"- name: {name}")
        return self.step_from(start)

    def step_from(self, start):
        end = next(
            (i for i in range(start + 1, len(self.lines))
             if self.lines[i].lstrip().startswith("- ")),
            len(self.lines),
        )
        return "\n".join(self.lines[start:end])

    def job_env(self):
        return self.job_mapping("env:")

    def job_permissions(self):
        return self.job_mapping("permissions:")

    def job_mapping(self, header):
        """Return the job mapping, rejecting a workflow-level copy."""
        self.assertNotIn(header, [line.rstrip() for line in self.lines], f"workflow-level {header}")
        job = self.lines.index("  review:")
        start = next(
            i for i in range(job + 1, len(self.lines))
            if self.lines[i].rstrip() == f"    {header}"
        )
        indent = len(self.lines[start]) - len(self.lines[start].lstrip())
        grants = {}
        for line in self.lines[start + 1:]:
            if len(line) - len(line.lstrip()) <= indent:
                break
            scope, _, level = line.strip().partition(":")
            grants[scope.strip()] = level.strip()
        return grants

    def test_review_uses_the_isolated_runner_for_same_repository_prs(self):
        self.assertIn("    runs-on: [self-hosted, linux, x64, kestrike-review]", self.text)
        self.assertIn("    timeout-minutes: 30", self.text)
        self.assertEqual(
            " ".join(self.block_after("if: >-").split()),
            "github.event.action != 'closed' && "
            "(github.event.action != 'edited' || "
            "(github.event.changes.base != null && "
            "github.event.pull_request.base.ref != github.event.repository.default_branch)) && "
            "github.event.pull_request.draft == false && "
            "github.event.pull_request.head.repo.full_name == github.repository",
        )
        self.assertNotIn("allowed_non_write_users:", self.text)
        self.assertNotIn("allowed_bots:", self.text)

    def test_review_uses_its_runner_pool_without_a_shared_job_lock(self):
        job = self.text.split("\njobs:\n", 1)[1]
        self.assertNotRegex(job, r"(?m)^    concurrency:")
        self.assertIn("runs-on: [self-hosted, linux, x64, kestrike-review]", job)

    def test_model_and_action_remain_pinned(self):
        self.assertIn("--model claude-opus-5-5", self.text)
        self.assertIn("--effort xhigh", self.text)
        self.assertIn(
            "uses: anthropics/claude-code-action@2dca132ff0e0c4094ce6048b422c6915a071210b",
            self.text,
        )

    def test_model_has_no_shell(self):
        """Claude Code runs its built-in read-only Bash commands (cat, git, grep, echo, ...)
        with no allow rule, and the action leaves its token in .git/config and the job
        environment. Denying the Bash tool removes the shell; every input the model needs
        is a file the workflow wrote."""
        self.assertEqual(
            self.rules,
            ["Read", "Grep", "Glob", "mcp__github_inline_comment__create_inline_comment"],
        )
        self.assertIn("Bash", self.denied)
        self.assertNotRegex(self.prompt, r"`(gh|git|cargo|rustup|rustfmt) ")

    def test_file_reads_are_fenced_to_the_checkout_and_the_review_directory(self):
        """.git/config holds the action's token; /etc, $HOME and the runner's own files
        hold more. Reads stop at the checkout plus the directory of workflow-written inputs."""
        self.assertIn("Read(./.git/**)", self.denied)
        self.assertIn("Read(//proc/**)", self.denied)
        self.assertIn(
            """--settings '{"permissions":{"blockReadsOutsideWorkingDirectories":true}}'""",
            self.text,
        )
        self.assertIn("--add-dir ${{ runner.temp }}/review", self.text)

    def test_diff_is_generated_by_the_workflow_from_the_event_commits(self):
        """`gh pr diff` follows the live PR and the API diff stops at 300 files. A trusted
        step diffs the merge base against the event head with git and fails closed."""
        step = self.step_named("Diff of the reviewed commits")
        self.assertIn("BASE_SHA: ${{ github.event.pull_request.base.sha }}", step)
        self.assertIn("HEAD_SHA: ${{ github.event.pull_request.head.sha }}", step)
        self.assertNotIn("${{", step.split("run:")[1])
        self.assertIn('compare/$BASE_SHA...$HEAD_SHA" --jq .merge_base_commit.sha', step)
        # `.git/info/attributes` outranks the checked-out .gitattributes, so `* !diff`
        # returns the diff attribute to unspecified: a PR-supplied `*.rs -diff` cannot
        # hide source lines and git's own heuristic still keeps binaries as markers
        # (`--text` would stream their bytes). An empty diff is a valid review input
        # (a push that reverts the PR), so failure is judged by exit status alone.
        self.assertRegex(step, r"printf '\* !diff\\n' > \"\$\(git rev-parse --git-path info\)/attributes\"")
        self.assertRegex(step, r'git diff "\$merge_base" "\$HEAD_SHA" > "\$RUNNER_TEMP/review/pr\.diff"')
        self.assertIn("set -euo pipefail", step)
        self.assertNotIn("--text", step)
        self.assertNotIn("test -s", step)
        self.assertIn(f"{RUNNER_TEMP}/review/pr.diff", self.prompt)

    def test_fetch_auth_is_environment_only_and_scoped_to_fetch(self):
        step = self.step_named("Diff of the reviewed commits")
        lines = step.splitlines()
        start = lines.index("        run: |") + 1
        body = []
        for line in lines[start:]:
            if line.strip() and len(line) - len(line.lstrip()) < 10:
                break
            body.append(line[10:])
        token = "workflow-regression-token"
        auth = base64.b64encode(f"x-access-token:{token}".encode()).decode()
        with tempfile.TemporaryDirectory(prefix="kestrike-review-") as directory:
            root = Path(directory)
            binaries = root / "bin"
            binaries.mkdir()
            info = root / "info"
            info.mkdir()
            gh = binaries / "gh"
            gh.write_text('#!/bin/sh\nprintf "%s\\n" "$BASE_SHA"\n')
            gh.chmod(0o755)
            git = binaries / "git"
            git.write_text(
                "#!/usr/bin/env python3\n"
                "import json, os, sys\n"
                "with open(os.environ['GIT_CALLS'], 'a') as stream:\n"
                "    stream.write(json.dumps({'argv': sys.argv[1:], 'config': "
                "{key: value for key, value in os.environ.items() "
                "if key.startswith('GIT_CONFIG_')}}) + '\\n')\n"
                "if sys.argv[1] == 'rev-parse':\n"
                "    print(os.environ['GIT_INFO'])\n"
            )
            git.chmod(0o755)
            env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_CONFIG_")}
            env.update(
                PATH=f"{binaries}{os.pathsep}{env['PATH']}", GH_TOKEN=token,
                GITHUB_REPOSITORY=REPO, GITHUB_SERVER_URL="https://github.com",
                BASE_SHA=BASE_SHA, HEAD_SHA=HEAD_SHA, RUNNER_TEMP=directory,
                GIT_CALLS=str(root / "git-calls.jsonl"), GIT_INFO=str(info),
            )
            result = subprocess.run(
                ["bash", "--noprofile", "--norc", "-eo", "pipefail", "-c", "\n".join(body)],
                cwd=root, env=env, capture_output=True, text=True, timeout=10,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            calls = [json.loads(line) for line in (root / "git-calls.jsonl").read_text().splitlines()]
            self.assertEqual(calls[0], {
                "argv": ["fetch", "--depth=1", "origin", BASE_SHA],
                "config": {"GIT_CONFIG_COUNT": "1", "GIT_CONFIG_KEY_0": "http.https://github.com/.extraheader",
                           "GIT_CONFIG_VALUE_0": f"AUTHORIZATION: basic {auth}"},
            })
            self.assertGreater(len(calls), 1)
            for call in calls:
                self.assertNotIn(token, " ".join(call["argv"]))
                self.assertNotIn(auth, " ".join(call["argv"]))
            for call in calls[1:]:
                self.assertEqual(call["config"], {})
            self.assertNotIn(token, result.stdout + result.stderr)
            self.assertNotIn(auth, result.stdout + result.stderr)

    def test_existing_comments_are_listed_by_the_workflow_with_pagination(self):
        """GitHub returns 30 comments per page; findings past the first page would be
        repeated on later runs."""
        step = self.step_named("Existing review comments")
        comments = f"repos/{REPO}/pulls/{NUMBER}/comments"
        self.assertIn(
            'gh api --paginate "repos/$GITHUB_REPOSITORY/pulls/$PR_NUMBER/comments"', step
        )
        self.assertIn(
            'gh api --paginate "repos/$GITHUB_REPOSITORY/issues/$PR_NUMBER/comments"', step
        )
        self.assertIn("PR_NUMBER: ${{ github.event.pull_request.number }}", step)
        self.assertNotIn("${{", step.split("run:")[1])
        self.assertIn(f"{RUNNER_TEMP}/review/review-comments.json", self.prompt)
        self.assertIn(f"{RUNNER_TEMP}/review/issue-comments.json", self.prompt)
        self.assertNotIn(comments, self.prompt)

    def test_rust_format_check_runs_rustfmt_alone_with_the_pinned_toolchain(self):
        """cargo-fmt runs `cargo metadata`, which executes the rustc named by a PR-supplied
        .cargo/config.toml, so the trusted step calls rustfmt itself on the changed files
        with the toolchain the workspace lane pins. The step runs before the action, with
        no secret in its environment."""
        step = self.step_named("Rust format check")
        self.assertIn('rustup run "$STABLE" rustfmt --check --edition 2024', step)
        # git quotes non-ASCII paths in --name-only output; -z and xargs -0 pass them intact.
        self.assertIn("git diff -z --name-only", step)
        self.assertIn("xargs -0", step)
        self.assertNotIn("cargo", step)
        self.assertNotIn("secrets.", step)
        lanes = re.search(r'^\s*STABLE: "([^"]+)"', RUST_LANES.read_text(), re.M)
        assert lanes is not None, "rust lanes workflow lacks a STABLE pin"
        self.assertEqual(self.job_env().get("STABLE"), f'"{lanes.group(1)}"')
        self.assertRegex(self.text, r'rustup toolchain install "\$STABLE" --profile minimal --component rustfmt')
        self.assertTrue(CRATES)
        for manifest in CRATES:
            with self.subTest(manifest=manifest.name):
                self.assertIn('edition = "2024"', manifest.read_text())
        self.assertIn(f"{RUNNER_TEMP}/review/rustfmt.txt", self.prompt)
        order = [self.lines.index(f"      - name: {name}") for name in ("Rust format check",)]
        action = next(i for i, line in enumerate(self.lines) if "uses: anthropics/claude-code-action@" in line)
        self.assertLess(order[0], action)

    def test_inline_findings_name_the_head_commit_and_deleted_lines(self):
        action = self.step("anthropics/claude-code-action@")
        self.assertRegex(action, r'classify_inline_comments: "false"')
        self.assertIn(f"commit_id {HEAD_SHA}", self.prompt)
        self.assertIn("side LEFT", self.prompt)

    def test_prompt_points_at_the_pr_copies_of_restored_configuration(self):
        """The action restores .claude/**, .mcp.json, CLAUDE.md and similar paths from the
        base branch and keeps the PR's versions under .claude-pr/."""
        self.assertIn(".claude-pr/", self.prompt)

    def test_summary_is_structured_output_posted_by_the_workflow(self):
        """The model returns the summary as data; a trusted step posts it to this PR and
        refuses a body that carries the job token."""
        schema = re.search(r"--json-schema '(\{.*\})'", self.text)
        assert schema is not None, "claude_args lacks --json-schema"
        self.assertIn('"required":["summary"]', schema.group(1).replace(" ", ""))
        self.assertIn("`summary` field", self.prompt)
        self.assertIn("id: review", self.step("anthropics/claude-code-action@"))
        post = self.step_named("Post review summary")
        self.assertIn("STRUCTURED_OUTPUT: ${{ steps.review.outputs.structured_output }}", post)
        self.assertIn("PR_NUMBER: ${{ github.event.pull_request.number }}", post)
        self.assertNotIn("${{", post.split("run:")[1])
        self.assertRegex(post, r'if grep -qF -- "\$GH_TOKEN" "\$RUNNER_TEMP/review-summary\.md"; then')
        self.assertIn("exit 1", post)
        self.assertRegex(post, r'gh pr comment "\$PR_NUMBER" --repo "\$GITHUB_REPOSITORY" --body-file ')

    def test_allowlist_contains_no_nested_quotes(self):
        """claude_args is split like a shell line; a quote inside a rule ends the list."""
        self.assertNotIn('"', ",".join(self.rules + self.denied))

    def test_draft_close_and_retarget_cancel_a_running_review(self):
        # GitHub runs the workflow for a `pull_request` event of a listed activity type,
        # less each event a key beside the list filters out: a `branches` key withholds
        # every event of a pull request whose base it does not name. The event cases
        # below read the job's `if` and the concurrency group, never the trigger, so the
        # trigger is compared whole. A name missing from the list ends the reviews or the
        # cancellations of its event, and a name added to it runs the workflow on an
        # event no case models.
        trigger = self.block_after("on:").strip()
        types = re.fullmatch(r"pull_request:\ntypes: \[(.*)\]", trigger)
        assert types is not None, trigger
        self.assertEqual(
            {name.strip() for name in types.group(1).split(",")},
            {"opened", "synchronize", "ready_for_review", "reopened", "converted_to_draft", "closed", "edited"},
        )
        self.assertIn(
            "github.event.action != 'closed' && "
            "(github.event.action != 'edited' || "
            "(github.event.changes.base != null && "
            "github.event.pull_request.base.ref != github.event.repository.default_branch)) && "
            "github.event.pull_request.draft == false",
            " ".join(self.block_after("if: >-").split()),
        )
        # A newer pending run cancels an older pending run in its group even when its own
        # job is later skipped, so an event that starts no review and must cancel none,
        # a title or body edit or a retarget to the default branch, takes another group.
        self.assertIn(
            "group: claude-code-review-${{ github.event.pull_request.number }}"
            "${{ github.event.action == 'edited' && (github.event.changes.base == null || "
            "github.event.pull_request.base.ref == github.event.repository.default_branch) "
            "&& '-noop' || '' }}",
            self.text,
        )
        self.assertIn("cancel-in-progress: true", self.text)

    def review(self, context):
        """Return whether an event starts the review job, and the concurrency group of its run."""
        group = re.search(r"(?m)^concurrency:\n  group: (.+)\n  cancel-in-progress: true$", self.text)
        assert group is not None, "workflow lacks a cancelling workflow-level concurrency group"
        condition = " ".join(self.block_after("if: >-").split())
        return truthy(evaluate(condition, context)), interpolate(group.group(1), context)

    def test_a_retarget_to_the_default_branch_starts_no_review_and_cancels_none(self):
        """When the branch below a pull request merges and is deleted, GitHub retargets the
        pull request to the merged one's base, which in a stack on the default branch is
        the default branch. The head is unchanged, so its review runs on or stands.
        GitHub compares strings without case, so a base named as the default branch but
        for case counts as it."""
        for base in (DEFAULT_BRANCH, "Main"):
            with self.subTest(base=base):
                event = pull_request_event("edited", base=base, changes=retarget_from(LOWER_BRANCH))
                self.assertEqual(self.review(event), (False, NOOP_GROUP))

    def test_a_retarget_to_another_branch_starts_a_review_and_cancels_the_one_in_flight(self):
        """Against a branch other than the default one the diff can gain commits that no
        review has read, so a review against the new base supersedes the one in flight."""
        for old, new in ((DEFAULT_BRANCH, LOWER_BRANCH), (LOWER_BRANCH, "stack/other")):
            with self.subTest(old=old, new=new):
                event = pull_request_event("edited", base=new, changes=retarget_from(old))
                self.assertEqual(self.review(event), (True, REVIEW_GROUP))

    def test_each_other_event_starts_and_cancels_a_review_as_its_kind_requires(self):
        """An event other than `edited` keeps the review group whatever its base, and an
        edit that leaves the base alone starts no review whatever its base."""
        cases = {
            "opened": (pull_request_event("opened"), True, REVIEW_GROUP),
            "reopened": (pull_request_event("reopened"), True, REVIEW_GROUP),
            "ready for review": (pull_request_event("ready_for_review"), True, REVIEW_GROUP),
            "push": (pull_request_event("synchronize"), True, REVIEW_GROUP),
            "push to a stacked pull request":
                (pull_request_event("synchronize", base=LOWER_BRANCH), True, REVIEW_GROUP),
            "push from a fork":
                (pull_request_event("synchronize", head_repo="fork/blotter"), False, REVIEW_GROUP),
            "converted to draft":
                (pull_request_event("converted_to_draft", draft=True), False, REVIEW_GROUP),
            "closed": (pull_request_event("closed"), False, REVIEW_GROUP),
            "title edit": (pull_request_event("edited", changes=TITLE_EDIT), False, NOOP_GROUP),
            "title edit of a stacked pull request":
                (pull_request_event("edited", base=LOWER_BRANCH, changes=TITLE_EDIT), False, NOOP_GROUP),
        }
        for name, (event, starts, group) in cases.items():
            with self.subTest(event=name):
                self.assertEqual(self.review(event), (starts, group))

    def test_expression_model_follows_the_rules_of_github_expressions(self):
        """The event cases hold on GitHub only where the model reads an expression as GitHub does."""
        context = {"github": {"event": {"changes": {"base": {}}, "number": 7, "draft": False}}}
        for expression, value in (
            ("github.event.changes.title == null", True),
            ("github.event.changes.title.from == null", True),
            ("github.event.changes.base != null", True),
            ("github.event.changes.base == github.event.changes.base", True),
            ("null == github.event.changes.base", False),
            ("'Main' == 'main'", True),
            ("'main' != 'stack/lower'", True),
            ("'main' == null", False),
            ("null != 'main'", True),
            ("'' == null", True),
            ("github.event.draft == false", True),
            ("github.event.draft == null", True),
            ("'it''s'", "it's"),
            ("null == null && '-noop' || ''", "-noop"),
            ("'a' == 'b' && '-noop' || ''", ""),
            ("'c' == 'c' || 'a' == 'b' && 'x'", True),
            ("('c' == 'c' || 'a' == 'b') && 'x'", "x"),
            ("'a' == 'b' && ('c' == 'c' || 'x')", False),
            ("github.event.changes.base && 'object'", "object"),
            ("github.event.changes.title && 'present' || 'absent'", "absent"),
            ("'' || 'empty'", "empty"),
        ):
            with self.subTest(expression=expression):
                self.assertEqual(evaluate(expression, context), value)
        self.assertEqual(interpolate("n-${{ github.event.number }}${{ null }}-${{ 'x' }}", context), "n-7-x")
        unread = ("!github.event.draft", "contains(github.ref, 'x')", "'a' < 'b'", "'a' ==", "'a' == &&", "('a'",
                  "('a' 'b'", "'a' 'b'", "1 == 1")
        for expression in unread:
            with self.subTest(unread=expression), self.assertRaises(AssertionError):
                evaluate(expression, context)

    def test_model_reachable_token_cannot_write_repository_contents(self):
        action = self.step("anthropics/claude-code-action@")
        self.assertRegex(action, r"github_token: \$\{\{ secrets\.GITHUB_TOKEN \}\}")
        grants = self.job_permissions()
        self.assertNotIn("id-token", grants)
        writes = {scope for scope, level in grants.items() if level == "write"}
        self.assertEqual(writes, {"pull-requests"})
        self.assertEqual(grants.get("contents"), "read")

    def test_prompt_overrides_review_policy_posting_bans(self):
        policy = " ".join(REVIEW_POLICY.read_text().split())
        for sentence in POLICY_POSTING_BANS:
            with self.subTest(sentence=sentence):
                self.assertIn(sentence, policy)
                self.assertIn(f'"{sentence}"', self.prompt)

    def test_checkout_matches_reviewed_head_commit(self):
        checkout = self.step("actions/checkout@")
        self.assertIn(f"ref: {HEAD_SHA_EXPR}", checkout)
        self.assertIn("persist-credentials: false", checkout)
        self.assertIn(f"head commit {HEAD_SHA}", self.prompt)


class ReviewGuidance(unittest.TestCase):
    """Reviewers receive the whole review policy, and its references resolve."""

    def test_review_policy_fits_the_kilo_guidance_limit(self):
        length = guidance_length(REVIEW_POLICY.read_text(encoding="utf-8"))
        self.assertLessEqual(
            length, KILO_GUIDANCE_LIMIT,
            f"REVIEW.md has {length} characters; Kilo truncates past {KILO_GUIDANCE_LIMIT}",
        )

    def test_length_counts_utf16_units(self):
        self.assertEqual(guidance_length("ab"), 2)
        self.assertEqual(guidance_length("\U0001F600"), 2)

    def test_guidance_references_resolve(self):
        for doc in GUIDANCE:
            with self.subTest(doc=doc.relative_to(ROOT).as_posix()):
                self.assertEqual(unresolved(doc), [])

    def test_reference_check_reports_each_broken_or_local_reference(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "scripts").mkdir()
            (root / "scripts/real.py").write_text("")
            (root / "docs/policies").mkdir(parents=True)
            (root / "docs/policies/rules.md").write_text("# Rules\n")
            (root / "other.md").write_text(
                "# Other\n\n## Kept `section`\n\n## Kept `section`\n\n"
                "```text\n# Fenced\n```\n\n## Café [linked](x.md) ##\n"
            )
            doc = root / "guide.md"
            doc.write_text(
                "# Guide\n\n"
                "[a](missing.md) [b](#absent) [c](other.md#gone) [d](other.md#fenced)\n"
                "[e](other.md#kept-section) [f](other.md#kept-section-1) [g](#guide)\n"
                "[h](other.md#café-linked) [i](<other.md>) [j](https://example.com/x)\n"
                '[k](titled.md "Title") [l](docs/policies/rules.md)\n\n'
                "[ref]: referenced.md\n\n"
                "Read `scripts/real.py`, `scripts/gone.py`, `scripts/real.py:3`,\n"
                "`docs/policies/rules.md` and `docs/policies/`.\n\n"
                "```text\n[z](fenced-link.md) `scripts/fenced.py`\n```\n"
            )
            self.assertEqual(unresolved(doc, root), [
                "missing.md", "#absent", "other.md#gone", "other.md#fenced",
                "titled.md", LOCAL_ONLY_MARK + "docs/policies/rules.md", "referenced.md",
                "scripts/gone.py", LOCAL_ONLY_MARK + "docs/policies/rules.md",
            ])

    def test_reference_check_reports_a_missing_chaos_path_and_a_missing_bare_root(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "scripts").mkdir()
            doc = root / "guide.md"
            doc.write_text("# Guide\n\nRead `chaos/gone.md` under `chaos/`, beside `scripts/`.\n")
            self.assertEqual(unresolved(doc, root), ["chaos/gone.md", "chaos/"])

    def test_the_guide_renders_the_claim_in_place_of_the_claim_entry(self):
        guide = (ROOT / "docs/agents/chaos.md").read_text(encoding="utf-8")
        section = guide[guide.index("## The readiness claim"):]
        block = section[section.index("```sh\n") + len("```sh\n"):]
        render = block[:block.index("\n)\n") + len("\n)\n")]
        self.assertTrue(render.startswith("(\n"), render)
        stub = "import os, sys\nprint('rendered')\nsys.exit(int(os.environ.get('FAIL', '0')))\n"
        for case in ("plain", "link", "directory", "failing"):
            with self.subTest(case=case), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                (root / "chaos/tools").mkdir(parents=True)
                (root / "chaos/tools/validate_contract.py").write_text(stub)
                claim, target, staged = root / "chaos/READINESS.md", root / "target.md", root / "staged.md"
                target.write_text("target\n")
                staged.write_text("staged\n")
                (root / "chaos/READINESS.md.new").symlink_to(staged)
                if case == "link":
                    claim.symlink_to(target)
                elif case == "directory":
                    claim.mkdir()
                else:
                    claim.write_text("old\n")
                env = dict(os.environ, FAIL="1" if case == "failing" else "0")
                done = subprocess.run(("bash", "-c", render), cwd=root, env=env, capture_output=True, text=True)
                self.assertEqual(done.returncode, 1 if case in ("directory", "failing") else 0, done.stderr)
                self.assertEqual((target.read_text(), staged.read_text()), ("target\n", "staged\n"))
                self.assertEqual(sorted(p.name for p in (root / "chaos").iterdir()),
                                 ["READINESS.md", "READINESS.md.new", "tools"])
                if case == "directory":
                    self.assertEqual(list(claim.iterdir()), [])
                else:
                    self.assertFalse(claim.is_symlink())
                    self.assertEqual(claim.read_text(), "old\n" if case == "failing" else "rendered\n")
                    if case != "failing":
                        self.assertEqual(claim.stat().st_mode & 0o777, 0o644)

    def test_reference_check_reports_a_file_where_a_reference_names_a_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "chaos").write_text("")
            (root / "scripts").mkdir()
            (root / "scripts/real.py").write_text("")
            doc = root / "guide.md"
            doc.write_text("# Guide\n\n`chaos/` `scripts/` `scripts/real.py/` [a](chaos/) [b](scripts/) [c](chaos)\n")
            self.assertEqual(unresolved(doc, root), ["chaos/", "chaos/", "scripts/real.py/"])

    def test_reference_check_closes_a_fence_only_on_a_matching_fence(self):
        # A shorter run or a run with an info string lies inside the block. Taking
        # either as the close makes the real closing fence open a new block, which
        # hides the references that follow it.
        with tempfile.TemporaryDirectory() as tmp:
            doc = Path(tmp) / "guide.md"
            doc.write_text(
                "# Guide\n\n"
                "````markdown\n```\n[a](inside-long.md)\n````\n\n"
                "[b](after-long.md)\n\n"
                "```markdown\n```text\n[c](inside-info.md)\n```\n\n"
                "[d](after-info.md)\n"
            )
            self.assertEqual(unresolved(doc, Path(tmp)), ["after-long.md", "after-info.md"])

    def test_reference_check_reports_targets_outside_the_repository(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            (root / "scripts").mkdir(parents=True)
            (root / "scripts/real.py").write_text("")
            (Path(tmp) / "host.md").write_text("# Host\n")
            (root / "docs").mkdir()
            doc = root / "docs/guide.md"
            doc.write_text("# Guide\n\n[up](../../host.md) [abs](/scripts/real.py) [gone](/scripts/gone.py)\n")
            self.assertEqual(unresolved(doc, root), [OUTSIDE_MARK + "../../host.md", "/scripts/gone.py"])

    def test_reference_check_resolves_a_root_reached_through_a_symlink(self):
        with tempfile.TemporaryDirectory() as tmp:
            real = Path(tmp) / "real"
            (real / "scripts").mkdir(parents=True)
            (real / "scripts/real.py").write_text("")
            link = Path(tmp) / "link"
            link.symlink_to(real, target_is_directory=True)
            (real / "guide.md").write_text("# Guide\n\n[a](scripts/real.py) `scripts/real.py`\n")
            self.assertEqual(unresolved(link / "guide.md", link), [])

    def test_reference_check_reads_footnotes_as_footnotes(self):
        # A footnote's text is prose; a link inside it is still checked.
        with tempfile.TemporaryDirectory() as tmp:
            doc = Path(tmp) / "guide.md"
            doc.write_text(
                "# Guide\n\nText[^1] and more[^note].\n\n"
                "[^1]: Some note\n"
                "[^note]: See [x](gone.md).\n"
                "[ref]: referenced.md\n"
            )
            self.assertEqual(unresolved(doc, Path(tmp)), ["gone.md", "referenced.md"])

    def test_reference_check_rejects_a_target_outside_the_root(self):
        # A clean clone holds only the tree under root, so a reference resolves
        # only when its target lies inside root.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            (root / "docs").mkdir(parents=True)
            (Path(tmp) / "outside.md").write_text("# Outside\n")
            doc = root / "docs/guide.md"
            doc.write_text("# Guide\n\n[a](../../outside.md) [b](../../outside.md#outside)\n")
            self.assertEqual(
                unresolved(doc, root),
                [OUTSIDE_MARK + "../../outside.md", OUTSIDE_MARK + "../../outside.md#outside"],
            )

    def test_reference_check_reads_an_angle_bracket_destination_with_spaces(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "present guide.md").write_text("# There\n")
            doc = root / "guide.md"
            doc.write_text(
                "# Guide\n\n[a](<missing guide.md>) [b](<present guide.md#there>)\n"
                '[c](<present guide.md#gone> "Title")\n\n'
                "[r]: <present guide.md#there>\n[s]: <missing guide.md>\n"
            )
            self.assertEqual(
                unresolved(doc, root), ["missing guide.md", "present guide.md#gone", "missing guide.md"]
            )

    def test_heading_anchors_disambiguate_against_every_earlier_anchor(self):
        # GitHub suffixes a repeated slug until the result is unused anywhere, so a
        # literal `Foo-1` after two `Foo` headings becomes `foo-1-1`, and a third
        # `Foo` continues its own counter to `foo-2`.
        with tempfile.TemporaryDirectory() as tmp:
            doc = Path(tmp) / "guide.md"
            doc.write_text("# Foo\n\n# Foo\n\n# Foo-1\n\n# Bar-1\n\n# Bar\n\n# Bar\n\n# Foo\n")
            self.assertEqual(
                heading_anchors(doc), {"foo", "foo-1", "foo-1-1", "bar-1", "bar", "bar-2", "foo-2"}
            )

    def test_heading_anchors_drop_a_link_destination_with_balanced_parentheses(self):
        # A destination may hold one level of balanced parentheses, so the slug keeps
        # the link text alone; an unbalanced `(` leaves the brackets literal text.
        with tempfile.TemporaryDirectory() as tmp:
            doc = Path(tmp) / "guide.md"
            doc.write_text("## [Restore](manual_(ops))\n## [Release](manual_(staging).md) now\n## [Open](x(y) end\n")
            self.assertEqual(heading_anchors(doc), {"restore", "release-now", "openxy-end"})


def guidance_length(text):
    """Return the length of text in UTF-16 code units, never fewer than code points."""
    return max(len(text), len(text.encode("utf-16-le")) // 2)


FENCE = re.compile(r"\s{0,3}(`{3,}|~{3,})(.*)")


def prose_lines(text):
    """Yield the lines of Markdown text that lie outside fenced code blocks.

    As CommonMark specifies, a block closes only on a run of its opening fence
    character at least as long as the opening run, followed by whitespace alone.
    """
    fence = None
    for line in text.splitlines():
        marker = FENCE.match(line)
        if fence is None:
            if marker:
                fence = marker.group(1)
                continue
            yield line
        elif (marker and marker.group(1)[0] == fence[0]
              and len(marker.group(1)) >= len(fence) and not marker.group(2).strip()):
            fence = None


def local_only(relative):
    return relative.startswith(LOCAL_ONLY)


DESTINATION = r"(?:<([^>]*)>|([^)\s>]+))"
LINK = re.compile(r"\]\(\s*" + DESTINATION + r"""(?:\s+(?:"[^"]*"|'[^']*'))?\s*\)""")
# A `[^label]:` line defines a footnote, whose text is prose.
REFERENCE = re.compile(r"^\s{0,3}\[(?!\^)[^\]]+\]:\s*" + DESTINATION)
CODE_PATH = re.compile(
    r"`((?:chaos|crates|docs|scripts|verification|tla|quint|\.github|\.githooks)/[^`\s*<>{}]*"
    r"|REVIEW\.md|AGENTS\.md|\.gitignore|Cargo\.toml)`"
)


def unresolved(doc, root=ROOT):
    """Return the references in doc that a clean clone of root cannot follow.

    A Markdown link resolves from doc's directory, or from root when it starts
    with `/`, and a backticked repository path from root. A reference is
    reported with OUTSIDE_MARK when its target lies outside root, plainly when
    its file or heading anchor is missing or a reference that ends in `/` names
    something other than a directory, and with LOCAL_ONLY_MARK when it
    names a file `.gitignore` keeps out of every clone, even where a local copy
    exists. A local-only directory named as a whole is allowed.
    """
    root = root.resolve()
    lines = list(prose_lines(doc.read_text(encoding="utf-8")))
    found = []
    for line in lines:
        matches = [*LINK.finditer(line), *REFERENCE.finditer(line)]
        targets = [m.group(1) or m.group(2) or "" for m in matches]
        for target in targets:
            if re.match(r"[A-Za-z][A-Za-z0-9+.-]*:|//", target):
                continue
            path, _, anchor = target.partition("#")
            path = path.partition("?")[0]
            if path.startswith("/"):
                resolved = (root / path.lstrip("/")).resolve()
            else:
                resolved = (doc.parent / path).resolve() if path else doc.resolve()
            found.append((target, resolved, anchor, path.endswith("/")))
    for line in lines:
        for match in CODE_PATH.finditer(line):
            text = re.sub(r":\d+(?::\d+)?$", "", match.group(1))
            path, _, anchor = text.partition("#")
            if not (path.endswith("/") and local_only(path)):
                found.append((text, (root / path).resolve(), anchor, path.endswith("/")))
    missing = []
    for text, path, anchor, directory in found:
        relative = os.path.relpath(path, root)
        if relative.split(os.sep)[0] == os.pardir:
            missing.append(OUTSIDE_MARK + text)
        elif local_only(relative):
            missing.append(LOCAL_ONLY_MARK + relative)
        elif not path.exists() or directory and not path.is_dir() or (
            anchor and anchor not in heading_anchors(path)
        ):
            missing.append(text)
    return missing


def heading_anchors(path):
    """Return the anchors GitHub generates for the ATX headings in a Markdown file.

    A repeated slug takes the suffix `-N`, with N raised until the result differs
    from every earlier anchor.
    """
    if path.suffix != ".md" or not path.is_file():
        return set()
    seen = {}
    for line in prose_lines(path.read_text(encoding="utf-8")):
        heading = re.match(r"\s{0,3}#{1,6}\s+(.*?)(?:\s+#+)?\s*$", line)
        if not heading:
            continue
        title = re.sub(r"!?\[([^\[\]]*)\]\([^()]*(?:\([^()]*\)[^()]*)*\)", r"\1", heading.group(1)).lower()
        slug = anchor = re.sub(r"[^\w\- ]", "", title).replace(" ", "-")
        while anchor in seen:
            seen[slug] += 1
            anchor = f"{slug}-{seen[slug]}"
        seen[anchor] = 0
    return set(seen)


if __name__ == "__main__":
    unittest.main()
