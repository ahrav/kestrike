#!/usr/bin/env python3
"""Exercise Git hooks in disposable repositories without changing this checkout."""

import ast
import importlib.util
import json
import os
import re
import shlex
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import MappingProxyType
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
MARKER = "commentlin" + "t: allow(JUDGE)"
ZERO = "0" * 40
DELETION = f"(delete) {ZERO} refs/heads/gone {'1' * 40}\n"

# The exit of a stand-in that sends no signal because the process ID recorded for it is not its parent's.
REFUSED = 97
# What a case says of a stand-in that left its refusal.
NO_SIGNAL = "the Git stand-in's parent is not the checks program the hook started"


def signal_recorded(record, name="TERM"):
    """Shell text for a stand-in the checks program starts: it sends the signal `name` to the process ID in the file
    `record`, and only where the kernel names that ID as the stand-in's parent at that moment. A stand-in whose
    program has ended has another parent, the process that adopted it, and that process gets no signal: the text
    writes both IDs to `record`.refused and ends the stand-in with REFUSED, so the case that expected the signal
    fails."""
    record = shlex.quote(str(record))
    return (f'recorded=$(cat {record}); parent=$(sed "s/.*) //" /proc/$$/stat | cut -d" " -f2); '
            f'if [ "$recorded" = "$parent" ]; then kill -{name} "$recorded"; '
            f'else echo "recorded $recorded, parent $parent" > {record}.refused; exit {REFUSED}; fi')


# Each stub records its run in $STUB_LOG and exits with the status its
# STUB_<NAME> variable names, so a test can fail one check and see which ran.
STUB = """import os, sys
name = os.path.basename(sys.argv[0])
with open(os.environ["STUB_LOG"], "a") as log:
    log.write(" ".join([name, *sys.argv[1:]]) + "\\n")
sys.exit(int(os.environ.get("STUB_" + name.replace("-", "_").replace(".py", "").upper(), "0")))
"""


def hook_module():
    """Load scripts/pre-push-checks.py as a module once, writing no bytecode beside it."""
    if "pre_push_checks" not in sys.modules:
        spec = importlib.util.spec_from_file_location("pre_push_checks", ROOT / "scripts/pre-push-checks.py")
        if spec is None or spec.loader is None:
            raise ImportError("scripts/pre-push-checks.py cannot be loaded")
        module = importlib.util.module_from_spec(spec)
        writes, sys.dont_write_bytecode = sys.dont_write_bytecode, True
        try:
            spec.loader.exec_module(module)
        finally:
            sys.dont_write_bytecode = writes
        sys.modules["pre_push_checks"] = module
    return sys.modules["pre_push_checks"]


ARTIFACT_MAP = "verification/artifact-maps.json"
# The keys the map's reader takes under each of its three lists. It refuses a map with any other, a map with no
# list `maps` and a tool with no list `judges`.
ARTIFACT_MAP_KEYS = {"maps": {"kind", "files", "holds", "rust_imports"}, "records": {"kind", "files", "holds"},
                     "tools": {"kind", "files", "holds", "judges"}}
# The barrier scan and the tag comparison read the machine code of a linked test executable, where the map's
# artifacts are proofs, models, harnesses and the lists of what their checkers must reach. Their scripts stand
# under `tools` as judges of catalog records, and their declarations stay records.
SCAN_DECLARATIONS = ("verification/barriers/expected.json", "verification/tag-compare/expected.json")
# A tool that starts each judging command of another tool, or loads it and calls the function that decides its
# verdict, can change every verdict of that tool, so its `judges` holds each kind of the tool it starts. Each row
# names a tool of the map by its kind and the tools it starts so:
# - the workflow starts every lane of `scripts/rust-lane.sh`, the admission, credit, gate and aggregation of
#   `scripts/verify-receipts.py`, `weaken-orderings.py check` and `judge-verus.py reconcile`;
# - the lane driver runs each checker's judge, the TLC and Quint runners, the selection judge's listing and run,
#   the recipe that provisions the GenMC checker, and the scans, the envelope, the memory bound and the guest
#   binder of the `judge` entry;
# - `verify-receipts.py` loads each checker's judge and runs its judgment (`judge_call`), runs the selection
#   judge's verdict on a lane's listings and the census judgment of `classify-atomics.py`;
# - `judge-tlc.py` loads `tla/check.py` and judges a run with its `parsed`, `outcomes`, `uncovered`,
#   `state_counts` and `takes_step`, and `judge-quint.py` loads `quint/check.py` and calls its `judge` on each case;
# - the suite script and the lane driver run the workspace suite, which holds every replay test of the committed
#   model traces;
# - the push hook starts `judge-verus.py reconcile` and `model-links.py check`;
# - `weaken-orderings.py` judges each GenMC case with `judge_case` of `judge-genmc.py`.
# Three uses have no row, since the started tool's other kinds would be untrue of the starter. One command of another
# tool: the push hook starts `verify-receipts.py admit` and the suite script `select-tests.py run --cfg ordinary`, and
# each holds the kinds that command decides. A runner neither reads its checker's `expected.json` nor starts the judge
# that compares the two, so it holds no case list. A load for a function that reads and decides nothing of the loaded
# tool's artifacts: the hashing, lexing, revision and output helpers that `judge-genmc.py`, `judge-verus.py`,
# `scan-barriers.py`, `classify-atomics.py` and `verify-receipts.py` take from `judge-rc11.py`; `write_receipt` of
# `hit-gate.py` in `judge-rc11.py`, `judge-tlc.py` and `judge-quint.py`; `install_digest` of `judge-verus.py` in
# `judge-tlc.py`, `judge-quint.py` and `judge-kani.py`; the source readers of `judge-verus.py` and the configuration
# check of `judge-genmc.py` in `judge-kani.py`; `compiled_sources` of `judge-kani.py` in `judge-quint.py`; the
# definition reader and the case list of `tla/check.py` and `code_text` of `judge-verus.py` in `model-links.py`; the
# code scanner of `classify-atomics.py` and `read_source` of `judge-genmc.py` in `weaken-orderings.py`; and
# `control_text` of `verify-receipts.py` in `classify-atomics.py`. A load between two files of one entry needs no row.
ARTIFACT_MAP_STARTS = {
    "CI workflow": ("lane driver", "judge", "ordering catalog check", "Verus judge"),
    "lane driver": ("judge", "Verus judge", "Kani judge", "TLC judge", "Quint judge", "RC11 judge", "GenMC judge",
                    "TLC runner", "Quint runner", "test selection judge", "GenMC checker recipe",
                    "model trace replay"),
    "judge": ("Verus judge", "Kani judge", "TLC judge", "Quint judge", "RC11 judge", "GenMC judge",
              "test selection judge", "atomics census check"),
    "TLC judge": ("TLC runner",),
    "Quint judge": ("Quint runner",),
    "selection suite driver": ("model trace replay",),
    "push check driver": ("Verus judge", "model links check"),
    "ordering catalog check": ("GenMC judge",),
}


def artifact_map_faults(root, starts=MappingProxyType(ARTIFACT_MAP_STARTS)):
    """Return one line for each fault of the artifact map under root; an empty list passes.

    The map's reader is a program outside the repository. It reads a pattern of `files` as a git `glob`
    pathspec and `holds` as a POSIX extended regular expression that one line of the file fits, and hands both to
    `git grep`; so does this check, over the tracked files of root. A fault is a key the reader refuses, a kind
    under a tool's `judges` that no entry of `maps` or `records` holds, a pattern that matches no file, a judge
    script (`scripts/judge-*.py`) that no entry of `tools` matches, a checker's declaration
    (`verification/*/expected.json`) that no entry of `maps` matches, and a declaration of `SCAN_DECLARATIONS`
    that an entry of `maps` takes or that no entry of `records` matches. The reader classes a file that two lists
    match under the first of `tools`, `maps`, `records`, so a file that an entry of `tools` and an entry of `maps`
    both match is a fault too, and so is a scan's declaration that an entry of `tools` matches: the file would
    stand as a tool and as no artifact or record. `starts` maps a tool's kind to the kinds
    of the tools it starts: a kind of `starts` that no entry of `tools` has is a fault, and so is a kind that a
    started tool judges and its starter does not. The check does not compute which files an artifact names, nor
    which tools a tool starts.
    """
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}

    def listed(*args):
        done = subprocess.run(("git", "-C", str(root), *args), capture_output=True, env=env)
        if done.returncode not in (0, 1):
            raise RuntimeError(f"git {args[0]}: {done.stderr.decode(errors='replace').strip()}")
        return {path for path in done.stdout.decode().split("\0") if path}

    try:
        text = json.loads((Path(root) / ARTIFACT_MAP).read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        return [f"{ARTIFACT_MAP}: {error}"]
    if not (isinstance(text, dict) and "maps" in text and set(text) <= set(ARTIFACT_MAP_KEYS)
            and all(isinstance(entries, list) for entries in text.values())):
        return [f"{ARTIFACT_MAP}: one object with a list `maps` and no key but the lists `records` and `tools` "
                "beside it is required"]
    kinds = {entry.get("kind") for key in ("maps", "records") for entry in text.get(key, [])
             if isinstance(entry, dict)}
    found, files, judged = [], {key: set() for key in ARTIFACT_MAP_KEYS}, {}
    for key, entries in text.items():
        for entry in entries:
            label = f"{key} entry {json.dumps(entry.get('kind') if isinstance(entry, dict) else entry)}"
            if not (isinstance(entry, dict) and set(entry) <= ARTIFACT_MAP_KEYS[key]
                    and isinstance(entry.get("kind"), str) and isinstance(entry.get("holds", ""), str)
                    and isinstance(entry.get("rust_imports", False), bool)
                    and isinstance(entry.get("judges", [] if key != "tools" else None), list)
                    and isinstance(entry.get("files"), list) and entry["files"]
                    and all(isinstance(pattern, str) for pattern in entry["files"])):
                found.append(f"{label}: a `kind`, a list `files`, for a tool a list `judges`, and no key outside "
                             f"{sorted(ARTIFACT_MAP_KEYS[key])} are required")
                continue
            found += [f"{label}: judges {json.dumps(kind)}, a kind that neither `maps` nor `records` holds"
                      for kind in entry.get("judges", []) if kind not in kinds]
            if key == "tools":
                judged.setdefault(entry["kind"], set()).update(entry["judges"])
            for pattern in entry["files"]:
                hits = listed("grep", "-z", "-l", "-E", "-e", entry.get("holds", ""), "--", f":(glob){pattern}")
                if not hits:
                    found.append(f"{label}: the pattern {json.dumps(pattern)} matches no tracked file"
                                 + (" with a line that fits `holds`" if entry.get("holds") else ""))
                files[key] |= hits
    found += [f"the tools' table: no entry of `tools` has the kind {json.dumps(kind)}"
              for kind in sorted({tool for tool in starts} | {kind for started in starts.values() for kind in started})
              if kind not in judged]
    for tool, started in starts.items():
        for kind in started:
            short = sorted(judged.get(kind, set()) - judged.get(tool, set())) if tool in judged else []
            if short:
                found.append(f'tools entry {json.dumps(tool)}: it starts {json.dumps(kind)} and judges none of '
                             f'{", ".join(json.dumps(one) for one in short)}')
    found += [f"{path}: entries of `tools` and `maps` both match it, and the reader classes a file under the first "
              "of `tools`, `maps`, `records`" for path in sorted(files["tools"] & files["maps"])]
    for key, pattern in (("tools", "scripts/judge-*.py"), ("maps", "verification/*/expected.json")):
        for path in sorted(listed("ls-files", "-z", "--", f":(glob){pattern}")):
            if path not in SCAN_DECLARATIONS:
                if path not in files[key]:
                    found.append(f"{path}: no entry of `{key}` matches it")
            elif taken := [one for one in ("tools", "maps") if path in files[one]]:
                found.append(f"{path}: an entry of `{taken[0]}` matches it, and SCAN_DECLARATIONS names it a record")
            elif path not in files["records"]:
                found.append(f"{path}: no entry of `records` matches it, and SCAN_DECLARATIONS names it a record")
    return found


def index_and_worktree(repo, env):
    """Return HEAD, every index entry and its flags, the staged and unstaged diffs, the status with its branch
    headers, the stash list, and the mode and content of every worktree file of `repo`."""
    def git(*args):
        return subprocess.run(("git", *args), cwd=repo, env=env, capture_output=True, check=True).stdout

    state = {name: git(*args) for name, args in (
        ("HEAD", ("rev-parse", "HEAD")),
        ("index", ("ls-files", "--stage", "-z")),
        ("flags", ("ls-files", "-v", "-z")),
        ("staged", ("diff", "--cached", "--binary")),
        ("unstaged", ("diff", "--binary")),
        ("status", ("status", "--porcelain=v2", "-z", "--branch", "--untracked-files=all")),
        ("stashes", ("stash", "list")),
    )}
    for folder, folders, files in os.walk(repo):
        if Path(folder) == repo:
            folders.remove(".git")
        for path in (Path(folder, name) for name in folders + files):
            mode = path.lstat().st_mode
            link, file = stat.S_ISLNK(mode), stat.S_ISREG(mode)
            content = os.readlink(bytes(path)) if link else path.read_bytes() if file else b""
            state[f"./{path.relative_to(repo)}"] = oct(mode).encode() + b" " + content
    return state


def changed(before, after):
    """Return the names of the parts that differ between two results of `index_and_worktree`."""
    return [part for part in {**before, **after} if before.get(part) != after.get(part)]


def split_hunks(repo, env, staged, unstaged):
    """Write and stage `staged`, then write `unstaged` over it, each a map of path to content. Write the
    untracked file `untracked.txt` and flag the tracked `flagged.txt` assume-unchanged and skip-worktree."""
    def git(*args):
        subprocess.run(("git", *args), cwd=repo, env=env, capture_output=True, check=True)

    for path, content in staged.items():
        (repo / path).write_text(content)
        git("add", "--", path)
    for path, content in unstaged.items():
        (repo / path).write_text(content)
    (repo / "untracked.txt").write_text("untracked\n")
    for flag in ("--assume-unchanged", "--skip-worktree"):
        git("update-index", flag, "--", "flagged.txt")


# RECORDS and CASES are long enough that an edit at the start and one at the end form separate diff hunks.
RECORDS = "[\n" + "".join(f'  {{"id": "r{i}"}},\n' for i in range(12)) + '  {"id": "last"}\n]\n'
CASES = "".join(f"def test_{i}():\n    pass\n\n\n" for i in range(8))


def hunks(staged_line):
    """Return the staged and the worktree contents of RECORDS and CASES; `staged_line` opens the staged hunk
    of CASES."""
    records = RECORDS.replace('[\n', '[\n  {"id": "staged"},\n', 1)
    cases = f"{staged_line}\n{CASES}"
    staged = {"obligations.json": records, "test_cases.py": cases}
    unstaged = {"obligations.json": records.replace('{"id": "last"}', '{"id": "unstaged"}'),
                "test_cases.py": cases + "def test_unstaged():\n    pass\n"}
    return staged, unstaged

class AgentHooks(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-hooks-")
        self.addCleanup(self.temp.cleanup)
        self.repo = Path(self.temp.name)
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        self.env.update(
            GIT_CONFIG_NOSYSTEM="1",
            GIT_CONFIG_GLOBAL=str(self.repo / "global-config"),
        )
        self.run_command("git", "init", "-q", check=True)

    def run_command(self, *args, check=False, input=""):
        return subprocess.run(
            args, cwd=self.repo, env=self.env, text=True,
            input=input, capture_output=True, check=check,
        )

    def stage(self, name, content):
        (self.repo / name).write_text(content)
        self.run_command("git", "add", "--", name, check=True)

    def scan(self, *args):
        return self.run_command("bash", str(ROOT / "scripts/forbid-comment-markers.sh"), *args)

    def test_clean_staged_file_passes(self):
        self.stage("a.rs", "let value = 1;\n")
        self.assertEqual(self.scan("--staged").returncode, 0)

    def test_marker_reports_file_and_line(self):
        self.stage("clean.rs", "let a = 1;\nlet b = 2;\n")
        self.stage("file with spaces.rs", f"let value = 1;\n// {MARKER.upper()}\n")
        result = self.scan("--staged")
        self.assertEqual(result.returncode, 1)
        self.assertIn("file with spaces.rs:2:", result.stderr)
        self.assertNotIn("clean.rs:", result.stderr)

    def test_leading_plus_does_not_hide_marker(self):
        self.stage("a.rs", f"let value = 1;\n+value; // {MARKER}\n")
        self.assertEqual(self.scan("--staged").returncode, 1)

    def test_unstaged_cleanup_does_not_hide_staged_marker(self):
        self.stage("a.rs", f"// {MARKER}\n")
        (self.repo / "a.rs").write_text("// A plain comment.\n")
        self.assertEqual(self.scan("--staged").returncode, 1)
        self.assertEqual(self.scan().returncode, 0)

    def test_full_scan_rejects_marker(self):
        self.stage("a.rs", f"// {MARKER}\n")
        self.assertEqual(self.scan().returncode, 1)

    def test_binary_attributes_do_not_hide_markers(self):
        for attribute in ("binary", "-diff"):
            self.stage(".gitattributes", f"*.rs {attribute}\n")
            self.stage("a.rs", f"// {MARKER}\n")
            for args in ((), ("--staged",)):
                with self.subTest(attribute=attribute, args=args):
                    self.assertEqual(self.scan(*args).returncode, 1)

    def test_retired_local_artifacts_remain_ignored(self):
        (self.repo / ".gitignore").write_text((ROOT / ".gitignore").read_text())
        for name in (".bv/cache.json", ".perles/config.yaml"):
            with self.subTest(path=name):
                path = self.repo / name
                path.parent.mkdir(exist_ok=True)
                path.write_text("local configuration\n")
                result = self.run_command("git", "check-ignore", "--quiet", "--", name)
                self.assertEqual(result.returncode, 0)

    def test_full_scan_includes_parent_directories(self):
        self.stage("a.rs", f"// {MARKER}\n")
        nested = self.repo / "nested"
        nested.mkdir()
        result = subprocess.run(
            ["bash", str(ROOT / "scripts/forbid-comment-markers.sh")],
            cwd=nested, env=self.env, text=True, capture_output=True,
        )
        self.assertEqual(result.returncode, 1)

    def test_staged_scan_ignores_textconv(self):
        self.stage(".gitattributes", "*.rs diff=hidden\n")
        self.stage("a.rs", f"// {MARKER}\n")
        self.run_command("git", "config", "diff.hidden.textconv", "true", check=True)
        self.assertEqual(self.scan("--staged").returncode, 1)

    def test_staged_scan_ignores_external_diff(self):
        self.stage("a.rs", f"// {MARKER}\n")
        self.env["GIT_EXTERNAL_DIFF"] = "true"
        self.assertEqual(self.scan("--staged").returncode, 1)

    def test_git_failure_does_not_pass(self):
        self.env["GIT_DIR"] = str(self.repo / "missing")
        self.assertNotEqual(self.scan("--staged").returncode, 0)
        self.assertEqual(self.scan().returncode, 2)

    def test_pre_commit_runs_repository_check(self):
        scripts = self.repo / "scripts"
        scripts.mkdir()
        (scripts / "forbid-comment-markers.sh").symlink_to(ROOT / "scripts/forbid-comment-markers.sh")
        self.stage("a.rs", f"// {MARKER}\n")
        result = self.run_command("bash", str(ROOT / ".githooks/pre-commit"))
        self.assertEqual(result.returncode, 1)

    def test_a_refused_commit_leaves_the_index_and_the_worktree_as_they_were(self):
        scripts = self.repo / "scripts"
        scripts.mkdir()
        (scripts / "forbid-comment-markers.sh").symlink_to(ROOT / "scripts/forbid-comment-markers.sh")
        self.env.update(GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.com",
                        GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.com")
        self.stage("obligations.json", RECORDS)
        self.stage("test_cases.py", CASES)
        self.stage("flagged.txt", "flagged\n")
        self.run_command("git", "commit", "-q", "-m", "base", check=True)
        self.run_command("git", "config", "core.hooksPath", str(ROOT / ".githooks"), check=True)
        failing = self.repo / "failing-tools"
        failing.mkdir()
        (failing / "awk").write_text("#!/bin/sh\nexit 3\n")
        (failing / "awk").chmod(0o755)
        refusals = (
            ("marker", f"# {MARKER}", {}, "forbidden comment marker in staged changes"),
            ("tool failure", "# A staged case.", {"PATH": f"{failing}:{self.env['PATH']}"},
             "forbid-comment-markers: awk failed with exit 3"),
        )
        commits = (
            ("git", "commit", "-q", "-m", "m"),
            ("git", "commit", "-q", "-a", "-m", "m"),
            ("git", "commit", "-q", "-m", "m", "--only", "--", "test_cases.py"),
            ("git", "commit", "-q", "-m", "m", "--include", "--", "obligations.json"),
            ("git", "commit", "-q", "--amend", "-m", "m"),
        )
        for refusal, staged_line, env, reason in refusals:
            for argv in commits:
                with self.subTest(refusal=refusal, command=" ".join(argv[2:])):
                    self.run_command("git", "reset", "-q", "--hard", check=True)
                    split_hunks(self.repo, self.env, *hunks(staged_line))
                    before = index_and_worktree(self.repo, self.env)
                    self.assertTrue(before["staged"] and before["unstaged"])
                    self.assertIn(b"s flagged.txt\0", before["flags"])
                    result = subprocess.run(argv, cwd=self.repo, env=dict(self.env, **env), text=True,
                                            capture_output=True)
                    self.assertEqual(result.returncode, 1, result.stderr)
                    self.assertIn(reason, result.stderr)
                    after = index_and_worktree(self.repo, self.env)
                    self.assertEqual(changed(before, after), [])

    def test_pre_push_preserves_global_guard_arguments_input_and_failure(self):
        hooks = self.repo / "shared hooks"
        hooks.mkdir()
        guard = hooks / "pre-push"
        guard.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\ncat\nexit 37\n')
        guard.chmod(0o755)
        for mode in ("direct", "include", "includeIf"):
            with self.subTest(mode=mode):
                config = self.repo / "global-config"
                config.write_text("")
                if mode == "direct":
                    self.run_command("git", "config", "--global", "core.hooksPath", str(hooks), check=True)
                else:
                    included = self.repo / "included-config"
                    self.run_command("git", "config", "--file", str(included), "core.hooksPath", str(hooks), check=True)
                    # Git compares a `gitdir` pattern with the resolved path of the Git directory. It tries the path
                    # under $PWD too, but the hook's $PWD never names this repository through a link, so the pattern
                    # names the repository by its resolved path.
                    pattern = f"gitdir:{os.path.realpath(self.repo)}/"
                    key = "include.path" if mode == "include" else f"includeIf.{pattern}.path"
                    self.run_command("git", "config", "--global", key, str(included), check=True)
                result = self.run_command(
                    "bash", str(ROOT / ".githooks/pre-push"), "origin", "remote-url",
                    input=DELETION,
                )
                self.assertEqual(result.returncode, 37)
                self.assertEqual(result.stdout, "origin\nremote-url\n" + DELETION)

    def test_pre_push_without_global_hook_path_passes(self):
        result = self.run_command("bash", str(ROOT / ".githooks/pre-push"))
        self.assertEqual(result.returncode, 0)

    def test_pre_push_honors_explicitly_disabled_global_hooks(self):
        for value in ("/dev/null", ""):
            with self.subTest(hooks_path=value):
                self.run_command("git", "config", "--global", "core.hooksPath", value, check=True)
                result = self.run_command("bash", str(ROOT / ".githooks/pre-push"))
                self.assertEqual(result.returncode, 0)

    def test_pre_push_missing_configured_guard_fails(self):
        self.run_command("git", "config", "--global", "core.hooksPath", str(self.repo / "missing"), check=True)
        result = self.run_command("bash", str(ROOT / ".githooks/pre-push"))
        self.assertNotEqual(result.returncode, 0)

    def test_pre_push_self_delegation_fails(self):
        self.run_command("git", "config", "--global", "core.hooksPath", str(ROOT / ".githooks"), check=True)
        result = self.run_command("bash", str(ROOT / ".githooks/pre-push"))
        self.assertEqual(result.returncode, 2)


class PrePushChecks(unittest.TestCase):
    """The pre-push hook runs the checks the pushed commits need, on their content."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-pre-push-")
        self.addCleanup(self.temp.cleanup)
        self.repo = Path(self.temp.name) / "repo"
        self.repo.mkdir()
        self.log = Path(self.temp.name) / "stub.log"
        self.env = {k: v for k, v in os.environ.items() if not k.startswith(("GIT_", "GITHUB_"))}
        self.env.update(
            GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=str(Path(self.temp.name) / "global"),
            GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.com",
            GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.com",
            STUB_LOG=str(self.log),
        )
        self.git("init", "-q", "-b", "main")
        files = {f"scripts/{name}": STUB for name in
                 ("test-select-tests.py", "verify-receipts.py", "judge-verus.py")}
        files["verification/verus/inventory.json"] = '{"sources": {"crates/v.rs": "d"}}'
        files["crates/v.rs"] = "v\n"
        files["crates/plain.rs"] = "p\n"
        files["scripts/test-inventory.json"] = "{}"
        self.base = self.commit(files)
        self.git("update-ref", "refs/remotes/origin/main", self.base)

    def git(self, *args):
        return subprocess.run(("git", *args), cwd=self.repo, env=self.env, text=True,
                              capture_output=True, check=True).stdout.strip()

    def commit(self, files, message="change"):
        for name, content in files.items():
            path = self.repo / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content)
            self.git("add", "--", name)
        self.git("commit", "-q", "-m", message)
        return self.git("rev-parse", "HEAD")

    def push(self, local, remote=ZERO, *more, cwd=None, **status):
        env = dict(self.env, **{f"STUB_{k.upper()}": str(v) for k, v in status.items()})
        lines = [(local, remote), *zip(more[::2], more[1::2])]
        return subprocess.run(
            ("bash", str(ROOT / ".githooks/pre-push"), "origin", "url"), cwd=cwd or self.repo, env=env,
            text=True, capture_output=True,
            input="".join(f"refs/heads/x {a} refs/heads/x {b}\n" for a, b in lines),
        )

    def ran(self):
        return self.log.read_text().splitlines() if self.log.exists() else []

    def test_an_inventory_change_runs_selection_checks_and_a_failure_blocks(self):
        head = self.commit({"scripts/test-inventory.json": '{"rows": []}'})
        result = self.push(head, self.base, test_select_tests=3)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])
        self.assertIn("failed: python3 scripts/test-select-tests.py", result.stderr)

    def test_an_intake_row_change_runs_selection_checks(self):
        for path in ("verification/intake/dsw-4.json", "verification/intake/exclusions/old/notes.md",
                     "verification/intake/old\nrow.md"):
            with self.subTest(path=path):
                self.log.unlink(missing_ok=True)
                self.git("checkout", "-q", "--detach", self.base)
                head = self.commit({path: "{}\n"})
                self.assertEqual(self.push(head, self.base).returncode, 0)
                self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])
        self.log.unlink(missing_ok=True)
        self.git("checkout", "-q", "--detach", self.base)
        head = self.commit({"verification/intake-old/dsw-4.json": "{}\n"})
        self.assertEqual(self.push(head, self.base).returncode, 0)
        self.assertEqual(self.ran(), [])

    def test_a_verus_source_change_runs_reconciliation(self):
        head = self.commit({"crates/v.rs": "edited\n"})
        self.assertEqual(self.push(head, self.base).returncode, 0)
        self.assertEqual(self.ran(), ["judge-verus.py reconcile"])

    def test_an_unrelated_change_runs_no_check(self):
        head = self.commit({"crates/plain.rs": "edited\n"})
        self.assertEqual(self.push(head, self.base).returncode, 0)
        self.assertEqual(self.ran(), [])

    def test_a_new_branch_compares_against_origin_main(self):
        head = self.commit({"crates/v.rs": "edited\n"})
        self.assertEqual(self.push(head).returncode, 0)
        self.assertEqual(self.ran(), ["judge-verus.py reconcile"])

    def test_a_new_branch_without_origin_main_runs_every_check(self):
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        head = self.commit({"crates/plain.rs": "edited\n"})
        self.assertEqual(self.push(head).returncode, 0)
        self.assertEqual(self.ran(), [
            "test-select-tests.py", "verify-receipts.py admit", "judge-verus.py reconcile",
        ])

    def test_a_refused_push_leaves_the_index_and_the_worktree_as_they_were(self):
        base = self.commit({"obligations.json": RECORDS, "test_cases.py": CASES, "flagged.txt": "flagged\n"})
        self.git("update-ref", "refs/remotes/origin/main", base)
        head = self.commit({"scripts/test-inventory.json": '{"rows": []}'})
        remote = Path(self.temp.name) / "remote.git"
        self.git("init", "-q", "--bare", str(remote))
        self.git("remote", "add", "origin", str(remote))
        self.git("config", "core.hooksPath", str(ROOT / ".githooks"))
        guard = Path(self.temp.name) / "user hooks"
        guard.mkdir()
        (guard / "pre-push").write_text("#!/bin/sh\ncat > /dev/null\necho user guard refused >&2\nexit 37\n")
        (guard / "pre-push").chmod(0o755)
        global_config = Path(self.env["GIT_CONFIG_GLOBAL"])
        # The shell words the missing hook with the C library's text for the error, which follows the locale of the
        # process, so that row pins the C locale. The project words the other three reasons.
        refusals = (
            ("a check fails", "", {"STUB_TEST_SELECT_TESTS": "3"}, "failed: python3 scripts/test-select-tests.py"),
            ("the user-wide hook refuses", str(guard), {}, "user guard refused"),
            ("the user-wide hook path is this one", str(ROOT / ".githooks"), {},
             "global hook path points back to this hook"),
            ("the user-wide hook is missing", str(Path(self.temp.name) / "missing"), {"LC_ALL": "C"},
             "missing/pre-push: No such file or directory"),
        )
        for refusal, hooks_path, env, reason in refusals:
            with self.subTest(refusal=refusal):
                global_config.write_text(f'[core]\n\thooksPath = "{hooks_path}"\n' if hooks_path else "")
                self.git("reset", "-q", "--hard", head)
                split_hunks(self.repo, self.env, *hunks("# A staged case."))
                before = index_and_worktree(self.repo, self.env)
                self.assertTrue(before["staged"] and before["unstaged"])
                self.assertIn(b"s flagged.txt\0", before["flags"])
                result = subprocess.run(("git", "push", "-q", "origin", "HEAD:refs/heads/x"), cwd=self.repo,
                                        env=dict(self.env, **env), text=True, capture_output=True)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn(reason, result.stderr)
                after = index_and_worktree(self.repo, self.env)
                self.assertEqual(changed(before, after), [])
        self.assertEqual(subprocess.run(("git", "--git-dir", str(remote), "for-each-ref"), env=self.env, text=True,
                                        capture_output=True, check=True).stdout, "")

    def test_the_snapshot_names_the_branch_of_head(self):
        # Neither switch moves HEAD to another commit or touches the index or a file, so the branch headers of the
        # status are the one part that differs.
        before = index_and_worktree(self.repo, self.env)
        for switch in (("checkout", "-q", "--detach"), ("checkout", "-q", "-B", "other")):
            with self.subTest(switch=switch[-1]):
                self.git(*switch)
                self.assertEqual(changed(before, index_and_worktree(self.repo, self.env)), ["status"])

    def links(self):
        """Commit a model links registry that enrolls `tla/M.tla` and cites `crates/cited.rs`, with the check and
        its self-test as stubs, and return the commit."""
        registry = {"models": [{"path": "tla/M.tla", "kinds": ["action"]}],
                    "rows": [{"model": "tla/M.tla", "kind": "action", "name": "A", "note": "n",
                              "anchors": [{"path": "crates/cited.rs", "quote": "fn a("}]},
                             {"model": "tla/M.tla", "kind": "action", "name": "B", "note": "n",
                              "abstraction": "no code site"}]}
        return self.commit({
            "verification/models/links.json": json.dumps(registry), "tla/M.tla": "m\n",
            "tla/Other.tla": "o\n", "crates/cited.rs": "fn a() {}\n",
            "scripts/model-links.py": STUB, "scripts/test-model-links.py": STUB,
        })

    def test_a_cited_file_change_runs_the_links_check_and_a_failure_blocks(self):
        base = self.links()
        head = self.commit({"crates/cited.rs": "fn a() { 1; }\n"})
        result = self.push(head, base, model_links=2)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(self.ran(), ["model-links.py check"])
        self.assertIn("failed: python3 scripts/model-links.py check", result.stderr)

    def test_each_links_input_runs_its_checks(self):
        selection = ["test-select-tests.py", "verify-receipts.py admit"]
        check, both = ["model-links.py check"], ["model-links.py check", "test-model-links.py"]
        base = self.links()
        for path, expected in (
            ("verification/models/links.json", check),
            ("tla/M.tla", check),
            ("tla/Other.tla", []),
            ("crates/plain.rs", []),
            ("scripts/model-links.py", both),
            ("scripts/test-model-links.py", both),
            ("tla/check.py", [*selection, *both]),
            ("scripts/judge-verus.py", [*selection, *both]),
            ("scripts/judge-rc11.py", [*selection, *both]),
        ):
            with self.subTest(path=path):
                self.log.unlink(missing_ok=True)
                self.git("checkout", "-q", "--detach", base)
                text = (self.repo / path).read_text() if (self.repo / path).exists() else ""
                head = self.commit({path: text + "\n"})
                self.assertEqual(self.push(head, base).returncode, 0)
                self.assertEqual(self.ran(), expected)

    def test_an_unreadable_links_registry_runs_the_links_check(self):
        base = self.links()
        for content in ("not json", "[]", '{"models": [{}], "rows": []}'):
            with self.subTest(content=content):
                self.log.unlink(missing_ok=True)
                self.git("checkout", "-q", "--detach", base)
                self.commit({"verification/models/links.json": content})
                head = self.commit({"crates/plain.rs": "edited\n"})
                self.assertEqual(self.push(head, self.git("rev-parse", "HEAD~1")).returncode, 0)
                self.assertEqual(self.ran(), ["model-links.py check"])

    def test_a_script_change_under_an_unreadable_links_registry_runs_the_self_test(self):
        self.links()
        base = self.commit({"verification/models/links.json": "not json"})
        head = self.commit({"scripts/model-links.py": STUB + "\n"})
        self.assertEqual(self.push(head, base).returncode, 0)
        self.assertEqual(self.ran(), ["model-links.py check", "test-model-links.py"])

    def test_a_push_that_removes_the_links_registry_runs_the_links_check_of_a_tip_that_keeps_it(self):
        registry, check = "verification/models/links.json", ["model-links.py check"]
        base = self.links()
        for label, removal, expected in (
            ("deleted", ("rm", "-q", "--", registry), check),
            ("renamed", ("mv", registry, "verification/models/old.json"), check),
            ("deleted with the check", ("rm", "-q", "--", registry, "scripts/model-links.py",
                                        "scripts/test-model-links.py"), []),
        ):
            with self.subTest(registry=label):
                self.log.unlink(missing_ok=True)
                self.git("checkout", "-q", "--detach", base)
                self.git(*removal)
                self.git("commit", "-q", "-m", "remove")
                self.assertEqual(self.push(self.git("rev-parse", "HEAD"), base).returncode, 0)
                self.assertEqual(self.ran(), expected)

    def test_a_new_branch_without_origin_main_runs_the_links_checks_of_a_tip_with_a_registry(self):
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        self.assertEqual(self.push(self.links()).returncode, 0)
        self.assertEqual(self.ran(), [
            "test-select-tests.py", "verify-receipts.py admit", "judge-verus.py reconcile",
            "model-links.py check", "test-model-links.py",
        ])

    def test_a_new_branch_without_origin_main_runs_the_links_checks_of_a_tip_that_keeps_only_the_check(self):
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        self.links()
        self.git("rm", "-q", "--", "verification/models/links.json")
        self.git("commit", "-q", "-m", "remove")
        self.assertEqual(self.push(self.git("rev-parse", "HEAD")).returncode, 0)
        self.assertEqual(self.ran(), [
            "test-select-tests.py", "verify-receipts.py admit", "judge-verus.py reconcile",
            "model-links.py check", "test-model-links.py",
        ])

    CONTRACT_CHECK = ("validate_contract.py chaos/ledger.json --root . --project chaos/project.yaml "
                      "--receipts chaos/receipts --check-claim chaos/READINESS.md")
    REFUSED = "holds what may be an AWS account number"
    CONTROLS = "crates/campaign-supervisor/src/campaign/calibration/controls.rs"

    def contract(self):
        """Commit a chaos contract with the validator and the judges' test as stubs, and return the commit."""
        return self.commit({
            "chaos/ledger.json": "{}\n", "chaos/READINESS.md": "r\n", "chaos/tools/validate_contract.py": STUB,
            "chaos/tests/test_judges.py": STUB, "chaos/harness/run_scenario.py": "h\n",
            "chaos/judges/core/common.py": "j\n", "chaos/receipts/run/row.json": "{}\n",
            "chaos/runs/run/run.json": "{}\n", "chaos/project.yaml": "p\n", "chaos/approval-policy.md": "a\n",
            "chaos/survey.md": "s\n",
        })

    def link(self, name, target):
        """Commit name as a link to target, replacing what stood there, and return the commit."""
        path = self.repo / name
        if path.is_dir() and not path.is_symlink():
            self.git("rm", "-rq", "--", name)
        elif path.exists() or path.is_symlink():
            self.git("rm", "-q", "--", name)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.symlink_to(target)
        self.git("add", "--", name)
        self.git("commit", "-q", "-m", "link")
        return self.git("rev-parse", "HEAD")

    def test_each_contract_input_selects_its_checks(self):
        contract = hook_module().CONTRACT_CHECK
        judges = (("python3", "-I", "chaos/tests/test_judges.py"),)
        both = contract + judges
        for path, expected in (
            ("chaos/READINESS.md", contract),
            ("chaos/harness/run_scenario.py", both),
            ("chaos/judges/core/common.py", both),
            ("chaos/tests/test_judges.py", both),
            ("chaos/tests/runs/fixture/run.json", both),
            ("chaos/tools/validate_contract.py", both),
            ("chaos/receipts/run/row.json", both),
            ("chaos/ledger.json", both),
            ("chaos/project.yaml", both),
            ("chaos/approval-policy.md", both),
            ("chaos/judges", both),
            ("chaos/harness", both),
            ("chaos", contract),
            ("chaos/ledger.json.old", contract),
            ("chaos/project.yaml.example", contract),
            ("chaos/approval-policy.md.bak", contract),
            ("chaos/survey.md", contract),
            ("chaos/runs/run/run.json", contract),
            ("crates/plain.rs", ()),
            (self.CONTROLS, judges),
            (self.CONTROLS.replace("controls.rs", "controls_tests.rs"), ()),
        ):
            with self.subTest(path=path):
                self.assertEqual(tuple(hook_module().checks_for([path], set(), set())), expected)
        self.assertEqual(hook_module().checks_for([self.CONTROLS], set(), set(), judges_held=False), [])
        self.assertEqual(contract, (("python3", "-I", "chaos/tools/validate_contract.py", "chaos/ledger.json",
                                     "--root", ".", "--project", "chaos/project.yaml", "--receipts",
                                     "chaos/receipts", "--check-claim", "chaos/READINESS.md"),))

    def test_a_chaos_change_runs_the_contract_check(self):
        # The validator imports a module that a file beside it and a directory on PYTHONPATH both
        # shadow with one that exits nonzero, so the check passes only on the interpreter's own module.
        # That directory also shadows a module of the hook's own script with one that exits 0, so the
        # check runs at all only when the hook starts its script on the interpreter's own modules.
        self.contract()
        base = self.commit({"chaos/tools/validate_contract.py": "import colorsys\n" + STUB,
                            "chaos/tools/colorsys.py": "raise SystemExit(5)\n"})
        (Path(self.temp.name) / "colorsys.py").write_text("raise SystemExit(6)\n")
        (Path(self.temp.name) / "json.py").write_text("raise SystemExit(0)\n")
        self.env["PYTHONPATH"] = self.temp.name
        head = self.commit({"chaos/READINESS.md": "r\n\n"})
        result = self.push(head, base)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.ran(), [self.CONTRACT_CHECK])

    def test_a_change_to_the_calibration_controls_runs_the_judges_test_of_a_tip_that_holds_it(self):
        base = self.contract()
        held = self.commit({self.CONTROLS: "depth, n and k\n"})
        self.git("checkout", "-q", "--detach", base)
        self.git("rm", "-q", "--", "chaos/tests/test_judges.py")
        self.git("commit", "-q", "-m", "remove")
        start = self.git("rev-parse", "HEAD")
        lacking = self.commit({self.CONTROLS: "depth, n and k\n"})
        result = self.push(held, base, lacking, start)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.ran(), ["test_judges.py"])

    def test_each_rust_source_beside_the_controls_runs_the_judges_test_of_a_tip_that_holds_it(self):
        hook, crate = hook_module(), "crates/campaign-supervisor/src"
        for path, held in ((f"{crate}/campaign/seeds/required.rs", list(hook.JUDGES_TEST)),
                           (f"{crate}/campaign/seeds.rs", list(hook.JUDGES_TEST)),
                           (f"{crate}/protocol/summary.rs", list(hook.JUDGES_TEST)),
                           (f"{crate}/campaign/seeds/pen.rs", [])):
            with self.subTest(path=path):
                self.assertEqual(hook.checks_for([path], set(), set()), held)
                self.assertEqual(hook.checks_for([path], set(), set(), judges_held=False), [])

    def test_a_chaos_change_at_a_tip_that_holds_the_receipt_replay_runs_it_and_its_failure_blocks(self):
        # A module beside the replay shadows its import and exits 0, so the replay fails the push
        # only when it runs on the interpreter's own module.
        base = self.commit({**dict.fromkeys(("chaos/ledger.json", "chaos/READINESS.md"), "r\n"),
                            "chaos/tools/validate_contract.py": STUB, "scripts/colorsys.py": "raise SystemExit(0)\n",
                            "scripts/chaos-receipt-replay.py": "import colorsys\n" + STUB})
        head = self.commit({"chaos/READINESS.md": "r\n\n"})
        result = self.push(head, base, chaos_receipt_replay=1)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(self.ran(), [self.CONTRACT_CHECK, "chaos-receipt-replay.py"])
        self.assertEqual(hook_module().REPLAY_CHECK, (("python3", "-I", "scripts/chaos-receipt-replay.py"),))
        self.assertEqual(hook_module().checks_for([hook_module().REPLAY], set(), set(), replay_held=True),
                         list(hook_module().REPLAY_CHECK))
        # A tip cut before the replay existed runs none. A push that removes the script runs it, and
        # the run fails for the missing file.
        self.assertEqual(hook_module().checks_for(["chaos/READINESS.md"], set(), set(), replay_held=False),
                         list(hook_module().CONTRACT_CHECK))
        self.git("rm", "-q", "--", "scripts/chaos-receipt-replay.py")
        self.git("commit", "-q", "-m", "remove")
        result = self.push(self.git("rev-parse", "HEAD"), head)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("failed: python3 -I scripts/chaos-receipt-replay.py", result.stderr)

    def test_a_game_day_judge_input_runs_its_self_test_at_a_tip_that_holds_it(self):
        hook = hook_module()
        self.assertEqual(hook.GAMEDAY_TEST, (("python3", "-I", "scripts/test-gameday-judge.py"),))
        inputs = ("scripts/readiness.py", "scripts/fis-profiles.json", "verification/readiness/gamedays.json",
                  "verification/readiness/failover.json", "scripts/gameday-fixtures/held/package.json",
                  "scripts/measurement-frame.py", "scripts/acceptance.py", "scripts/hit-gate.py")
        for path in ("scripts/gameday-judge.py", "scripts/test-gameday-judge.py", *inputs):
            with self.subTest(path=path):
                # The host stop controller's self-test reads most of these paths too; its rule is tested on its own.
                self.assertEqual(hook.checks_for([path], set(), set(), host_stop_held=False),
                                 list(hook.GAMEDAY_TEST))
        # A tip cut before the self-test existed runs it for none of the judge's inputs; a change to
        # the judge or its self-test runs it there too, so a push that removes it fails.
        for path in inputs:
            with self.subTest(path=path, held=False):
                self.assertEqual(hook.checks_for([path], set(), set(), gameday_held=False, host_stop_held=False), [])
        self.assertEqual(hook.checks_for(["scripts/test-gameday-judge.py"], set(), set(), gameday_held=False),
                         list(hook.GAMEDAY_TEST))
        # Each file the judge's FLEET_BOUNDS names runs both self-tests beside the checks a Rust change selects.
        judge = ast.parse((ROOT / "scripts/gameday-judge.py").read_text(encoding="utf-8"))
        bounds = [ast.literal_eval(node.value) for node in judge.body if isinstance(node, ast.Assign)
                  and [getattr(target, "id", None) for target in node.targets] == ["FLEET_BOUNDS"]]
        self.assertEqual(len(bounds), 1)
        for path in sorted({rel for rel, _ in bounds[0].values()}):
            with self.subTest(fleet_bound=path):
                for test, held in ((hook.GAMEDAY_TEST[0], "gameday_held"), (hook.HOST_STOP_TEST[0], "host_stop_held")):
                    self.assertIn(test, hook.checks_for([path], set(), set()))
                    self.assertNotIn(test, hook.checks_for([path], set(), set(), **{held: False}))
        tree = ast.parse((ROOT / "scripts/readiness.py").read_text(encoding="utf-8"))
        owning = [ast.literal_eval(node.value) for node in tree.body if isinstance(node, ast.Assign)
                  and [getattr(target, "id", None) for target in node.targets] == ["OWNING"]]
        self.assertEqual(len(owning), 1)
        self.assertGreaterEqual(len(owning[0]), 9)
        # A change to `scripts/gameday-judge.py` runs the self-test at any tip, so a push that removes the self-test
        # fails. A change to any other script of the tuple runs the self-test only when the tip contains the self-test.
        own = [name for name in owning[0] if f"scripts/{name}" in hook.GAMEDAY_OWN]
        self.assertEqual(own, ["gameday-judge.py"])
        for name in own:
            with self.subTest(judge_own=name):
                self.assertEqual(hook.checks_for([f"scripts/{name}"], set(), set(), gameday_held=False,
                                                 host_stop_held=False), list(hook.GAMEDAY_TEST))
        for name in (name for name in owning[0] if name not in own):
            with self.subTest(readiness_hashes=name):
                self.assertIn(hook.GAMEDAY_TEST[0], hook.checks_for([f"scripts/{name}"], set(), set()))
                self.assertNotIn(hook.GAMEDAY_TEST[0],
                                 hook.checks_for([f"scripts/{name}"], set(), set(), gameday_held=False))

    def test_a_game_day_input_push_runs_the_isolated_self_test_and_its_failure_blocks(self):
        gameday = "test-gameday-judge.py"
        head = self.commit({"verification/readiness/gamedays.json": "{}\n"})
        self.assertEqual(self.push(head, self.base).returncode, 0)
        self.assertNotIn(gameday, self.ran())
        # A module beside the self-test shadows its import and exits 0, so the self-test fails the
        # push only when it runs on the interpreter's own module.
        held = self.commit({"scripts/colorsys.py": "raise SystemExit(0)\n",
                            "scripts/test-gameday-judge.py": "import colorsys\n" + STUB})
        tip = self.commit({"verification/readiness/gamedays.json": "{}\n\n"})
        for remote in (held, ZERO):
            with self.subTest(base="none" if remote == ZERO else "held"):
                self.log.unlink(missing_ok=True)
                if remote == ZERO:
                    self.git("update-ref", "-d", "refs/remotes/origin/main")
                result = self.push(tip, remote, test_gameday_judge=1)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn(gameday, self.ran())
                self.assertIn("failed: python3 -I scripts/test-gameday-judge.py", result.stderr)
                self.assertEqual("no comparison base" in result.stderr, remote == ZERO)
        self.git("rm", "-q", "--", "scripts/test-gameday-judge.py")
        self.git("commit", "-q", "-m", "remove")
        result = self.push(self.git("rev-parse", "HEAD"), tip)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("failed: python3 -I scripts/test-gameday-judge.py", result.stderr)

    def test_a_suite_script_input_runs_its_self_test_at_a_tip_that_holds_it(self):
        hook = hook_module()
        self.assertEqual(hook.SUITE_TEST, (("python3", "-I", "scripts/test-suite-with-selection.py"),))
        own = ("scripts/suite-with-selection.py", "scripts/test-suite-with-selection.py")
        # The self-test runs the script over the committed judge. Each file the judge loads is an input.
        judge = (ROOT / "scripts/select-tests.py").read_text(encoding="utf-8")
        loaded = {"INVENTORY": "scripts/test-inventory.json", "REGISTRY": "scripts/test-registry.json",
                  "CATALOG": "verification/obligations.json"}
        for name, path in loaded.items():
            with self.subTest(judge_loads=name):
                lines = re.findall(rf"(?m)^{name} = (.+)$", judge)
                self.assertEqual(len(lines), 1)
                self.assertIn(f'"{Path(path).name}")', lines[0])
        inputs = ("scripts/select-tests.py", *loaded.values())
        for path in (*own, *inputs):
            with self.subTest(path=path):
                self.assertIn(hook.SUITE_TEST[0], hook.checks_for([path], set(), set()))
        # A tip cut before the self-test existed runs it for none of its inputs; a change to the script or its
        # self-test runs it there too, so a push that removes the self-test fails on the missing file.
        for path in inputs:
            with self.subTest(path=path, held=False):
                self.assertNotIn(hook.SUITE_TEST[0], hook.checks_for([path], set(), set(), suite_held=False))
        for path in own:
            with self.subTest(path=path, held=False):
                self.assertEqual(hook.checks_for([path], set(), set(), suite_held=False), list(hook.SUITE_TEST))
        for path in ("scripts/test-select-tests.py", "scripts/rust-lane.sh", "docs/agents/ci.md",
                     "verification/control-less.json"):
            with self.subTest(path=path, unrelated=True):
                self.assertNotIn(hook.SUITE_TEST[0], hook.checks_for([path], set(), set()))
        # The run order holds the self-test, so sorting the selected commands never fails on it.
        self.assertIn(hook.SUITE_TEST[0], hook.ORDER)

    def test_a_suite_script_input_push_runs_the_isolated_self_test_and_its_failure_blocks(self):
        suite = "test-suite-with-selection.py"
        head = self.commit({"scripts/test-inventory.json": "{}\n"})
        self.assertEqual(self.push(head, self.base).returncode, 0)
        self.assertNotIn(suite, self.ran())
        # A module beside the self-test shadows its import and exits 0, so the self-test fails the
        # push only when it runs on the interpreter's own module.
        held = self.commit({"scripts/colorsys.py": "raise SystemExit(0)\n",
                            "scripts/test-suite-with-selection.py": "import colorsys\n" + STUB})
        tip = self.commit({"scripts/test-inventory.json": "{}\n\n"})
        for remote in (held, ZERO):
            with self.subTest(base="none" if remote == ZERO else "held"):
                self.log.unlink(missing_ok=True)
                if remote == ZERO:
                    self.git("update-ref", "-d", "refs/remotes/origin/main")
                result = self.push(tip, remote, test_suite_with_selection=1)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn(suite, self.ran())
                self.assertIn("failed: python3 -I scripts/test-suite-with-selection.py", result.stderr)
                self.assertEqual("no comparison base" in result.stderr, remote == ZERO)
        self.git("rm", "-q", "--", "scripts/test-suite-with-selection.py")
        self.git("commit", "-q", "-m", "remove")
        result = self.push(self.git("rev-parse", "HEAD"), tip)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("failed: python3 -I scripts/test-suite-with-selection.py", result.stderr)

    def test_a_host_stop_controller_input_runs_its_self_test_at_a_tip_that_holds_it(self):
        hook = hook_module()
        self.assertEqual(hook.HOST_STOP_TEST, (("python3", "-I", "scripts/test-host-stop-controller.py"),))
        inputs = ("scripts/host-stop-controller.py", "scripts/test-host-stop-controller.py",
                  "scripts/host-stop-fixtures/operator.json", "scripts/host-stop-fixtures/snapshot/shards.jsonl",
                  "scripts/gameday-fixtures/held/package.json", "scripts/gameday-judge.py", "scripts/readiness.py",
                  "scripts/acceptance.py", "scripts/fis-controller.py", "scripts/hardware-lane.py",
                  "scripts/reproduce-test.py", "scripts/select-tests.py", "scripts/sizing-worksheet.py",
                  "scripts/recovery-packages.py", "scripts/measurement-frame.py", "scripts/hit-gate.py",
                  "scripts/verify-receipts.py", "scripts/fis-profiles.json", "verification/readiness/gamedays.json")
        for path in inputs:
            with self.subTest(path=path):
                self.assertIn(hook.HOST_STOP_TEST[0], hook.checks_for([path], set(), set()))
        # A tip cut before the self-test existed runs it for no input but the controller and its self-test, so a
        # push that removes the self-test fails on the missing file.
        for path in inputs[2:]:
            with self.subTest(path=path, held=False):
                self.assertNotIn(hook.HOST_STOP_TEST[0], hook.checks_for([path], set(), set(), host_stop_held=False))
        for path in inputs[:2]:
            with self.subTest(path=path, held=False):
                self.assertEqual(hook.checks_for([path], set(), set(), host_stop_held=False),
                                 list(hook.HOST_STOP_TEST))
        for path in ("verification/readiness/failover.json", "scripts/test-fis-controller.py",
                     "scripts/host-stop-controller.md", "docs/agents/ci.md"):
            with self.subTest(path=path, unrelated=True):
                self.assertNotIn(hook.HOST_STOP_TEST[0], hook.checks_for([path], set(), set()))
        self.assertEqual(hook.checks_for(["scripts/host-stop-controller.py"], set(), set()), list(hook.HOST_STOP_TEST))
        # The run order holds the self-test, so sorting the selected commands never fails on it.
        self.assertIn(hook.HOST_STOP_TEST[0], hook.ORDER)

    def test_an_unrelated_push_asks_git_nothing_about_the_host_stop_self_test(self):
        held = self.commit({"scripts/test-host-stop-controller.py": STUB})
        head = self.commit({"docs/notes.md": "n\n"})
        trace = Path(self.temp.name) / "trace.log"
        self.env["GIT_TRACE"] = str(trace)
        self.assertEqual(self.push(head, held).returncode, 0)
        del self.env["GIT_TRACE"]
        lookups = [line for line in trace.read_text().splitlines() if "cat-file" in line]
        self.assertTrue(lookups, "the trace records the hook's other lookups")
        self.assertFalse([line for line in lookups if "test-host-stop-controller.py" in line], lookups)
        self.assertNotIn("test-host-stop-controller.py", self.ran())

    def test_the_hook_runs_the_host_stop_self_test_only_at_a_tip_that_holds_it(self):
        # A tip without the self-test: a change to a file it loads runs nothing of it.
        head = self.commit({"scripts/fis-profiles.json": "{}\n"})
        self.assertEqual(self.push(head, self.base).returncode, 0)
        self.assertNotIn("test-host-stop-controller.py", self.ran())
        # A tip that holds it: the same change runs it, and a failure blocks the push.
        held = self.commit({"scripts/test-host-stop-controller.py": STUB})
        self.log.unlink(missing_ok=True)
        head = self.commit({"scripts/fis-profiles.json": '{"x": 1}\n'})
        self.assertEqual(self.push(head, held).returncode, 0)
        self.assertEqual(self.ran(), ["test-host-stop-controller.py"])
        self.log.unlink(missing_ok=True)
        result = self.push(head, held, test_host_stop_controller=1)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("failed: python3 -I scripts/test-host-stop-controller.py", result.stderr)
        # A new ref with no comparison base runs it at a tip that holds it.
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        self.log.unlink(missing_ok=True)
        self.assertEqual(self.push(head).returncode, 0)
        self.assertIn("test-host-stop-controller.py", self.ran())

    def test_a_failing_contract_check_or_judges_test_fails_the_push(self):
        # A module beside the judges' test shadows its import and exits 0, so the test fails the
        # push only when it runs on the interpreter's own module.
        base = self.contract()
        head = self.commit({"chaos/judges/core/common.py": "edited\n", "chaos/tests/colorsys.py": "raise SystemExit(0)\n",
                            "chaos/tests/test_judges.py": "import colorsys\n" + STUB})
        result = self.push(head, base, validate_contract=1, test_judges=1)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(self.ran(), [self.CONTRACT_CHECK, "test_judges.py"])
        for failed in ("python3 -I chaos/tools/validate_contract.py", "python3 -I chaos/tests/test_judges.py"):
            self.assertIn(f"failed: {failed}", result.stderr)

    def test_the_account_number_match_reads_each_decoded_key_string_and_integer(self):
        hook = hook_module()
        digest = "ab" + "123456789012" + "cd" * 25
        for text, refused in (
            ('{"arn": "arn:aws:sts::123456789012:assumed-role/r"}', True),
            ('{"output": "account 1234-5678-9012"}', True),
            ('{"account": 123456789012}', True),
            ('{"account": -123456789012}', True),
            ('{"123456789012": "key"}', True),
            ('{"bucket": "assets-123456789012-us-east-1"}', True),
            (json.dumps({"output": "line\n123456789012"}), True),
            (json.dumps({"output": "cell\t1234-5678-9012"}), True),
            ('{"output": "x\\u0020123456789012"}', True),
            ('{"nested": [[{"deep": "123456789012"}]]}', True),
            (f'{{"judge": "{digest}", "runs": [12345678901, 1234567890123]}}', False),
            ('{"head": "123456789012cdcd", "tail": "abab123456789012"}', False),
            ('{"before": "x1234-5678-9012", "after": "1234-5678-9012y"}', False),
            ('{"card": "1234-5678-9012-3456", "lead": "0-1234-5678-9012"}', False),
            ('{"b": 0.000244140625}', False),
            ('{"output": "x\\u0041123456789012"}', False),
            ('{"output": "x\\\\n123456789012"}', False),
        ):
            with self.subTest(text=text):
                values = hook.record_values(text)
                self.assertEqual(any(hook.ACCOUNT_NUMBER.search(v) for v in values), refused, values)
        for text in ("not json: account 123456789012", '{"a": "\\n123456789012"', "\ufeff{}", "[" * 100000):
            with self.subTest(text=text[:40]):
                self.assertIsNone(hook.record_values(text))

    def test_a_chaos_record_with_an_account_number_fails_the_push(self):
        base = self.contract()
        refused = {
            "chaos/receipts/run/row.json": '{"arn": "arn:aws:sts::123456789012:assumed-role/r"}',
            "chaos/receipts/run/a\nb.json": '{"account": 123456789012}',
            "chaos/runs/run/run.json": json.dumps({"error": "denied\n1234-5678-9012"}),
            "chaos/tests/runs/fixture/run.json": '{"bucket": "assets-123456789012-us-east-1"}',
            "chaos/tests/receipts/fixture/row.json": '{"detail": "role 123456789012 refused"}',
        }
        unread = {
            "chaos/receipts/run/clean.json": '{"b": 0.000244140625}',
            "chaos/runs/run/history.jsonl": '{"history": 123456789012}',
            "chaos/runs/run/sweep-status.json": '{"status": 123456789012}',
            "chaos/tests/runs/fixture/history.jsonl": '{"fixture": 123456789012}',
        }
        head = self.commit({**refused, **unread})
        result = self.push(head, base)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(self.ran(), [self.CONTRACT_CHECK, "test_judges.py"])
        for path in refused:
            shown = path if path.isprintable() else repr(path)
            self.assertEqual(result.stderr.count(f"failed: {shown} at {head[:12]} {self.REFUSED}"), 1, path)
        for path in unread:
            self.assertNotIn(f"{path} at", result.stderr)

    def test_a_link_under_chaos_fails_the_push(self):
        base = self.contract()
        self.commit({"chaos/elsewhere/row.json": '{"account": 123456789012}', "chaos/copy.md": "r\n"})
        self.link("chaos/receipts", "elsewhere")
        head = self.link("chaos/READINESS.md", "copy.md")
        result = self.push(head, base)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(f"failed: chaos/receipts at {head[:12]} is a link or a submodule", result.stderr)
        self.assertIn(f"failed: chaos/READINESS.md at {head[:12]} is a link or a submodule", result.stderr)

    def test_the_guard_reads_the_original_objects_past_a_replacement(self):
        base = self.contract()
        head = self.commit({"chaos/runs/run/run.json": '{"account": 123456789012}'})
        original = self.git("rev-parse", f"{head}:chaos/runs/run/run.json")
        clean = subprocess.run(("git", "hash-object", "-w", "--stdin"), cwd=self.repo, env=self.env, text=True,
                               input="{}\n", capture_output=True, check=True).stdout.strip()
        self.git("replace", original, clean)
        result = self.push(head, base)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(f"failed: chaos/runs/run/run.json at {head[:12]} {self.REFUSED}", result.stderr)

    def test_a_pushed_commit_with_an_account_number_fails_a_push_whose_tip_removed_it(self):
        base = self.contract()
        linked = self.link("chaos/runs/linked/run.json", "123456789012")
        test_receipt = "chaos/tests/receipts/fixture/row.json"
        leaked = self.commit({"chaos/runs/run/run.json": '{"account": 123456789012}',
                              test_receipt: '{"role": 123456789012}'})
        self.git("rm", "-q", "--", "chaos/runs/linked/run.json", test_receipt)
        head = self.commit({"chaos/runs/run/run.json": "{}\n"})
        result = self.push(head, base)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(self.ran(), [])
        for path in ("chaos/runs/run/run.json", test_receipt):
            self.assertIn(f"failed: {path} at {leaked[:12]} {self.REFUSED}", result.stderr)
        self.assertEqual(result.stderr.count("failed: chaos/runs/linked/run.json at"), 1, result.stderr)
        self.assertIn(f"failed: chaos/runs/linked/run.json at {linked[:12]} is a chaos record that is not a "
                      "regular file", result.stderr)

    def test_a_link_or_a_submodule_at_the_chaos_root_fails_a_push_with_a_base(self):
        self.commit({"elsewhere/runs/run/run.json": '{"account": 123456789012}'})
        linked = self.link("chaos", "elsewhere")
        self.git("checkout", "-q", "--detach", self.base)
        self.git("config", "diff.ignoreSubmodules", "all")
        self.git("update-index", "--add", "--cacheinfo", f"160000,{self.base},chaos")
        self.git("commit", "-q", "-m", "submodule")
        submodule = self.git("rev-parse", "HEAD")
        result = self.push(linked, self.base, submodule, self.base)
        self.assertEqual(result.returncode, 1, result.stderr)
        for head in (linked, submodule):
            self.assertIn(f"failed: chaos at {head[:12]} is a link or a submodule", result.stderr)

    def test_a_merged_side_branch_with_an_account_number_fails_the_push(self):
        base = self.contract()
        leaked = self.commit({"chaos/runs/run/run.json": '{"account": 123456789012}'})
        self.commit({"chaos/runs/run/run.json": "{}\n"})
        side = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "--detach", base)
        self.commit({"chaos/survey.md": "main line\n"})
        self.git("merge", "-q", "--no-ff", "-m", "merge", side)
        head = self.git("rev-parse", "HEAD")
        result = self.push(head, base)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(f"failed: chaos/runs/run/run.json at {leaked[:12]} {self.REFUSED}", result.stderr)

    def test_the_history_guard_skips_the_records_of_commits_the_destination_holds(self):
        # Both `new` and `merged` have `held` as an ancestor. Because `origin/team/topic` points to
        # `held`, the guard skips the refused record in its parent for both updates.
        start = self.contract()
        self.git("update-ref", "refs/remotes/origin/main", start)
        self.commit({"chaos/runs/run/run.json": '{"account": 123456789012}'})
        held = self.commit({"chaos/runs/run/run.json": "{}\n"})
        self.git("update-ref", "refs/remotes/origin/team/topic", held)
        new = self.commit({"crates/plain.rs": "a new branch\n"})
        self.git("checkout", "-q", "--detach", start)
        old = self.commit({"crates/other.rs": "an older branch\n"})
        self.git("merge", "-q", "--no-ff", "-m", "merge", held)
        merged = self.git("rev-parse", "HEAD")
        result = self.push(new, ZERO, merged, old)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.ran(), [])

    def test_the_destination_refs_come_only_from_a_remote_name_without_a_glob(self):
        hook = hook_module()
        for name, expected in (
            ("origin", ("--remotes=origin",)),
            ("group/fork", ("--remotes=group/fork",)),
            # A branch `fork/x` of the remote `team` has the ref name of the branch `x` of `team/fork`.
            ("team/fork", ()),
            ("", ()),
            ("*", ()),
            ("orig?n", ()),
            ("[o]rigin", ()),
            ("o\\rigin", ()),
        ):
            with self.subTest(name=name):
                self.assertEqual(hook.destination_refs(name, ["origin", "team/fork", "team", "teammate"]), expected)
        # The refs of a remote whose name extends the destination's lie under the destination's own.
        self.assertEqual(hook.destination_refs("team", ["team/fork", "team", "teammate", "team/fork/deep"]),
                         ("--exclude=team/fork/*", "--exclude=team/fork/deep/*", "--remotes=team"))

    def test_a_new_ref_reads_the_records_of_commits_only_another_remote_holds(self):
        # Besides `other`, a remote named `origin/fork` holds the commit, and its refs lie under `origin`'s.
        self.contract()
        leaked = self.commit({"chaos/runs/run/run.json": '{"account": 123456789012}'})
        self.git("update-ref", "refs/remotes/other/x", leaked)
        self.git("update-ref", "refs/remotes/origin/fork/x", leaked)
        self.git("config", "remote.origin/fork.url", "elsewhere")
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        head = self.commit({"chaos/runs/run/run.json": "{}\n"})
        result = self.push(head)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(f"failed: chaos/runs/run/run.json at {leaked[:12]} {self.REFUSED}", result.stderr)

    def test_the_history_guard_reads_pathspecs_whatever_mode_the_push_set(self):
        base = self.contract()
        leaked = self.commit({"chaos/runs/run/run.json": '{"account": 123456789012}'})
        head = self.commit({"chaos/runs/run/run.json": "{}\n"})
        # Git refuses the literal mode beside any other, so only a hook that clears every mode reads the record.
        self.env.update(GIT_LITERAL_PATHSPECS="1", GIT_GLOB_PATHSPECS="1", GIT_ICASE_PATHSPECS="1")
        result = self.push(head, base)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(f"failed: chaos/runs/run/run.json at {leaked[:12]} {self.REFUSED}", result.stderr)

    def test_a_chaos_record_that_is_not_json_or_cannot_be_read_fails(self):
        base = self.contract()
        head = self.commit({"chaos/runs/run/run.json": '{"a": "\\n123456789012"'})
        result = self.push(head, base)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(f"failed: chaos/runs/run/run.json at {head[:12]} is a chaos record that is not JSON",
                      result.stderr)
        program = ("import importlib.util, sys\n"
                   "spec = importlib.util.spec_from_file_location('hook', sys.argv[1])\n"
                   "hook = importlib.util.module_from_spec(spec)\n"
                   "spec.loader.exec_module(hook)\n"
                   "print(hook.account_numbers([(sys.argv[2], 'chaos/runs/run/run.json', '0' * 40)]))\n")
        read = subprocess.run((sys.executable, "-B", "-c", program, str(ROOT / "scripts/pre-push-checks.py"), head),
                              cwd=self.repo, env=self.env, text=True, capture_output=True, timeout=120)
        self.assertEqual(read.stdout, f"['chaos/runs/run/run.json at {head[:12]} is a chaos record Git could not "
                                      "read']\n", read.stderr)

    def test_a_chaos_change_reads_every_record_of_the_tip_from_any_directory(self):
        self.contract()
        base = self.commit({"chaos/runs/old/run.json": '{"account": 123456789012}'})
        head = self.commit({"chaos/survey.md": "edited\n"})
        result = self.push(head, base, cwd=self.repo / "crates")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(self.ran(), [self.CONTRACT_CHECK])
        self.assertIn(f"failed: chaos/runs/old/run.json at {head[:12]} {self.REFUSED}", result.stderr)

    def test_a_push_that_changes_nothing_under_chaos_reads_no_chaos_record(self):
        base = self.commit({"chaos/runs/run/run.json": '{"account": 123456789012}'})
        head = self.commit({"crates/plain.rs": "edited\n"})
        result = self.push(head, base)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.ran(), [])

    def test_a_new_branch_without_origin_main_runs_the_contract_checks_its_tip_holds(self):
        every = ["test-select-tests.py", "verify-receipts.py admit", "judge-verus.py reconcile"]
        base = self.contract()
        tips, expected = [base], [*every, self.CONTRACT_CHECK, "test_judges.py"]
        for removed, checks in (("chaos/tests/test_judges.py", [self.CONTRACT_CHECK]),
                                ("chaos/ledger.json", ["test_judges.py"])):
            self.git("checkout", "-q", "--detach", base)
            self.git("rm", "-q", "--", removed)
            self.git("commit", "-q", "-m", "remove")
            tips.append(self.git("rev-parse", "HEAD"))
            expected += [*every, *checks]
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        result = self.push(tips[0], ZERO, tips[1], ZERO, tips[2], ZERO)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.ran(), expected)

    def test_a_new_branch_without_origin_main_guards_the_chaos_records_of_its_tip(self):
        self.contract()
        self.git("rm", "-q", "--", "chaos/ledger.json")
        self.commit({"chaos/runs/run/run.json": '{"account": 123456789012}', "chaos/elsewhere.json": "{}\n"})
        head = self.link("chaos/runs/linked/run.json", "../../elsewhere.json")
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        result = self.push(head)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(f"failed: chaos/runs/run/run.json at {head[:12]} {self.REFUSED}", result.stderr)
        self.assertIn(f"failed: chaos/runs/linked/run.json at {head[:12]} is a link or a submodule", result.stderr)

    def test_checks_run_on_the_pushed_commit_not_the_working_tree(self):
        head = self.commit({"scripts/test-inventory.json": '{"rows": []}',
                            "scripts/verify-receipts.py": "import sys\nsys.exit(4)\n"})
        (self.repo / "scripts/verify-receipts.py").write_text(STUB)
        result = self.push(head, self.base)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("failed: python3 scripts/verify-receipts.py admit", result.stderr)
        self.assertEqual(self.git("worktree", "list", "--porcelain").count("worktree "), 1)

    def worktree_creation_signalled(self, parent=None):
        """Pushes through the hook with a `git` that signals the checks program once its `worktree add` has
        returned. The hook starts that program as `python3`, and the `python3` here writes a process ID to
        `checks.pid` as the program starts, its own or else `parent`, and becomes the interpreter in the same
        process. A `git` that sends no signal leaves `checks.pid.refused`, and the case fails on that file."""
        real_git, real_python = shutil.which("git"), shutil.which("python3")
        binaries = Path(self.temp.name) / "bin"
        binaries.mkdir()
        recorded = Path(self.temp.name) / "checks.pid"
        (binaries / "python3").write_text(
            "#!/bin/sh\n"
            f'case " $* " in *"/scripts/pre-push-checks.py "*) echo "{parent or "$$"}" > "{recorded}";; esac\n'
            f'exec "{real_python}" "$@"\n'
        )
        (binaries / "git").write_text(
            "#!/bin/sh\n"
            'if [ "$1" = worktree ] && [ "$2" = add ]; then shift 2; set -- worktree add --lock "$@"; fi\n'
            f'"{real_git}" "$@"\n'
            'status=$?\n'
            f'if [ "$1" = worktree ] && [ "$2" = add ]; then {signal_recorded(recorded)}; fi\n'
            'exit "$status"\n'
        )
        for stand_in in ("python3", "git"):
            (binaries / stand_in).chmod(0o755)
        self.env["PATH"] = f"{binaries}{os.pathsep}{self.env['PATH']}"
        head = self.commit({"scripts/test-inventory.json": '{"rows": []}'})
        result = self.push(head, self.base)
        refused = Path(f"{recorded}.refused")
        self.assertFalse(refused.exists(), NO_SIGNAL)
        self.assertEqual(result.returncode, 128 + signal.SIGTERM, result.stderr)
        self.assertEqual(self.ran(), [])
        self.assertEqual(self.git("worktree", "list", "--porcelain").count("worktree "), 1)

    def test_a_signal_during_worktree_creation_leaves_no_worktree(self):
        self.worktree_creation_signalled()

    def test_the_stand_in_of_the_worktree_creation_signals_no_process_that_is_not_its_parent(self):
        """With a sleeping child of this test recorded in place of the checks program, the `git` stand-in, whose
        parent is that program, signals neither and leaves its refusal, and the case that expects the signal fails."""
        bystander = subprocess.Popen(["sleep", "600"])
        self.addCleanup(lambda: (bystander.kill(), bystander.wait()))
        failure = ""
        try:
            self.worktree_creation_signalled(parent=bystander.pid)
        except AssertionError as failed:
            failure = str(failed)
        self.assertIsNone(bystander.poll(), "the stand-in signalled a process that is not its parent")
        self.assertIn(NO_SIGNAL, failure, "the case did not fail by the stand-in's refusal")
        refused = Path(self.temp.name) / "checks.pid.refused"
        self.assertEqual(refused.read_text().split(",")[0], f"recorded {bystander.pid}")

    def test_the_diff_starts_at_the_remote_commit(self):
        first = self.commit({"scripts/test-inventory.json": '{"rows": []}'})
        head = self.commit({"crates/plain.rs": "edited\n"})
        self.assertEqual(self.push(head, first).returncode, 0)
        self.assertEqual(self.ran(), [])

    def test_the_diff_covers_every_pushed_commit_not_only_the_tip(self):
        self.commit({"scripts/test-inventory.json": '{"rows": []}'})
        head = self.commit({"crates/plain.rs": "edited\n"})
        self.assertEqual(self.push(head, self.base).returncode, 0)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def test_an_unknown_remote_commit_compares_against_origin_main(self):
        head = self.commit({"crates/v.rs": "edited\n"})
        self.assertEqual(self.push(head, "2" * 40).returncode, 0)
        self.assertEqual(self.ran(), ["judge-verus.py reconcile"])

    BASED = STUB + 'BASE = "--base"\n'

    def pushed(self, local, remote=ZERO, **status):
        """Pushes `local` over `remote` with an empty stub log and returns the result and the commands that ran."""
        self.log.unlink(missing_ok=True)
        result = self.push(local, remote, **status)
        return result, self.ran()

    def test_admit_names_the_tips_merge_base_with_origin_main_at_a_tip_whose_script_takes_a_base(self):
        first = self.commit({"scripts/verify-receipts.py": self.BASED})
        head = self.commit({"verification/obligations.json": '{"records": []}'})
        based = ["test-select-tests.py", f"verify-receipts.py admit --base {self.base}"]
        for remote in (self.base, first, ZERO, "2" * 40):
            with self.subTest(remote=remote):
                result, ran = self.pushed(head, remote)
                self.assertEqual((result.returncode, ran), (0, based), result.stderr)
        result, ran = self.pushed(head, first, verify_receipts=4)
        self.assertEqual((result.returncode, ran), (1, based), result.stderr)
        self.assertIn(f"failed: python3 scripts/verify-receipts.py admit --base {self.base}", result.stderr)
        self.git("checkout", "-q", "--detach", self.base)
        ahead = self.commit({"crates/plain.rs": "main moved on\n"})
        self.git("update-ref", "refs/remotes/origin/main", ahead)
        self.assertEqual(self.pushed(head, first)[1], based)
        self.git("checkout", "-q", "--detach", head)
        self.git("merge", "-q", "--no-edit", ahead)
        merged = self.git("rev-parse", "HEAD")
        self.assertEqual(self.pushed(merged, head)[1], [])
        tip = self.commit({"verification/intake/a-row.json": "{}\n"})
        self.assertEqual(self.pushed(tip, merged)[1], ["test-select-tests.py", f"verify-receipts.py admit --base {ahead}"])

    def test_admit_names_no_base_without_origin_main_a_shared_history_or_a_script_that_takes_one(self):
        plain = ["test-select-tests.py", "verify-receipts.py admit"]
        untaught = self.commit({"verification/obligations.json": '{"records": []}'})
        self.assertEqual(self.pushed(untaught, self.base)[1], plain)
        first = self.commit({"scripts/verify-receipts.py": self.BASED})
        self.assertEqual(self.pushed(first, untaught)[1], ["test-select-tests.py", f"verify-receipts.py admit --base {self.base}"])
        apart = self.git("commit-tree", "-m", "another history", self.git("hash-object", "-t", "tree", os.devnull))
        self.git("update-ref", "refs/remotes/origin/main", apart)
        self.assertEqual(self.pushed(first, untaught)[1], plain)
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        self.assertEqual(self.pushed(first, untaught)[1], plain)
        self.assertEqual(self.pushed(first)[1], [*plain, "judge-verus.py reconcile"])

    def test_admit_with_a_base_keeps_its_place_between_selection_and_reconciliation(self):
        head = self.commit({"scripts/verify-receipts.py": self.BASED, "crates/v.rs": "edited\n"})
        every = ["test-select-tests.py", f"verify-receipts.py admit --base {self.base}", "judge-verus.py reconcile"]
        self.assertEqual(self.pushed(head, self.base)[1], every)
        self.log.unlink()
        result = self.push(head, self.base, head, ZERO)
        self.assertEqual((result.returncode, self.ran()), (0, every), result.stderr)

    def test_an_ignore_attribute_change_runs_selection_checks(self):
        head = self.commit({"crates/plain.rs": '#[ignore = "slow"]\nfn t() {}\n'})
        self.assertEqual(self.push(head, self.base).returncode, 0)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def test_a_judge_script_change_runs_selection_checks(self):
        head = self.commit({"scripts/judge-kani.py": "x = 1\n"})
        self.assertEqual(self.push(head, self.base).returncode, 0)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def test_each_admission_input_runs_its_checks(self):
        selection = ["test-select-tests.py", "verify-receipts.py admit"]
        for path, content, expected in (
            ("scripts/classify-atomics.py", "x = 1\n", selection),
            ("tla/check.py", "x = 1\n", selection),
            ("quint/check.py", "x = 1\n", selection),
            ("verification/atomics/census.json", '{"surfaces": []}', selection),
            ("verification/control-less.json", "[]\n", selection),
            ("verification/verus/inventory.json", '{"sources": {"crates/v.rs": "e"}}',
             [*selection, "judge-verus.py reconcile"]),
        ):
            with self.subTest(path=path):
                self.log.unlink(missing_ok=True)
                self.git("checkout", "-q", "--detach", self.base)
                head = self.commit({path: content})
                self.assertEqual(self.push(head, self.base).returncode, 0)
                self.assertEqual(self.ran(), expected)

    def test_renaming_an_ignored_test_runs_selection_checks(self):
        ignored = self.commit({"crates/plain.rs": '#[test]\n#[ignore = "slow"]\nfn churn() {}\n'})
        head = self.commit({"crates/plain.rs": '#[test]\n#[ignore = "slow"]\nfn churn_renamed() {}\n'})
        self.assertEqual(self.push(head, ignored).returncode, 0)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def test_renaming_an_ignored_test_behind_another_attribute_runs_selection_checks(self):
        attributes = '#[ignore = "slow"]\n#[should_panic(expected = "fn sentinel")]\n'
        ignored = self.commit({"crates/plain.rs": f"{attributes}fn churn() {{}}\n"})
        head = self.commit({"crates/plain.rs": f"{attributes}fn churn_renamed() {{}}\n"})
        self.assertEqual(self.push(head, ignored).returncode, 0)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def test_deleting_a_file_with_an_ignored_test_runs_selection_checks(self):
        ignored = self.commit({"crates/plain.rs": '#[ignore = "slow"]\nfn churn() {}\n'})
        self.git("rm", "-q", "crates/plain.rs")
        self.git("commit", "-q", "-m", "delete")
        head = self.git("rev-parse", "HEAD")
        self.assertEqual(self.push(head, ignored).returncode, 0)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def test_an_edit_beside_an_ignored_test_runs_no_check(self):
        ignored = self.commit({"crates/plain.rs": '#[ignore = "slow"]\nfn churn() {}\n'})
        head = self.commit({"crates/plain.rs": 'fn helper() {}\n\n#[ignore = "slow"]\nfn churn() { helper() }\n'})
        self.assertEqual(self.push(head, ignored).returncode, 0)
        self.assertEqual(self.ran(), [])

    def test_a_malformed_verus_inventory_runs_reconciliation(self):
        head = self.commit({"verification/verus/inventory.json": "not json",
                            "crates/plain.rs": "edited\n"})
        self.assertEqual(self.push(head, self.base).returncode, 0)
        self.assertEqual(self.ran(), [
            "test-select-tests.py", "verify-receipts.py admit", "judge-verus.py reconcile",
        ])
        self.log.unlink()
        self.git("checkout", "-q", "-b", "other", self.base)
        self.commit({"verification/verus/inventory.json": "[]"})
        later = self.commit({"crates/plain.rs": "again\n"})
        self.assertEqual(self.push(later, self.git("rev-parse", "HEAD~1")).returncode, 0)
        self.assertEqual(self.ran(), ["judge-verus.py reconcile"])

    def test_every_pushed_ref_is_checked_once_per_commit(self):
        plain = self.commit({"crates/plain.rs": "edited\n"})
        head = self.commit({"crates/v.rs": "edited\n"})
        result = self.push(plain, self.base, head, plain, head, plain)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.ran(), ["judge-verus.py reconcile"])

    def test_one_commit_pushed_to_two_refs_runs_the_union_of_their_checks(self):
        head = self.commit({"scripts/test-inventory.json": '{"rows": []}'})
        result = self.push(head, head, head, self.base)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def test_a_miri_ignore_change_runs_selection_checks(self):
        head = self.commit({"crates/plain.rs": '#[cfg_attr(miri, ignore = "slow")]\nfn t() {}\n'})
        self.assertEqual(self.push(head, self.base).returncode, 0)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def test_a_nested_predicate_ignore_change_runs_selection_checks(self):
        head = self.commit({"crates/plain.rs": '#[cfg_attr(not(miri), ignore = "slow")]\nfn t() {}\n'})
        self.assertEqual(self.push(head, self.base).returncode, 0)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def test_a_multiline_miri_ignore_change_runs_selection_checks(self):
        head = self.commit({"crates/plain.rs": '#[cfg_attr(\n    miri,\n    ignore = "slow"\n)]\nfn t() {}\n'})
        self.assertEqual(self.push(head, self.base).returncode, 0)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def ignore_an_existing_test(self, message="change"):
        existing = self.commit({"crates/plain.rs": "#[test]\nfn churn() {}\n"})
        return existing, self.commit({"crates/plain.rs": '#[test]\n#[ignore = "slow"]\nfn churn() {}\n'}, message)

    def test_an_existing_test_that_gains_an_ignore_fails_the_push_and_the_checks_still_run(self):
        existing, head = self.ignore_an_existing_test()
        result = self.push(head, existing)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn('blocks ignore-existing:crates/plain.rs churn: not ignored -> #[ignore = "slow"]',
                      result.stderr)
        self.assertIn(f"failed: scripts/scan-weakened-tests.py --base {existing} --head {head}", result.stderr)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])
        self.assertLess(result.stderr.index("scan-weakened-tests.py --base"),
                        result.stderr.index(f"pre-push: {head[:12]}: python3 scripts/test-select-tests.py"))

    def test_a_blocking_finding_on_the_second_ref_line_fails_the_push(self):
        existing, head = self.ignore_an_existing_test()
        result = self.push(head, self.base, head, existing)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn('reports ignore-new:crates/plain.rs churn: absent -> #[ignore = "slow"]', result.stderr)
        self.assertIn("blocks ignore-existing:crates/plain.rs churn", result.stderr)
        self.assertIn(f"failed: scripts/scan-weakened-tests.py --base {existing} --head {head}", result.stderr)
        self.assertNotIn(f"failed: scripts/scan-weakened-tests.py --base {self.base}", result.stderr)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def test_the_pushed_tip_and_not_the_checkout_is_scanned(self):
        existing, head = self.ignore_an_existing_test()
        self.commit({"crates/plain.rs": "#[test]\nfn churn() {}\n"},
                    "Restore churn\n\nWeakens-Test: ignore-existing:crates/plain.rs: written after the pushed tip")
        result = self.push(head, existing)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("blocks ignore-existing:crates/plain.rs churn", result.stderr)

    def test_a_lowered_budget_alone_fails_the_push_with_no_worktree_check(self):
        budget = self.commit({"crates/plain.rs": "const SEEDS: u64 = 12;\n"})
        head = self.commit({"crates/plain.rs": "const SEEDS: u64 = 11;\n"})
        result = self.push(head, budget)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("blocks budget-lowered:crates/plain.rs SEEDS at line 1: 12 -> 11", result.stderr)
        self.assertIn(f"failed: scripts/scan-weakened-tests.py --base {budget} --head {head}", result.stderr)
        self.assertEqual(self.ran(), [])

    def test_an_inherited_step_summary_is_left_alone(self):
        summary = Path(self.temp.name) / "summary.md"
        summary.write_text("earlier step\n")
        with mock.patch.dict(os.environ, GITHUB_STEP_SUMMARY=str(summary)):
            self.setUp()
        existing, head = self.ignore_an_existing_test()
        result = self.push(head, existing)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("blocks ignore-existing:crates/plain.rs churn", result.stderr)
        self.assertEqual(summary.read_text(), "earlier step\n")

    def test_ignores_with_no_fn_after_them_select_the_checks_when_their_suffix_changes(self):
        base = self.commit({"crates/plain.rs": "#[ignore]\n#[ignore]\nconst N: u8 = 1;\n"})
        head = self.commit({"crates/plain.rs": "#[ignore]\n#[ignore]\nconst N: u8 = 2;\n"})
        result = self.push(head, base)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def test_the_ignore_spans_reuse_a_search_that_still_holds(self):
        program = ("import importlib.util, sys\n"
                   "spec = importlib.util.spec_from_file_location('hook', sys.argv[1])\n"
                   "hook = importlib.util.module_from_spec(spec)\n"
                   "spec.loader.exec_module(hook)\n"
                   "spans = hook.ignored_tests('#[ignore]\\n' * 3000 + 'struct S;\\nfn f() {}\\n')\n"
                   "print(len(spans), all(span.endswith('fn f') for span in spans))\n")
        result = subprocess.run((sys.executable, "-B", "-c", program, str(ROOT / "scripts/pre-push-checks.py")),
                                text=True, capture_output=True, timeout=120)
        self.assertEqual(result.stdout, "3000 True\n", result.stderr)

    def test_an_unreadable_origin_main_fails_the_push_with_a_git_error(self):
        head = self.commit({"crates/plain.rs": "edited\n"})
        ref = self.repo / ".git/refs/remotes/origin/main"
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        ref.parent.mkdir(parents=True, exist_ok=True)
        ref.write_text("1" * 40 + "\n")
        result = self.push(head)
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("pre-push: git merge-base origin/main", result.stderr)
        self.assertNotIn("weakened-test scan skipped", result.stderr)

    def test_a_non_ascii_verus_source_selects_reconciliation_under_a_non_utf8_locale(self):
        source = "crates/caf\u00e9.rs"
        base = self.commit({"verification/verus/inventory.json": json.dumps({"sources": {source: "d"}}, ensure_ascii=False),
                            source: "v\n"})
        head = self.commit({source: "edited\n"})
        locales = [{"LC_ALL": "C", "PYTHONCOERCECLOCALE": "0"}]
        try:
            installed = subprocess.run(("locale", "-a"), capture_output=True, text=True).stdout.split()
        except OSError:
            installed = []
        locales += [{"LC_ALL": name} for name in ("en_US.iso88591", "en_US.ISO-8859-1") if name in installed][:1]
        plain = dict(self.env)
        for env in locales:
            with self.subTest(locale=env["LC_ALL"]):
                self.env = dict(plain, **env, PYTHONUTF8="0")
                result = self.push(head, base)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(self.ran(), ["judge-verus.py reconcile"])
                self.log.unlink(missing_ok=True)

    def test_a_scan_that_fails_for_another_reason_fails_the_push(self):
        head = self.commit({"scripts/test-inventory.json": "not json"})
        result = self.push(head, self.base)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(f"failed: scripts/scan-weakened-tests.py --base {self.base} --head {head}", result.stderr)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def test_an_acknowledged_ignore_of_an_existing_test_passes_the_push(self):
        existing, head = self.ignore_an_existing_test(
            "Ignore churn\n\nWeakens-Test: ignore-existing:crates/plain.rs: needs a cgroup scope")
        result = self.push(head, existing)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("acknowledged ignore-existing:crates/plain.rs churn", result.stderr)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def test_a_ref_without_a_comparison_base_prints_the_skipped_scan_and_runs_every_check(self):
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        _, head = self.ignore_an_existing_test()
        result = self.push(head)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"pre-push: {head[:12]}: no comparison base; weakened-test scan skipped", result.stderr)
        self.assertEqual(self.ran(), [
            "test-select-tests.py", "verify-receipts.py admit", "judge-verus.py reconcile",
        ])

    def test_a_deletion_runs_no_check(self):
        result = subprocess.run(("bash", str(ROOT / ".githooks/pre-push")), cwd=self.repo,
                                env=self.env, text=True, capture_output=True, input=DELETION)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.ran(), [])

    def test_a_malformed_ref_line_fails(self):
        result = subprocess.run(("bash", str(ROOT / ".githooks/pre-push")), cwd=self.repo,
                                env=self.env, text=True, capture_output=True, input="ref-update\n")
        self.assertEqual(result.returncode, 2)


class ChaosReceiptReplay(unittest.TestCase):
    """The receipt replay runs a run receipt's judge again on its evidence and refuses a receipt that differs from its."""

    def test_a_receipt_passes_until_its_outcome_build_or_out_of_scope_list_is_edited(self):
        temp = tempfile.TemporaryDirectory(prefix="kestrike-replay-")
        self.addCleanup(temp.cleanup)
        # A judge refuses a receipt path that passes through a link, so the tree is named by its resolved path.
        tree = Path(os.path.realpath(temp.name))
        (tree / "chaos").mkdir()
        for name in ("ledger.json", "project.yaml", "judges"):
            source = ROOT / "chaos" / name
            (shutil.copytree if source.is_dir() else shutil.copy)(source, tree / "chaos" / name)
        shutil.copytree(ROOT / "chaos/tests/runs/fixture-upload-live", tree / "chaos/runs/fixture-upload-live")
        (tree / "chaos/receipts/fixture-upload-live").mkdir(parents=True)
        receipt = tree / "chaos/receipts/fixture-upload-live/ks-upload-no-fault.json"
        subprocess.run([sys.executable, "-I", "-B", "chaos/judges/core/validity.py", "ks-upload-no-fault", "--evidence",
                        "chaos/runs/fixture-upload-live", "--receipt", str(receipt)], cwd=tree, capture_output=True)
        replay = (sys.executable, str(ROOT / "scripts/chaos-receipt-replay.py"))
        original, project = receipt.read_text(), (tree / "chaos/project.yaml").read_text()

        def rewrite(change):
            data = json.loads(original)
            change(data)
            receipt.write_text(json.dumps(data))

        for case, edit, refused in (
            ("as recorded, at another time by another interpreter",
             lambda: rewrite(lambda data: data["run"].update(judged="2000-01-01T00:00:00Z", interpreter="0")), ()),
            ("outcome edited to broken, detail edited",
             lambda: rewrite(lambda data: data["key"].update(outcome="broken", detail=data["key"]["detail"] + "0")),
             ("differs in key.detail, key.outcome from the receipt",)),
            ("build in capitals, a figure and a note added, the mode removed, out_of_scope empty", lambda: (
                rewrite(lambda data: (data.update(note=1), data["key"].pop("mode"), data["key"].update(
                    figure={"k": 1}, system_build="A" + data["key"]["system_build"][1:]))),
                (tree / "chaos/project.yaml").write_text(project.replace("out_of_scope:", "out_of_scope: []\nx:"))),
             ("not 64 lowercase hexadecimal digits",
              "differs in key.figure, key.mode, key.system_build, note from the receipt", "no out_of_scope list")),
        ):
            with self.subTest(case=case):
                receipt.write_text(original)
                (tree / "chaos/project.yaml").write_text(project)
                edit()
                done = subprocess.run(replay, cwd=tree, capture_output=True, text=True)
                self.assertEqual((done.returncode, len(done.stdout.splitlines())), (1 if refused else 0, len(refused)),
                                 done.stdout)
                for text in refused:
                    self.assertIn(text, done.stdout)
        # A judge that writes no receipt leaves nothing to compare with, which is a refusal.
        spec = importlib.util.spec_from_file_location("chaos_receipt_replay", replay[1])
        assert spec is not None and spec.loader is not None
        module = importlib.util.module_from_spec(spec)
        writes, sys.dont_write_bytecode = sys.dont_write_bytecode, True
        try:
            spec.loader.exec_module(module)
        finally:
            sys.dont_write_bytecode = writes
        lines = module.replay(receipt.relative_to(tree), json.loads(original),
                              {"ks-upload-no-fault": "chaos/judges/core/absent.py ks-upload-no-fault"}, tree / "scratch", {})
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("has no receipt of its judge to compare with", lines[0])
        # A judge that writes the stored receipt and exits with the code of another outcome is refused, and
        # so is a broken receipt whose detail lacks the rule text its row expects of a control.
        stub = ("import shutil, sys\n"
                "shutil.copy('stored.json', sys.argv[sys.argv.index('--receipt') + 1])\n"
                "sys.exit(1)\n")
        broken = json.loads(original)
        broken["key"].update(outcome="broken", detail="caught under the rule text")
        for case, stored, rule, refusal in (
            ("exit 1 beside a held receipt", json.loads(original), None, "its judge exits 1 and writes the outcome 'held'"),
            ("broken with the row's rule text", broken, "the rule text", None),
            ("broken without the row's rule text", broken, "another rule", "holds no rule text"),
            ("broken for a row with no control", broken, None, "holds no rule text"),
        ):
            with self.subTest(case=case):
                scratch = Path(tempfile.mkdtemp(dir=tree))
                (scratch / "stored.json").write_text(json.dumps(stored))
                (scratch / "judge.py").write_text(stub)
                with mock.patch.object(subprocess, "run", wraps=subprocess.run) as started:
                    lines = module.replay(receipt.relative_to(tree), stored,
                                          {"ks-upload-no-fault": "judge.py ks-upload-no-fault"}, scratch,
                                          {"ks-upload-no-fault": rule})
                self.assertEqual(started.call_args.kwargs["timeout"], module.JUDGE_WAIT_S)
                self.assertEqual(len(lines), 1 if refusal else 0, lines)
                if refusal:
                    self.assertIn(refusal, lines[0])
        wait = re.search(r"^JUDGE_WAIT_S = (\d+)$", (ROOT / "chaos/harness/run_scenario.py").read_text(), re.MULTILINE)
        if wait is None:
            self.fail("chaos/harness/run_scenario.py states no JUDGE_WAIT_S")
        self.assertEqual(module.JUDGE_WAIT_S, int(wait.group(1)))


class ArtifactMap(unittest.TestCase):
    SOUND = {
        "maps": [{"kind": "case list", "files": ["verification/*/expected.json"]},
                 {"kind": "harness", "files": ["crates/**/*.rs"], "holds": "^[[:space:]]*#\\[proof\\]"}],
        "records": [{"kind": "record", "files": ["verification/**"]}],
        "tools": [{"kind": "judge", "files": ["scripts/judge-tlc.py"], "judges": ["case list", "harness"]}],
    }
    TREE = {"verification/tlc/expected.json": "{}\n", "scripts/judge-tlc.py": "pass\n",
            "crates/a/src/lib.rs": "fn f() {}\n  #[proof]\nfn g() {}\n", "crates/a/src/plain.rs": "fn h() {}\n"}

    def faults(self, change=None, starts=MappingProxyType({}), **files):
        """Return the faults of `SOUND` after change, in a tree of `TREE` and files, under the table starts."""
        text = json.loads(json.dumps(self.SOUND))
        if change:
            change(text)
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        with tempfile.TemporaryDirectory(prefix="kestrike-artifact-map-") as root:
            subprocess.run(("git", "init", "-q", root), check=True, capture_output=True, env=env)
            for name, content in {**self.TREE, ARTIFACT_MAP: json.dumps(text), **files}.items():
                path = Path(root) / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content, encoding="utf-8")
            subprocess.run(("git", "-C", root, "add", "-A"), check=True, capture_output=True, env=env)
            return artifact_map_faults(root, starts)

    def test_the_artifact_map_fits_the_tree_and_holds_each_checkers_judge_and_declaration(self):
        # CI runs this file on every pull request, so a map that a change leaves stale fails there.
        self.assertEqual(artifact_map_faults(ROOT), [])
        for path in SCAN_DECLARATIONS:
            with self.subTest(scan=path):
                self.assertTrue((ROOT / path).is_file())
        # The check passes a sound map of a small tree and names each fault put into it.
        self.assertEqual(self.faults(), [])
        self.assertEqual(self.faults(**{"crates/a/src/lib.rs": "\t#[proof]\n"}), [])
        scan, judge = {SCAN_DECLARATIONS[0]: "{}\n"}, {"scripts/judge-herd.py": "pass\n"}

        def literal(text):
            text["maps"][0].update(files=["verification/tlc/expected.json"])

        self.assertEqual(self.faults(literal, **scan), [])
        controls = {
            "a pattern that matches no file": (
                lambda text: text["records"][0]["files"].append("tla/*.cfg"), {},
                ('records entry "record"', '"tla/*.cfg" matches no tracked file')),
            "a path whose file left the tree": (
                lambda text: text["tools"].append({"kind": "driver", "files": ["scripts/lane.sh"], "judges": []}),
                {}, ('tools entry "driver"', '"scripts/lane.sh" matches no tracked file')),
            "no line that fits holds": (
                None, {"crates/a/src/lib.rs": "// #[proof]\n"},
                ('maps entry "harness"', "matches no tracked file with a line that fits `holds`")),
            "a judged kind that no entry holds": (
                lambda text: text["tools"][0]["judges"].append("litmus test"), {},
                ('tools entry "judge"', 'judges "litmus test"')),
            "a judged kind of tools": (
                lambda text: text["tools"][0]["judges"].append("judge"), {}, ('judges "judge"',)),
            "a fourth list": (lambda text: text.update(notes=[]), {}, ("one object with a list `maps`",)),
            "no list maps": (lambda text: text.pop("maps"), {}, ("one object with a list `maps`",)),
            "a tool with no list judges": (
                lambda text: text["tools"].append({"kind": "driver", "files": ["scripts/judge-tlc.py"]}), {},
                ('tools entry "driver"', "a list `judges`")),
            "rust_imports that is no boolean": (
                lambda text: text["maps"][1].update(rust_imports="yes"), {}, ('maps entry "harness"',)),
            "a key outside an entry's": (
                lambda text: text["records"][0].update(judges=["case list"]), {}, ('records entry "record"',)),
            "an entry with no pattern": (
                lambda text: text["records"][0].update(files=[]), {}, ('records entry "record"',)),
            "a map that is no JSON": (None, {ARTIFACT_MAP: "{"}, (ARTIFACT_MAP,)),
            "a judge with no entry of tools": (None, judge, ("scripts/judge-herd.py", "`tools`")),
            "a judge whose name holds a dot": (
                None, {"scripts/judge-c11.v2.py": "pass\n"}, ("scripts/judge-c11.v2.py", "`tools`")),
            "a declaration whose directory holds a dot": (
                literal, {"verification/rc11.v2/expected.json": "{}\n"},
                ("verification/rc11.v2/expected.json", "`maps`")),
            "a judge under maps alone": (
                lambda text: text["maps"].append({"kind": "script", "files": ["scripts/judge-herd.py"]}), judge,
                ("scripts/judge-herd.py", "`tools`")),
            "a declaration under records alone": (
                literal, {"verification/rc11/expected.json": "{}\n"},
                ("verification/rc11/expected.json", "`maps`")),
            "a declaration that a tool's pattern takes": (
                lambda text: text["tools"][0]["files"].append("verification/tlc/*.json"), {},
                ("verification/tlc/expected.json", "entries of `tools` and `maps` both match it")),
            "a harness that a tool's pattern takes": (
                lambda text: text["tools"].append(
                    {"kind": "replay", "files": ["crates/**/*.rs"], "holds": "#\\[proof\\]", "judges": []}), {},
                ("crates/a/src/lib.rs", "entries of `tools` and `maps` both match it")),
            "a scan's declaration that a tool's pattern takes": (
                lambda text: (literal(text), text["tools"][0]["files"].append("verification/barriers/*.json")),
                scan, (SCAN_DECLARATIONS[0], "an entry of `tools` matches it")),
            "a scan's declaration under maps": (None, scan, (SCAN_DECLARATIONS[0], "an entry of `maps` matches")),
            "a scan's declaration under no list": (
                lambda text: (literal(text), text.pop("records")), scan,
                (SCAN_DECLARATIONS[0], "no entry of `records` matches")),
        }
        for name, (change, files, parts) in controls.items():
            with self.subTest(control=name):
                found = self.faults(change, **files)
                self.assertEqual(len(found), 1, found)
                for part in parts:
                    self.assertIn(part, found[0])
        # A driver holds each kind of a tool it starts; a kind the table names is a kind of `tools`.

        def driver(*judges):
            return lambda text: text["tools"].append({"kind": "driver", "files": ["scripts/judge-tlc.py"],
                                                      "judges": list(judges)})

        table = {"driver": ("judge",)}
        self.assertEqual(self.faults(driver("harness", "case list"), table), [])
        for name, change, starts, parts in (
                ("a driver short of a kind", driver("harness"), table,
                 ('tools entry "driver"', 'it starts "judge"', 'judges none of "case list"')),
                ("a starter the map lacks", None, table, ("the tools' table", '"driver"')),
                ("a started tool the map lacks", driver("harness", "case list"), {"driver": ("judge", "runner")},
                 ("the tools' table", '"runner"'))):
            with self.subTest(control=name):
                found = self.faults(change, starts)
                self.assertEqual(len(found), 1, found)
                for part in parts:
                    self.assertIn(part, found[0])


class LinkedTemporaryDirectory(unittest.TestCase):
    """The cases that name a path under the temporary directory to Git or to a chaos judge pass where a symbolic
    link leads to that directory."""

    def test_the_cases_that_name_a_temporary_path_to_git_or_a_judge_pass_under_a_linked_temporary_directory(self):
        # Git compares an `includeIf.gitdir` pattern with the resolved path of the Git directory, and a chaos judge
        # refuses a receipt path that passes through a link. A child interpreter runs both cases with TMPDIR set to
        # a link made here, so a path under the temporary directory differs from its resolved path on every host.
        cases = (AgentHooks.test_pre_push_preserves_global_guard_arguments_input_and_failure,
                 ChaosReceiptReplay.test_a_receipt_passes_until_its_outcome_build_or_out_of_scope_list_is_edited)
        with tempfile.TemporaryDirectory(prefix="kestrike-linked-") as top:
            Path(top, "real").mkdir()
            Path(top, "link").symlink_to("real")
            done = subprocess.run(
                (sys.executable, str(ROOT / "scripts/test-agent-hooks.py"), *(case.__qualname__ for case in cases)),
                env={**os.environ, "TMPDIR": str(Path(top, "link"))}, capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)


if __name__ == "__main__":
    unittest.main()
