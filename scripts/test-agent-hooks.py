#!/usr/bin/env python3
"""Exercise Git hooks in disposable repositories without changing this checkout, scan this checkout's head for
what the research-artifact rule keeps out of the tree, and hold this checkout's decision record to the fold of
its entry files and its head, where that is a landing's merge, to the fold of every one of them."""

import ast
import contextlib
import hashlib
import importlib.util
import io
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


def script_module(name, script):
    """Load a script of this checkout as the module name once, writing no bytecode beside it."""
    if name not in sys.modules:
        spec = importlib.util.spec_from_file_location(name, ROOT / script)
        if spec is None or spec.loader is None:
            raise ImportError(f"{script} cannot be loaded")
        module = importlib.util.module_from_spec(spec)
        writes, sys.dont_write_bytecode = sys.dont_write_bytecode, True
        try:
            spec.loader.exec_module(module)
        finally:
            sys.dont_write_bytecode = writes
        sys.modules[name] = module
    return sys.modules[name]


def hook_module():
    """Load scripts/pre-push-checks.py as a module."""
    return script_module("pre_push_checks", "scripts/pre-push-checks.py")


def subject_lists():
    """Load scripts/subject-lists.py as a module."""
    return script_module("subject_lists", "scripts/subject-lists.py")


ARTIFACT_MAP = "verification/artifact-maps.json"
# The keys the map's reader takes under each of its three lists. It refuses a map with any other, a map with no
# list `maps` and a tool with no list `judges`. Under `listed_in` it takes a list of patterns, as under `files`: the
# files of the entry's kind then stand in a list of the repository, an artifact under one of those patterns.
ARTIFACT_MAP_KEYS = {"maps": {"kind", "files", "holds", "listed_in"}, "records": {"kind", "files", "holds"},
                     "tools": {"kind", "files", "holds", "judges"}}
# The barrier scan and the tag comparison read the machine code of a linked test executable, where the map's
# artifacts are proofs, models, harnesses and the lists of what their checkers must reach. Their scripts stand
# under `tools` as judges of catalog records, and their declarations stay records.
SCAN_DECLARATIONS = ("verification/barriers/expected.json", "verification/tag-compare/expected.json")
# A tool that starts each judging command of another tool, or loads it and calls the function that decides its
# verdict, can change every verdict of that tool, so its `judges` holds each kind of the tool it starts. Each row
# names a tool of the map by its kind and the tools it starts so:
# - the workflow starts every lane of `scripts/rust-lane.sh`, the admission, credit, gate and aggregation of
#   `scripts/verify-receipts.py`, `weaken-orderings.py check` and `judge-verus.py reconcile`, and it runs this
#   file, whose `SubjectLists` case calls `faults` of `scripts/subject-lists.py`, the one check of those lists;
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
# - `model-links.py` loads `quint/check.py` for an enrolled Quint model and holds the model's committed traces to
#   their declaration and their model with its `verify_fixtures`;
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
# code scanner of `classify-atomics.py` and `read_source` of `judge-genmc.py` in `weaken-orderings.py`;
# `control_text` of `verify-receipts.py` in `classify-atomics.py`; and the code view and the module walk of
# `verify-receipts.py` in `subject-lists.py`. A load between two files of one entry needs no row.
ARTIFACT_MAP_STARTS = {
    "CI workflow": ("lane driver", "judge", "ordering catalog check", "Verus judge", "subject list check"),
    "lane driver": ("judge", "Verus judge", "Kani judge", "TLC judge", "Quint judge", "RC11 judge", "GenMC judge",
                    "TLC runner", "Quint runner", "test selection judge", "GenMC checker recipe",
                    "model trace replay"),
    "judge": ("Verus judge", "Kani judge", "TLC judge", "Quint judge", "RC11 judge", "GenMC judge",
              "test selection judge", "atomics census check"),
    "TLC judge": ("TLC runner",),
    "Quint judge": ("Quint runner",),
    "selection suite driver": ("model trace replay",),
    "push check driver": ("Verus judge", "model links check"),
    "model links check": ("Quint runner",),
    "ordering catalog check": ("GenMC judge",),
}


def artifact_map_faults(root, starts=MappingProxyType(ARTIFACT_MAP_STARTS)):
    """Return one line for each fault of the artifact map under root; an empty list passes.

    The map's reader is a program outside the repository. It reads a pattern of `files` as a git `glob`
    pathspec and `holds` as a POSIX extended regular expression that one line of the file fits, and hands both to
    `git grep`; so does this check, over the tracked files of root. A fault is a key the reader refuses, a kind
    under a tool's `judges` that no entry of `maps` or `records` holds, a pattern that matches no file, a
    `listed_in` that is no list of patterns, a pattern of `listed_in` that matches no tracked file, a file under
    such a pattern that no entry of `maps` matches (the reader takes a list from among the map's artifacts, so
    it would hold each file of the entry's kind to a list it never reads), a judge
    script (`scripts/judge-*.py`) or the decision fold (`scripts/fold-decisions.py`), which a landing's gate runs
    through this file, that no entry of `tools` matches, a checker's declaration
    (`verification/*/expected.json`) that no entry of `maps` matches, and a declaration of `SCAN_DECLARATIONS`
    that an entry of `maps` takes or that no entry of `records` matches. The reader classes a file that two lists
    match under the first of `tools`, `maps`, `records`, so a file that an entry of `tools` and an entry of `maps`
    both match is a fault too, and so is a scan's declaration that an entry of `tools` matches: the file would
    stand as a tool and as no artifact or record. `starts` maps a tool's kind to the kinds
    of the tools it starts: a kind of `starts` that no entry of `tools` has is a fault, and so is a kind that a
    started tool judges and its starter does not. The check does not compute which files an artifact names, nor
    which tools a tool starts, and it reads no list: `scripts/subject-lists.py` holds each list to its files.
    """
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}

    def patterns(value):
        return isinstance(value, list) and bool(value) and all(isinstance(pattern, str) for pattern in value)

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
    found, files, judged, lists = [], {key: set() for key in ARTIFACT_MAP_KEYS}, {}, []
    for key, entries in text.items():
        for entry in entries:
            label = f"{key} entry {json.dumps(entry.get('kind') if isinstance(entry, dict) else entry)}"
            if not (isinstance(entry, dict) and set(entry) <= ARTIFACT_MAP_KEYS[key]
                    and isinstance(entry.get("kind"), str) and isinstance(entry.get("holds", ""), str)
                    and isinstance(entry.get("judges", [] if key != "tools" else None), list)
                    and patterns(entry.get("files")) and patterns(entry.get("listed_in", [""]))):
                found.append(f"{label}: a `kind`, a list `files`, for a tool a list `judges`, under `listed_in` a "
                             f"list of patterns, and no key outside {sorted(ARTIFACT_MAP_KEYS[key])} are required")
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
            lists += [(label, pattern) for pattern in entry.get("listed_in", [])]
    for label, pattern in lists:
        hits = listed("ls-files", "-z", "--", f":(glob){pattern}")
        if not hits:
            found.append(f"{label}: the pattern {json.dumps(pattern)} of `listed_in` matches no tracked file")
        found += [f"{label}: `listed_in` takes {path}, which no entry of `maps` matches, and the reader reads a "
                  "list among the map's artifacts" for path in sorted(hits - files["maps"])]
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
    for key, pattern in (("tools", "scripts/judge-*.py"), ("tools", "scripts/fold-decisions.py"),
                         ("maps", "verification/*/expected.json")):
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

    def push(self, local, remote=ZERO, *more, cwd=None, to="origin", ref="refs/heads/x", **status):
        env = dict(self.env, **{f"STUB_{k.upper()}": str(v) for k, v in status.items()})
        lines = [(local, remote), *zip(more[::2], more[1::2])]
        return subprocess.run(
            ("bash", str(ROOT / ".githooks/pre-push"), to, "url"), cwd=cwd or self.repo, env=env,
            text=True, capture_output=True,
            input="".join(f"refs/heads/x {a} {ref} {b}\n" for a, b in lines),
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
            ("quint/check.py", [*selection, *both]),
            ("quint/family_check.py", []),
            ("crates/traces/a.itf.json", []),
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

    def test_an_enrolled_quint_model_makes_its_directory_and_every_trace_links_inputs(self):
        """The check reads the traces the Quint runner declares for an enrolled Quint model, and the runner loads
        its family files from `quint/`; a registry of TLA+ models alone leaves those paths out, as the case above
        shows."""
        check = ["model-links.py check"]
        self.links()
        registry = json.loads((self.repo / "verification/models/links.json").read_text())
        registry["models"].append({"path": "quint/m.qnt", "kinds": ["action"]})
        base = self.commit({"verification/models/links.json": json.dumps(registry), "quint/m.qnt": "m\n"})
        for path, expected in (
            ("quint/m.qnt", check),
            ("quint/family_check.py", check),
            ("crates/traces/a.itf.json", check),
            ("crates/traces/a.json", []),
            ("docs/quint/family_check.py", []),
            ("tla/Other.tla", []),
            ("crates/plain.rs", []),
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

    RECORD = "# Decisions\n\n- 2026-12-01 10:00. A standing ruling.\n"
    BY_HAND = "- 2026-12-04 09:30. A ruling appended by hand.\n"

    def record_on_main(self):
        """Commit a decision record and make that commit the clone's `origin/main`."""
        landed = self.commit({"docs/DECISIONS.md": self.RECORD})
        self.git("update-ref", "refs/remotes/origin/main", landed)
        return landed

    def test_a_pushed_head_that_edits_the_decision_record_fails_the_push_and_the_checks_still_run(self):
        landed = self.record_on_main()
        head = self.commit({"docs/DECISIONS.md": self.RECORD + self.BY_HAND,
                            "scripts/test-inventory.json": '{"rows": []}'})
        result = self.push(head, landed)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("refuses docs/DECISIONS.md: the head changes the record at line 4; a head adds its entry as a "
                      "file docs/decisions/YYYY-MM-DD-HHMM-<slug>.md and leaves the record as main holds it\n",
                      result.stderr)
        self.assertIn(f"failed: scripts/fold-decisions.py --base {landed} --head {head}", result.stderr)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])

    def test_a_pushed_head_that_adds_an_entry_file_passes_the_push_and_is_held_once(self):
        landed = self.record_on_main()
        head = self.commit({"docs/decisions/2026-12-04-0930-a-ruling.md": "A ruling. Reason: one.\n"})
        result = self.push(head, landed, head, landed)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr.count(f"pre-push: {head[:12]}: fold-decisions.py --base {landed[:12]}\n"), 1,
                         result.stderr)
        self.assertIn(f"fold-decisions: {head[:12]} adds 1 entry file to the 0 of its base and leaves the record as it "
                      "is\n", result.stderr)

    def test_a_head_is_held_to_the_record_of_its_merge_base_with_main_whatever_the_remote_branch_holds(self):
        landed = self.record_on_main()
        edited = self.commit({"docs/DECISIONS.md": self.RECORD + self.BY_HAND})
        head = self.commit({"crates/plain.rs": "edited\n"})
        result = self.push(head, edited)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(f"failed: scripts/fold-decisions.py --base {landed} --head {head}", result.stderr)

    def test_a_head_on_a_newer_main_than_the_clone_fetched_is_refused_until_a_fetch_moves_the_ref(self):
        landed = self.record_on_main()
        newer = self.commit({"docs/DECISIONS.md": self.RECORD + self.BY_HAND})
        head = self.commit({"docs/decisions/2026-12-04-0930-a-ruling.md": "A ruling. Reason: one.\n"})
        result = self.push(head)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(f"failed: scripts/fold-decisions.py --base {landed} --head {head}", result.stderr)
        self.git("update-ref", "refs/remotes/origin/main", newer)
        result = self.push(head)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"pre-push: {head[:12]}: fold-decisions.py --base {newer[:12]}\n", result.stderr)

    def test_a_push_to_the_main_branch_is_a_landing_and_is_not_held_as_a_head(self):
        landed = self.record_on_main()
        folded = self.commit({"docs/DECISIONS.md": self.RECORD + self.BY_HAND})
        result = self.push(folded, landed, ref="refs/heads/main")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("fold-decisions", result.stderr)
        for ref in ("refs/heads/x", "refs/heads/main-2", "refs/tags/main"):
            with self.subTest(ref=ref):
                result = self.push(folded, landed, ref=ref)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn(f"failed: scripts/fold-decisions.py --base {landed} --head {folded}", result.stderr)

    def test_a_tip_with_no_merge_base_with_main_is_not_held_to_the_decision_record(self):
        self.record_on_main()
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        head = self.commit({"docs/DECISIONS.md": self.RECORD + self.BY_HAND})
        result = self.push(head)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"pre-push: {head[:12]}: no merge base with origin/main; decision-record check skipped\n",
                      result.stderr)
        self.assertNotIn("fold-decisions", result.stderr)

    def test_a_pushed_tip_that_holds_a_bench_target_fails_the_push_and_the_checks_still_run(self):
        manifest = '[package]\nname = "demo"\n\n[[bench]]\nname = "paths"\npath = "src/bench.rs"\nharness = false\n'
        head = self.commit({"crates/demo/Cargo.toml": manifest, "scripts/test-inventory.json": '{"rows": []}'})
        result = self.push(head, self.base)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("refuses bench-target:crates/demo/Cargo.toml paths\n", result.stderr)
        self.assertIn(f"failed: scripts/scan-research-artifacts.py --head {head}", result.stderr)
        self.assertNotIn("failed: scripts/scan-weakened-tests.py", result.stderr)
        self.assertEqual(self.ran(), ["test-select-tests.py", "verify-receipts.py admit"])
        self.assertLess(result.stderr.index(f"pre-push: {head[:12]}: scan-research-artifacts.py"),
                        result.stderr.index(f"pre-push: {head[:12]}: python3 scripts/test-select-tests.py"))

    def test_a_tip_the_artifact_rule_allows_passes_the_push(self):
        manifest = ('[package]\nname = "demo"\n\n[lib]\nbench = false\n\n[[test]]\nname = "worker"\n'
                    'path = "src/worker.rs"\nharness = false\n')
        head = self.commit({"crates/demo/Cargo.toml": manifest, "crates/demo/src/workbench.rs": "\n",
                            "crates/demo/src/benches.rs": "\n", "docs/profile.data": "\n"})
        result = self.push(head, self.base)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"pre-push: {head[:12]}: scan-research-artifacts.py", result.stderr)
        self.assertNotIn("refuses", result.stderr)
        self.assertEqual(self.ran(), [])

    def test_a_tip_without_a_comparison_base_is_scanned_for_research_artifacts(self):
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        head = self.commit({"crates/demo/benches/hot.rs": "fn main() {}\n"})
        result = self.push(head)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("refuses benches-path:crates/demo/benches/hot.rs lies under a benches directory\n",
                      result.stderr)
        self.assertIn(f"failed: scripts/scan-research-artifacts.py --head {head}", result.stderr)
        self.assertEqual(self.ran(), [
            "test-select-tests.py", "verify-receipts.py admit", "judge-verus.py reconcile",
        ])

    def test_a_profiler_s_output_the_push_did_not_add_is_refused_in_the_pushed_tip_s_tree(self):
        held = self.commit({"perf.data": "\n"})
        head = self.commit({"crates/plain.rs": "edited\n"})
        result = self.push(head, held)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("refuses profile-output:perf.data is named as perf data\n", result.stderr)
        self.assertIn(f"failed: scripts/scan-research-artifacts.py --head {head}", result.stderr)
        self.assertEqual(self.ran(), [])

    def test_each_pushed_tip_is_scanned_for_research_artifacts_and_the_checkout_is_not(self):
        planted = self.commit({"a.folded": "\n"})
        self.git("checkout", "-q", "--detach", self.base)
        clean = self.commit({"crates/plain.rs": "edited\n"})
        result = self.push(clean, self.base, planted, self.base)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("refuses profile-output:a.folded is named as folded stacks\n", result.stderr)
        self.assertIn(f"failed: scripts/scan-research-artifacts.py --head {planted}", result.stderr)
        self.assertNotIn(f"failed: scripts/scan-research-artifacts.py --head {clean}", result.stderr)
        self.assertEqual(self.push(clean, self.base).returncode, 0)
        self.git("checkout", "-q", "--detach", planted)
        self.assertEqual(self.push(clean, self.base).returncode, 0)

    def test_a_pushed_commit_with_a_research_artifact_fails_a_push_whose_tip_removed_it(self):
        planted = self.commit({"perf.data": "\n", "crates/demo/benches/hot.rs": "fn main() {}\n"})
        self.git("rm", "-q", "--", "perf.data", "crates/demo/benches/hot.rs")
        head = self.commit({"crates/plain.rs": "edited\n"})
        result = self.push(head, self.base)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("refuses profile-output:perf.data is named as perf data\n", result.stderr)
        self.assertIn("refuses benches-path:crates/demo/benches/hot.rs lies under a benches directory\n",
                      result.stderr)
        self.assertIn(f"failed: scripts/scan-research-artifacts.py --head {planted}", result.stderr)
        self.assertNotIn(f"failed: scripts/scan-research-artifacts.py --head {head}", result.stderr)
        self.assertEqual(self.ran(), [])

    def test_a_commit_the_destination_or_main_holds_is_not_scanned_again(self):
        planted = self.commit({"perf.data": "\n"})
        self.git("rm", "-q", "--", "perf.data")
        removed = self.commit({"crates/plain.rs": "edited\n"})
        head = self.commit({"crates/plain.rs": "edited twice\n"})
        for held in ("the pushed ref", "a remote-tracking ref", "origin/main"):
            with self.subTest(held=held):
                if held == "a remote-tracking ref":
                    self.git("update-ref", "refs/remotes/origin/other", removed)
                if held == "origin/main":
                    self.git("update-ref", "-d", "refs/remotes/origin/other")
                    self.git("update-ref", "refs/remotes/origin/main", removed)
                    self.git("update-ref", "refs/remotes/fork/old", self.base)
                # The last push goes to a remote whose one ref holds the base alone, so `origin/main` bounds it.
                result = self.push(head, removed if held == "the pushed ref" else ZERO,
                                   to="fork" if held == "origin/main" else "origin")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn(f"pre-push: {head[:12]}: scan-research-artifacts.py", result.stderr)
                self.assertNotIn(planted[:12], result.stderr)
                self.assertNotIn(removed[:12], result.stderr.replace(f"--base {removed[:12]}", ""))

    def test_a_push_to_a_destination_whose_name_selects_no_ref_scans_the_tip_alone_without_main(self):
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        self.git("config", "remote.team.url", "elsewhere")
        self.git("config", "remote.team/fork.url", "elsewhere")
        planted = self.commit({"perf.data": "\n"})
        self.git("rm", "-q", "--", "perf.data")
        head = self.commit({"crates/plain.rs": "edited\n"})
        for to in ("team/fork", "https://[2001:db8::1]/blotter.git"):
            with self.subTest(to=to):
                result = self.push(head, to=to)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stderr.count("scan-research-artifacts.py"), 1, result.stderr)
                self.assertIn(f"pre-push: {head[:12]}: scan-research-artifacts.py", result.stderr)
                self.assertNotIn(planted[:12], result.stderr)
                self.log.unlink(missing_ok=True)

    def test_a_ref_at_a_commit_main_or_the_destination_holds_is_pushed_unscanned(self):
        old = self.commit({"perf.data": "\n", "crates/demo/benches/hot.rs": "fn main() {}\n"})
        self.git("rm", "-q", "--", "perf.data", "crates/demo/benches/hot.rs")
        main = self.commit({"crates/plain.rs": "edited\n"})
        self.git("update-ref", "refs/remotes/origin/main", main)
        for held in ("origin/main", "a remote-tracking ref"):
            with self.subTest(held=held):
                if held == "a remote-tracking ref":
                    self.git("update-ref", "refs/remotes/origin/main", self.base)
                    self.git("update-ref", "refs/remotes/origin/release", main)
                result = self.push(old)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertNotIn("scan-research-artifacts.py", result.stderr)

    def test_a_merged_side_branch_with_a_research_artifact_fails_the_push(self):
        planted = self.commit({"crates/demo/benches/hot.rs": "fn main() {}\n"})
        self.git("rm", "-q", "--", "crates/demo/benches/hot.rs")
        side = self.commit({"crates/v.rs": "edited\n"})
        self.git("checkout", "-q", "--detach", self.base)
        self.commit({"crates/plain.rs": "edited\n"})
        self.git("merge", "-q", "--no-ff", "-m", "merge", side)
        head = self.git("rev-parse", "HEAD")
        result = self.push(head, self.base)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(result.stderr.count("failed: scripts/scan-research-artifacts.py"), 1, result.stderr)
        self.assertIn(f"failed: scripts/scan-research-artifacts.py --head {planted}", result.stderr)

    def test_a_clone_that_knows_no_commit_of_the_destination_or_of_main_scans_the_tip_alone(self):
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        planted = self.commit({"perf.data": "\n"})
        self.git("rm", "-q", "--", "perf.data")
        head = self.commit({"crates/plain.rs": "edited\n"})
        result = self.push(head)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr.count("scan-research-artifacts.py"), 1, result.stderr)
        self.assertIn(f"pre-push: {head[:12]}: scan-research-artifacts.py", result.stderr)
        self.assertNotIn(planted[:12], result.stderr)

    def test_a_tip_the_artifact_scan_cannot_judge_fails_the_push(self):
        head = self.commit({"crates/demo/Cargo.toml": "[package\n"})
        result = self.push(head, self.base)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("scan-research-artifacts: crates/demo/Cargo.toml is not TOML", result.stderr)
        self.assertIn(f"failed: scripts/scan-research-artifacts.py --head {head}", result.stderr)
        self.assertEqual(self.ran(), [])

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


class ResearchArtifactScan(unittest.TestCase):
    """The research-artifact scan over disposable Git repositories and over this checkout's head.

    Each refusing clause of the scan has a tree that it alone refuses, and each has a near miss that passes.
    """

    SCANNER = ROOT / "scripts/scan-research-artifacts.py"
    ADMISSIONS = "verification/end-to-end-benchmarks.json"
    PACKAGE = '[package]\nname = "demo"\nversion = "0.1.0"\n'
    # A manifest the rule allows: a test target without the harness, and a library and a binary that turn their own
    # bench target off.
    ALLOWED = (PACKAGE + '\n[lib]\nbench = false\n\n[[bin]]\nname = "demo"\nbench = false\n'
               '\n[[test]]\nname = "worker"\npath = "src/worker.rs"\nharness = false\n')
    BENCH = PACKAGE + '\n[[bench]]\nname = "paths"\npath = "src/bench.rs"\nharness = false\n'
    HINT = ("AGENTS.md states the rule under \"What gets committed\", and verification/end-to-end-benchmarks.json "
            "admits an end-to-end benchmark by name with its reason\n")
    # The names each row of the scan's `PROFILE_OUTPUT` matches, with the kind the row reports; no other row matches
    # a name of this list.
    PROFILES = (
        ("perf.data", "perf data"), ("perf.data.old", "perf data"),
        ("flamegraph.svg", "a flame graph"), ("serve-flamegraph.svg", "a flame graph"),
        ("out.folded", "folded stacks"), ("perf.script.folded", "folded stacks"),
        ("callgrind.out", "Callgrind output"), ("callgrind.out.4242", "Callgrind output"),
        ("cachegrind.out", "Cachegrind output"), ("cachegrind.out.4242", "Cachegrind output"),
        ("massif.out", "Massif output"), ("massif.out.4242", "Massif output"),
        ("dhat-heap.json", "DHAT output"), ("dhat.out", "DHAT output"), ("dhat.out.4242", "DHAT output"),
        ("heaptrack.serve.4242.gz", "a heaptrack record"), ("heaptrack.serve.4242.zst", "a heaptrack record"),
        ("default.profraw", "an LLVM profile"), ("merged.profdata", "an LLVM profile"),
    )
    # Names beside the rows that no row matches.
    NEAR_MISSES = (
        "perf.database", "perf.data.md", "perf_data", "xperf.data", "flamegraph.rs", "flamegraph.svg.md",
        "folded", "folded.txt", "unfolded.txt", "callgrind.rs", "callgrind.output", "xcallgrind.out",
        "cachegrind.rs", "cachegrind.output", "massif.rs", "massif.output", "dhat-heap.json.md", "dhat-heap.jsonl",
        "dhat.output", "heaptrack.rs", "heaptrack.serve.4242", "heaptrack.gz", "profraw", "profdata.rs",
        "profile.rs", "profiles.json",
    )

    def admitted(self, *entries):
        """Return the admissions file's text for entries of (manifest, name, reason) and of (path, reason)."""
        keys = {3: ("manifest", "name", "reason"), 2: ("path", "reason")}
        return json.dumps({"admitted": [dict(zip(keys[len(entry)], entry)) for entry in entries]})

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-artifacts-")
        self.addCleanup(self.temp.cleanup)
        self.repo = Path(self.temp.name) / "repo"
        self.repo.mkdir()
        self.env = {k: v for k, v in os.environ.items() if not k.startswith(("GIT_", "GITHUB_"))}
        self.env.update(
            GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=str(Path(self.temp.name) / "global"),
            GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.com",
            GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.com",
        )
        self.git("init", "-q", "-b", "main")
        self.base = self.commit({"Cargo.toml": '[workspace]\nmembers = ["crates/*"]\n',
                                 "crates/demo/Cargo.toml": self.ALLOWED, "crates/demo/src/lib.rs": "\n"})

    def git(self, *args):
        return subprocess.run(("git", *args), cwd=self.repo, env=self.env, text=True,
                              capture_output=True, check=True).stdout.strip()

    def write(self, name, content):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(content, bytes):
            path.write_bytes(content)
        else:
            path.write_text(content)

    def commit(self, files, message="change"):
        for name, content in files.items():
            self.write(name, content)
            self.git("add", "--", name)
        self.git("commit", "-q", "-m", message)
        return self.git("rev-parse", "HEAD")

    def scan(self, *args, cwd=None):
        return subprocess.run((sys.executable, str(self.SCANNER), *args), cwd=cwd or self.repo, env=self.env,
                              text=True, capture_output=True)

    def refused(self, *lines):
        """Assert the scan of `HEAD` refuses with exactly lines on stdout, in order, and the hint on stderr."""
        result = self.scan()
        self.assertEqual((result.returncode, result.stdout), (1, "".join(f"refuses {line}\n" for line in lines)),
                         result.stderr)
        head = self.git("rev-parse", "HEAD")
        self.assertEqual(result.stderr, f"scan-research-artifacts: {head[:12]} holds {len(lines)} refused; {self.HINT}")

    def passes(self):
        result = self.scan()
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, "", ""))

    def unjudged(self, message):
        """Assert the scan of `HEAD` gives no verdict: status 2, nothing on stdout and message on stderr."""
        result = self.scan()
        self.assertEqual((result.returncode, result.stdout), (2, ""), result.stderr)
        self.assertIn(message, result.stderr)

    def test_a_tree_the_rule_allows_passes(self):
        self.commit({
            "crates/demo/src/worker.rs": "fn main() {}\n", "crates/demo/src/workbench.rs": "\n",
            "crates/demo/src/benches.rs": "\n", "crates/demo/benches": "a file, not a directory\n",
            "crates/demo/tests/bench.rs": "struct Bench;\n", "docs/benches.md/notes": "\n",
            "crates/demo/src/quoted.rs": 'const PATH: &str = "crates/demo/benches/bench.rs";\n',
            "docs/Cargo.toml.md": "[[bench]]\nname = \"in prose\"\n",
            "crates/demo/fixtures/manifest.toml": "[[bench]]\nname = \"fixture\"\n",
            "crates/demo/fixtures/NotCargo.toml": "[[bench]]\nname = \"another name\"\n",
        })
        self.passes()

    def test_a_planted_bench_target_is_refused(self):
        self.commit({"crates/demo/Cargo.toml": self.BENCH})
        self.refused("bench-target:crates/demo/Cargo.toml paths")

    def test_every_manifest_of_the_tree_is_read(self):
        self.commit({"Cargo.toml": '[workspace]\n\n[[bench]]\nname = "root"\n',
                     "tools/own/workspace/Cargo.toml": self.PACKAGE + '\n[workspace]\n\n[[bench]]\nname = "nested"\n'})
        self.refused("bench-target:Cargo.toml root", "bench-target:tools/own/workspace/Cargo.toml nested")

    def test_an_inline_array_and_a_lone_table_declare_bench_targets_too(self):
        self.commit({"crates/demo/Cargo.toml": 'bench = [{ name = "first" }, { name = "second" }]\n' + self.PACKAGE})
        self.refused("bench-target:crates/demo/Cargo.toml first", "bench-target:crates/demo/Cargo.toml second")
        self.commit({"crates/demo/Cargo.toml": self.PACKAGE + '\n[bench]\nname = "lone"\n'})
        self.refused("bench-target:crates/demo/Cargo.toml lone")
        self.commit({"crates/demo/Cargo.toml": "bench = true\n" + self.PACKAGE})
        self.refused("bench-target:crates/demo/Cargo.toml (unnamed)")

    def test_a_bench_target_without_a_name_is_refused_unnamed(self):
        manifest = self.PACKAGE + '\n[[bench]]\npath = "src/bench.rs"\n\n[[bench]]\nname = 7\n'
        self.commit({"crates/demo/Cargo.toml": manifest})
        self.refused("bench-target:crates/demo/Cargo.toml (unnamed)", "bench-target:crates/demo/Cargo.toml (unnamed)")

    def test_a_name_that_holds_a_line_break_prints_quoted_on_one_line(self):
        self.commit({"crates/demo/Cargo.toml": self.PACKAGE + '\n[[bench]]\nname = "a\\nrefuses forged:line"\n'})
        self.refused("bench-target:crates/demo/Cargo.toml 'a\\nrefuses forged:line'")

    def test_a_path_under_a_benches_directory_is_refused(self):
        self.commit({"crates/demo/benches/hot.rs": "fn main() {}\n", "crates/demo/benches/hot/baseline.tsv": "1\n",
                     "docs/benches/notes.md": "\n"})
        self.refused("benches-path:crates/demo/benches/hot.rs lies under a benches directory",
                     "benches-path:crates/demo/benches/hot/baseline.tsv lies under a benches directory",
                     "benches-path:docs/benches/notes.md lies under a benches directory")

    def test_each_profiler_output_name_is_refused_with_its_kind(self):
        for name, kind in self.PROFILES:
            with self.subTest(name=name):
                self.git("checkout", "-q", "--detach", self.base)
                self.commit({f"crates/demo/{name}": "\n"})
                self.refused(f"profile-output:crates/demo/{name} is named as {kind}")
        self.git("checkout", "-q", "--detach", self.base)
        self.commit({"perf.data": "\n"})
        self.refused("profile-output:perf.data is named as perf data")

    def test_a_name_beside_a_profiler_s_passes(self):
        self.commit({f"crates/demo/{name}": "\n" for name in self.NEAR_MISSES})
        self.commit({f"{name}/kept.txt": "\n" for name, _ in self.PROFILES})
        self.passes()

    def test_refusals_print_sorted_and_one_file_can_be_refused_twice(self):
        self.commit({"crates/demo/Cargo.toml": self.BENCH, "crates/demo/benches/perf.data": "\n", "a.folded": "\n"})
        self.refused("bench-target:crates/demo/Cargo.toml paths",
                     "benches-path:crates/demo/benches/perf.data lies under a benches directory",
                     "profile-output:a.folded is named as folded stacks",
                     "profile-output:crates/demo/benches/perf.data is named as perf data")

    def test_the_head_s_tree_is_judged_and_not_the_worktree_or_the_index(self):
        planted = self.commit({"crates/demo/Cargo.toml": self.BENCH})
        self.commit({"crates/demo/Cargo.toml": self.ALLOWED})
        self.write("crates/demo/benches/hot.rs", "fn main() {}\n")
        self.write("staged.folded", "\n")
        self.git("add", "--", "staged.folded")
        self.passes()
        result = self.scan("--head", planted)
        self.assertEqual((result.returncode, result.stdout),
                         (1, "refuses bench-target:crates/demo/Cargo.toml paths\n"), result.stderr)
        self.assertIn(f"scan-research-artifacts: {planted[:12]} holds 1 refused", result.stderr)

    def test_the_whole_tree_is_judged_from_a_directory_inside_the_checkout(self):
        self.commit({"a.folded": "\n", "docs/benches/notes.md": "\n"})
        result = self.scan(cwd=self.repo / "crates/demo")
        self.assertEqual((result.returncode, result.stdout),
                         (1, "refuses benches-path:docs/benches/notes.md lies under a benches directory\n"
                             "refuses profile-output:a.folded is named as folded stacks\n"), result.stderr)

    def test_a_replaced_head_is_judged_by_its_own_tree(self):
        planted = self.commit({"crates/demo/Cargo.toml": self.BENCH})
        self.git("replace", planted, self.base)
        self.refused("bench-target:crates/demo/Cargo.toml paths")

    def test_an_admitted_end_to_end_benchmark_passes_and_the_same_tree_without_its_admission_is_refused(self):
        tree = {"crates/demo/Cargo.toml": self.PACKAGE + '\n[[bench]]\nname = "serve"\nharness = false\n',
                "crates/demo/benches/serve.rs": "fn main() {}\n", "crates/demo/benches/serve/load.rs": "\n"}
        self.commit({**tree, self.ADMISSIONS: self.admitted(("crates/demo/Cargo.toml", "serve", "drives a whole GET"))})
        self.passes()
        self.commit({self.ADMISSIONS: self.admitted()})
        self.refused("bench-target:crates/demo/Cargo.toml serve",
                     "benches-path:crates/demo/benches/serve.rs lies under a benches directory",
                     "benches-path:crates/demo/benches/serve/load.rs lies under a benches directory")
        self.git("rm", "-q", "--", self.ADMISSIONS)
        self.git("commit", "-q", "-m", "no admissions file")
        self.refused("bench-target:crates/demo/Cargo.toml serve",
                     "benches-path:crates/demo/benches/serve.rs lies under a benches directory",
                     "benches-path:crates/demo/benches/serve/load.rs lies under a benches directory")

    def test_an_admission_admits_its_own_target_and_paths_alone(self):
        self.commit({
            "crates/demo/Cargo.toml": self.PACKAGE + '\n[[bench]]\nname = "serve"\n\n[[bench]]\nname = "hot"\n',
            "crates/other/Cargo.toml": self.PACKAGE + '\n[[bench]]\nname = "serve"\n',
            "crates/demo/benches/serve.rs": "\n", "crates/demo/benches/server.rs": "\n",
            "crates/demo/benches/serve.tsv": "\n", "crates/demo/benches/served/x.rs": "\n",
            "crates/other/benches/serve.rs": "\n", "crates/demo/nested/benches/serve.rs": "\n",
            "crates/demo/benches/serve/perf.data": "\n",
            self.ADMISSIONS: self.admitted(("crates/demo/Cargo.toml", "serve", "drives a whole GET")),
        })
        self.refused("bench-target:crates/demo/Cargo.toml hot",
                     "bench-target:crates/other/Cargo.toml serve",
                     "benches-path:crates/demo/benches/serve.tsv lies under a benches directory",
                     "benches-path:crates/demo/benches/served/x.rs lies under a benches directory",
                     "benches-path:crates/demo/benches/server.rs lies under a benches directory",
                     "benches-path:crates/demo/nested/benches/serve.rs lies under a benches directory",
                     "benches-path:crates/other/benches/serve.rs lies under a benches directory",
                     "profile-output:crates/demo/benches/serve/perf.data is named as perf data")

    def test_an_admission_of_the_root_manifest_covers_the_root_s_benches(self):
        self.commit({"benches/serve.rs": "\n", "Cargo.toml": self.PACKAGE + '\n[workspace]\nmembers = ["crates/*"]\n',
                     self.ADMISSIONS: self.admitted(("Cargo.toml", "serve", "drives a whole GET"))})
        self.passes()

    def test_an_admission_that_admits_nothing_is_refused(self):
        self.commit({self.ADMISSIONS: self.admitted(("crates/demo/Cargo.toml", "serve", "drives a whole GET"),
                                          ("crates/gone/Cargo.toml", "old", "its crate left"))})
        self.refused("stale-admission:crates/demo/Cargo.toml serve admits no bench target and no path",
                     "stale-admission:crates/gone/Cargo.toml old admits no bench target and no path")
        self.commit({"crates/demo/benches/serve/load.rs": "\n"})
        self.refused("stale-admission:crates/gone/Cargo.toml old admits no bench target and no path")
        self.commit({"crates/gone/Cargo.toml": self.PACKAGE + '\n[[bench]]\nname = "old"\npath = "src/old.rs"\n'})
        self.passes()

    def test_an_admission_whose_manifest_the_tree_lacks_admits_no_path(self):
        self.commit({"pkg/benches/foo.rs": "fn main() {}\n", "pkg/benches/foo/load.rs": "\n",
                     self.ADMISSIONS: self.admitted(("pkg/Cargo.toml", "foo", "drives a whole GET"))})
        self.refused("benches-path:pkg/benches/foo.rs lies under a benches directory",
                     "benches-path:pkg/benches/foo/load.rs lies under a benches directory",
                     "stale-admission:pkg/Cargo.toml foo admits no bench target and no path")
        self.commit({"pkg/Cargo.toml": self.PACKAGE})
        self.passes()

    def test_a_manifest_or_an_admissions_file_that_is_a_link_gives_no_verdict(self):
        entry = self.admitted(("pkg/Cargo.toml", "foo", "drives a whole GET"))
        self.commit({"pkg/benches/foo.rs": "fn main() {}\n", self.ADMISSIONS: entry})
        (self.repo / "pkg/Cargo.toml").symlink_to("x=1")
        self.git("add", "--", "pkg/Cargo.toml")
        self.git("commit", "-q", "-m", "a manifest that is a link whose text is TOML")
        self.unjudged("scan-research-artifacts: pkg/Cargo.toml is a link or a submodule, and no regular file")
        self.git("rm", "-q", "--", "pkg/Cargo.toml", self.ADMISSIONS)
        self.write("elsewhere.json", entry)
        (self.repo / self.ADMISSIONS).parent.mkdir(exist_ok=True)
        (self.repo / self.ADMISSIONS).symlink_to('{"admitted": []}')
        self.git("add", "--", self.ADMISSIONS, "elsewhere.json")
        self.git("commit", "-q", "-m", "an admissions file that is a link whose text is JSON")
        self.unjudged(f"scan-research-artifacts: {self.ADMISSIONS} is a link or a submodule, and no regular file")

    def test_an_entry_admits_no_path_that_is_a_link(self):
        self.commit({"pkg/Cargo.toml": self.PACKAGE, "pkg/benches/foo/load.rs": "\n", "tools/bench/run.sh": "\n",
                     self.ADMISSIONS: self.admitted(("pkg/Cargo.toml", "foo", "drives a whole GET"),
                                                    ("tools/bench/", "starts the whole GET"))})
        self.passes()
        for name in ("pkg/benches/foo.rs", "tools/bench/outside.rs"):
            (self.repo / name).symlink_to("/outside/bench.rs")
            self.git("add", "--", name)
        self.git("commit", "-q", "-m", "links under the admitted paths")
        self.refused("bench-path:tools/bench/outside.rs has a component named bench",
                     "benches-path:pkg/benches/foo.rs lies under a benches directory")
        self.git("rm", "-q", "--", "pkg/benches/foo/load.rs", "tools/bench/run.sh")
        self.git("commit", "-q", "-m", "the links alone")
        self.refused("bench-path:tools/bench/outside.rs has a component named bench",
                     "benches-path:pkg/benches/foo.rs lies under a benches directory",
                     "stale-admission:pkg/Cargo.toml foo admits no bench target and no path",
                     "stale-admission:tools/bench/ admits no path the scan refuses")

    def test_a_target_entry_admits_no_path_that_cargo_builds_no_target_from(self):
        entry = self.admitted(("pkg/Cargo.toml", "foo", "drives a whole GET"))
        refused = ("benches-path:pkg/benches/foo.rs lies under a benches directory",
                   "stale-admission:pkg/Cargo.toml foo admits no bench target and no path")
        self.commit({"pkg/benches/foo.rs": "fn main() {}\n", self.ADMISSIONS: entry,
                     "pkg/Cargo.toml": '[workspace]\nmembers = ["crates/*"]\n'})
        self.refused(*refused)
        self.commit({"pkg/Cargo.toml": self.PACKAGE + "autobenches = false\n"})
        self.refused(*refused)
        self.commit({"pkg/Cargo.toml": self.PACKAGE + 'autobenches = false\n\n[[bench]]\nname = "other"\n'})
        self.refused("bench-target:pkg/Cargo.toml other", *refused)
        self.commit({"pkg/Cargo.toml": self.PACKAGE + 'autobenches = false\n\n[[bench]]\nname = "foo"\n'})
        self.passes()
        self.commit({"pkg/Cargo.toml": self.PACKAGE + "autobenches = true\n"})
        self.passes()
        # A declared target that names another source is built from that source, and Cargo then builds nothing
        # from the file of its name under `benches/`.
        self.commit({"pkg/Cargo.toml": self.PACKAGE + '\n[[bench]]\nname = "foo"\npath = "src/e2e.rs"\n',
                     "pkg/src/e2e.rs": "fn main() {}\n"})
        self.refused(refused[0])
        self.commit({"pkg/Cargo.toml": self.PACKAGE + '\n[[bench]]\nname = "foo"\npath = "benches/foo.rs"\n',
                     "pkg/benches/foo/load.rs": "\n"})
        self.passes()
        # A target built from a file of its directory leaves the file of its name unbuilt, and a source that
        # climbs out of that directory is no file of it.
        self.commit({"pkg/Cargo.toml": self.PACKAGE + '\n[[bench]]\nname = "foo"\npath = "benches/foo/main.rs"\n',
                     "pkg/benches/foo/main.rs": "fn main() {}\n"})
        self.refused(refused[0])
        self.commit({"pkg/Cargo.toml": self.PACKAGE + '\n[[bench]]\nname = "foo"\npath = "benches/foo/../../src/e2e.rs"\n'})
        self.refused(refused[0], "benches-path:pkg/benches/foo/load.rs lies under a benches directory",
                     "benches-path:pkg/benches/foo/main.rs lies under a benches directory")
        self.git("rm", "-q", "--", "pkg/benches/foo.rs")
        self.commit({"pkg/Cargo.toml": self.PACKAGE + '\n[[bench]]\nname = "foo"\npath = "benches/foo/main.rs"\n'})
        self.passes()

    def test_a_path_with_a_component_named_bench_or_benchmarks_is_refused(self):
        self.commit({"crates/demo/src/bench/mod.rs": "\n", "crates/demo/src/bench/baseline.tsv": "1\n",
                     "tools/benchmarks/run.sh": "\n", "scripts/bench": "\n", "docs/benchmarks": "\n"})
        self.refused("bench-path:crates/demo/src/bench/baseline.tsv has a component named bench",
                     "bench-path:crates/demo/src/bench/mod.rs has a component named bench",
                     "bench-path:docs/benchmarks has a component named benchmarks",
                     "bench-path:scripts/bench has a component named bench",
                     "bench-path:tools/benchmarks/run.sh has a component named benchmarks")

    def test_a_name_beside_bench_and_benchmarks_passes(self):
        self.commit({"crates/demo/src/bench.rs": "\n", "crates/demo/src/workbench/mod.rs": "\n",
                     "crates/demo/src/bench_marks/mod.rs": "\n", "docs/benchmarks.md": "\n",
                     "docs/benchmark/notes.md": "\n", "crates/demo/src/Bench/mod.rs": "\n",
                     "crates/demo/src/test-bench/mod.rs": "\n"})
        self.passes()

    def test_a_rust_file_with_a_bench_attribute_or_the_test_feature_is_refused_at_its_first_line(self):
        self.commit({
            "crates/demo/src/hot.rs": "fn warm() {}\n\n    #[bench]\nfn hot(b: &mut Bencher) {}\n#[bench]\nfn two() {}\n",
            "crates/demo/src/lib.rs": "#![feature(test)]\nextern crate test;\n",
            "crates/demo/src/gated.rs": "//! Gated.\n#![feature(allocator_api, test)]\n",
            "crates/demo/src/spaced.rs": "# [ bench ] fn spaced() {}\n",
        })
        self.refused("bench-line:crates/demo/src/gated.rs line 2 holds #![feature(test)]",
                     "bench-line:crates/demo/src/hot.rs line 3 holds #[bench]",
                     "bench-line:crates/demo/src/lib.rs line 1 holds #![feature(test)]",
                     "bench-line:crates/demo/src/spaced.rs line 1 holds #[bench]")

    def test_a_line_beside_a_bench_attribute_passes(self):
        self.commit({
            "crates/demo/src/lib.rs": "#![feature(allocator_api)]\n#![feature(test_2018_feature)]\n"
                                      "#![cfg_attr(test, feature(strict_provenance))]\n",
            "crates/demo/src/quoted.rs": '// #[bench]\n/// #![feature(test)]\nconst A: &str = "#[bench]";\n'
                                         "#[benchmark]\n#[bench_only]\nfn f() {} #[bench]\n#[cfg(feature = \"test\")]\n"
                                         '#[doc = "#[bench]"]\n',
            "docs/howto.md": "#[bench]\n#![feature(test)]\n",
            "crates/demo/src/notes.txt": "#[bench]\n",
        })
        self.passes()

    def test_a_bench_line_is_read_from_a_directory_inside_the_checkout(self):
        self.commit({"tools/own/src/hot.rs": "#[bench]\nfn hot() {}\n"})
        result = self.scan(cwd=self.repo / "crates/demo")
        self.assertEqual((result.returncode, result.stdout),
                         (1, "refuses bench-line:tools/own/src/hot.rs line 1 holds #[bench]\n"), result.stderr)

    def test_a_bench_line_is_read_whatever_work_tree_and_pathspec_mode_the_caller_names(self):
        # Under a work tree above the checkout `git grep` reads a tree below the checkout's place in that work
        # tree, and under `GIT_LITERAL_PATHSPECS` a pathspec loses its magic.
        self.commit({"tools/own/src/hot.rs": "#[bench]\nfn hot() {}\n"})
        above, held = str(self.repo.parent), {"GIT_DIR": str(self.repo / ".git")}
        for named in ({"GIT_WORK_TREE": above}, {"GIT_WORK_TREE": ".."}, {**held, "GIT_WORK_TREE": above},
                      {**held, "GIT_WORK_TREE": ".."}, {"GIT_LITERAL_PATHSPECS": "1"}, {"core.worktree": above}):
            with self.subTest(named=named), mock.patch.dict(self.env, {k: v for k, v in named.items() if k.isupper()}):
                if "core.worktree" in named:
                    self.git("config", "core.worktree", above)
                for cwd in (self.repo, self.repo / "crates/demo"):
                    result = self.scan(cwd=cwd)
                    self.assertEqual((result.returncode, result.stdout),
                                     (1, "refuses bench-line:tools/own/src/hot.rs line 1 holds #[bench]\n"), result.stderr)

    def test_a_bench_line_is_read_whatever_the_reader_s_git_configuration_and_attributes(self):
        self.commit({"crates/demo/src/hot.rs": "fn warm() {}\n#[bench]\nfn hot() {}\n"})
        Path(self.env["GIT_CONFIG_GLOBAL"]).write_text(
            "[color]\n\tui = always\n\tgrep = always\n[grep]\n\tcolumn = true\n\tfullName = true\n"
            "\tpatternType = fixed\n")
        self.write(".gitattributes", "*.rs -diff\n")
        self.write(".git/info/attributes", "*.rs binary\n")
        self.refused("bench-line:crates/demo/src/hot.rs line 2 holds #[bench]")

    def test_a_benchmark_crate_in_a_dependency_table_is_refused(self):
        self.commit({
            "Cargo.toml": '[workspace]\nmembers = ["crates/*"]\n\n[workspace.dependencies]\ndivan = "0.1"\n',
            "crates/demo/Cargo.toml": self.PACKAGE + '\n[dependencies]\nserde = "1"\niai_callgrind = "0.14"\n'
                                      '\n[dev-dependencies]\ncriterion = { version = "0.5", features = ["html_reports"] }\n'
                                      'harness = { package = "tango-bench", version = "0.6" }\n'
                                      '\n[build-dependencies]\nbencher = "0.1"\n'
                                      '\n[target.\'cfg(unix)\'.dev-dependencies]\nCriterion2 = "2"\n',
        })
        self.refused("bench-crate:Cargo.toml divan in workspace.dependencies",
                     "bench-crate:crates/demo/Cargo.toml Criterion2 in target.cfg(unix).dev-dependencies",
                     "bench-crate:crates/demo/Cargo.toml bencher in build-dependencies",
                     "bench-crate:crates/demo/Cargo.toml criterion in dev-dependencies",
                     "bench-crate:crates/demo/Cargo.toml iai_callgrind in dependencies",
                     "bench-crate:crates/demo/Cargo.toml tango-bench in dev-dependencies")

    def test_a_crate_beside_the_benchmark_crates_passes(self):
        self.commit({
            "crates/demo/Cargo.toml": self.PACKAGE + '\n[dependencies]\nserde = "1"\ncriterion-plot = "0.5"\n'
                                      'workbench = { path = "../workbench" }\n'
                                      'criterion = { package = "our-criteria", version = "1" }\n'
                                      '\n[features]\ncriterion = []\n\n[package.metadata.divan]\ndivan = "x"\n',
        })
        self.passes()

    def test_an_entry_admits_a_path_a_line_and_a_crate_as_it_admits_a_bench_target(self):
        manifest = self.PACKAGE + '\n[[bench]]\nname = "serve"\nharness = false\n\n[dev-dependencies]\ncriterion = "0.5"\n'
        tree = {"crates/demo/Cargo.toml": manifest, "crates/demo/benches/serve.rs": "#![feature(test)]\n",
                "crates/demo/src/bench/load.rs": "#[bench]\nfn load() {}\n", "tools/bench": "\n",
                "crates/other/Cargo.toml": self.PACKAGE + '\n[dev-dependencies]\ncriterion = "0.5"\n'}
        self.commit({**tree, self.ADMISSIONS: self.admitted(
            ("crates/demo/Cargo.toml", "serve", "drives a whole GET"),
            ("crates/demo/src/bench/", "the load of the whole GET"), ("tools/bench", "starts the whole GET"))})
        self.refused("bench-crate:crates/other/Cargo.toml criterion in dev-dependencies")
        self.commit({self.ADMISSIONS: self.admitted(("crates/demo/src/bench", "no directory without its /"),
                                                    ("tools/", "admits what the scan refuses below it"))})
        self.refused("bench-crate:crates/demo/Cargo.toml criterion in dev-dependencies",
                     "bench-crate:crates/other/Cargo.toml criterion in dev-dependencies",
                     "bench-line:crates/demo/benches/serve.rs line 1 holds #![feature(test)]",
                     "bench-line:crates/demo/src/bench/load.rs line 1 holds #[bench]",
                     "bench-path:crates/demo/src/bench/load.rs has a component named bench",
                     "bench-target:crates/demo/Cargo.toml serve",
                     "benches-path:crates/demo/benches/serve.rs lies under a benches directory",
                     "stale-admission:crates/demo/src/bench admits no path the scan refuses")

    def test_a_path_entry_that_admits_nothing_the_scan_refuses_is_refused(self):
        self.commit({"crates/demo/perf.data": "\n",
                     self.ADMISSIONS: self.admitted(("crates/demo/src/lib.rs", "a file no clause refuses"),
                                                    ("crates/gone/bench/", "its directory left"),
                                                    ("crates/demo/perf.data", "a profiler's output has no admission"))})
        self.refused("profile-output:crates/demo/perf.data is named as perf data",
                     "stale-admission:crates/demo/perf.data admits no path the scan refuses",
                     "stale-admission:crates/demo/src/lib.rs admits no path the scan refuses",
                     "stale-admission:crates/gone/bench/ admits no path the scan refuses")

    def test_a_benchmark_crate_the_workspace_declares_for_an_admitted_target_is_refused_at_the_root(self):
        member = self.PACKAGE + '\n[[bench]]\nname = "serve"\nharness = false\n'
        tree = {"Cargo.toml": '[workspace]\nmembers = ["crates/*"]\n\n[workspace.dependencies]\ncriterion = "0.5"\n',
                "crates/demo/Cargo.toml": member + "\n[dev-dependencies]\ncriterion.workspace = true\n",
                self.ADMISSIONS: self.admitted(("crates/demo/Cargo.toml", "serve", "drives a whole GET"))}
        self.commit(tree)
        self.refused("bench-crate:Cargo.toml criterion in workspace.dependencies")
        self.commit({"Cargo.toml": '[workspace]\nmembers = ["crates/*"]\n',
                     "crates/demo/Cargo.toml": member + '\n[dev-dependencies]\ncriterion = "0.5"\n'})
        self.passes()

    def test_an_entry_for_the_root_manifest_admits_no_crate_of_the_workspace_table(self):
        root = (self.PACKAGE + '\n[[bench]]\nname = "serve"\n\n[dev-dependencies]\ndivan = "0.1"\n'
                '\n[workspace]\nmembers = ["crates/*"]\n\n[workspace.dependencies]\ncriterion = "0.5"\n')
        self.commit({"Cargo.toml": root, "benches/serve.rs": "fn main() {}\n",
                     self.ADMISSIONS: self.admitted(("Cargo.toml", "serve", "drives a whole GET"))})
        self.refused("bench-crate:Cargo.toml criterion in workspace.dependencies")

    def test_a_crate_alone_keeps_no_target_entry_in_use(self):
        self.commit({"crates/demo/Cargo.toml": self.PACKAGE + '\n[dev-dependencies]\ndivan = "0.1"\n',
                     self.ADMISSIONS: self.admitted(("crates/demo/Cargo.toml", "serve", "drives a whole GET"))})
        self.refused("bench-crate:crates/demo/Cargo.toml divan in dev-dependencies",
                     "stale-admission:crates/demo/Cargo.toml serve admits no bench target and no path")

    def test_an_admissions_file_off_its_form_gives_no_verdict(self):
        entry = {"manifest": "crates/demo/Cargo.toml", "name": "serve", "reason": "drives a whole GET"}
        file = f"scan-research-artifacts: {self.ADMISSIONS}"
        shape = "is not an object whose one key `admitted` holds a list"
        keys = "is not an object with the keys manifest, name and reason alone"
        cases = (
            ("not json", f"{file} is not JSON"),
            (json.dumps([entry]), f"{file} {shape}"),
            (json.dumps({"admitted": [entry], "note": ""}), f"{file} {shape}"),
            (json.dumps({"admitted": {"serve": entry}}), f"{file} {shape}"),
            (json.dumps({"admitted": ["serve"]}), f"{file}: entry 0 {keys}"),
            (json.dumps({"admitted": [["manifest", "name", "reason"]]}), f"{file}: entry 0 {keys}"),
            (json.dumps({"admitted": [entry, {k: v for k, v in entry.items() if k != "reason"}]}),
             f"{file}: entry 1 {keys}"),
            (json.dumps({"admitted": [dict(entry, owner="x")]}), f"{file}: entry 0 {keys}"),
            (json.dumps({"admitted": [dict(entry, reason=["a"])]}),
             f"{file}: entry 0 holds a value that is not a string"),
            (json.dumps({"admitted": [dict(entry, name=" \t")]}), f"{file}: entry 0 names no target"),
            (json.dumps({"admitted": [dict(entry, reason=" \n")]}), f"{file}: entry 0 gives no reason"),
            (json.dumps({"admitted": [dict(entry, manifest="crates/demo")]}),
             f"{file}: entry 0 names a manifest that is no Cargo.toml path"),
            (json.dumps({"admitted": [dict(entry, manifest="crates/demo/NotCargo.toml")]}),
             f"{file}: entry 0 names a manifest that is no Cargo.toml path"),
            (json.dumps({"admitted": [entry, dict(entry, reason="again")]}),
             f"{file}: entry 1 repeats serve of crates/demo/Cargo.toml"),
            (json.dumps({"admitted": [dict(entry, path="crates/demo/benches/")]}), f"{file}: entry 0 {keys}"),
            (json.dumps({"admitted": [{"path": "crates/demo/benches/"}]}), f"{file}: entry 0 {keys}"),
            (json.dumps({"admitted": [{"path": "crates/demo/benches/", "name": "serve"}]}), f"{file}: entry 0 {keys}"),
            (json.dumps({"admitted": [{"path": ["crates/demo/benches/"], "reason": "a"}]}),
             f"{file}: entry 0 holds a value that is not a string"),
            (json.dumps({"admitted": [{"path": "crates/demo/benches/", "reason": " "}]}),
             f"{file}: entry 0 gives no reason"),
            *((json.dumps({"admitted": [{"path": path, "reason": "a"}]}),
               f"{file}: entry 0 names a path that is no path from the top of the tree")
              for path in ("", "/", "/crates/demo/benches/", "crates//benches/", "crates/demo/benches//",
                           "./crates/demo/benches/", "crates/demo/../demo/benches/")),
            (json.dumps({"admitted": [{"path": "crates/demo/benches/", "reason": "a"},
                                      {"path": "crates/demo/benches/", "reason": "again"}]}),
             f"{file}: entry 1 repeats crates/demo/benches/"),
        )
        self.commit({"crates/demo/Cargo.toml": self.PACKAGE + '\n[[bench]]\nname = "serve"\n'})
        for text, message in cases:
            with self.subTest(text=text):
                self.commit({self.ADMISSIONS: text})
                self.unjudged(message)
        self.commit({self.ADMISSIONS: b'{"admitted": [], "\xff": 1}'})
        self.unjudged(f"{file}: 'utf-8' codec can't decode")
        self.commit({self.ADMISSIONS: json.dumps({"admitted": [entry]})})
        self.passes()

    def test_a_manifest_the_scan_cannot_read_gives_no_verdict(self):
        self.commit({"crates/demo/Cargo.toml": "[package\n"})
        self.unjudged("scan-research-artifacts: crates/demo/Cargo.toml is not TOML")
        self.commit({"crates/demo/Cargo.toml": b'[package]\nname = "\xff"\n'})
        self.unjudged("scan-research-artifacts: crates/demo/Cargo.toml: 'utf-8' codec can't decode")

    def test_a_head_git_cannot_read_gives_no_verdict(self):
        for head in ("no-such-rev", f"{self.base}^{{tree}}"):
            with self.subTest(head=head):
                result = self.scan("--head", head)
                self.assertEqual((result.returncode, result.stdout), (2, ""), result.stderr)
                self.assertIn("scan-research-artifacts: git rev-parse", result.stderr)

    def without_a_toml_parser(self):
        """Run the scan of `HEAD` in an interpreter whose three TOML parsers cannot be imported."""
        program = ("import importlib.util, sys\n"
                   "for name in ('tomllib', 'tomli', 'pip._vendor.tomli'):\n"
                   "    sys.modules[name] = None\n"
                   "spec = importlib.util.spec_from_file_location('scan', sys.argv[1])\n"
                   "scan = importlib.util.module_from_spec(spec)\n"
                   "spec.loader.exec_module(scan)\n"
                   "sys.exit(scan.main([]))\n")
        return subprocess.run((sys.executable, "-B", "-c", program, str(self.SCANNER)), cwd=self.repo, env=self.env,
                              text=True, capture_output=True)

    def test_a_manifest_under_an_interpreter_with_no_toml_parser_gives_no_verdict(self):
        result = self.without_a_toml_parser()
        self.assertEqual((result.returncode, result.stdout), (2, ""), result.stderr)
        self.assertIn("scan-research-artifacts: no TOML parser", result.stderr)
        self.git("rm", "-q", "--", "Cargo.toml", "crates/demo/Cargo.toml")
        self.git("commit", "-q", "-m", "no manifest")
        self.write("crates/late/benches/hot.rs", "\n")
        self.git("add", "--", "crates/late/benches/hot.rs")
        self.git("commit", "-q", "-m", "a path alone")
        result = self.without_a_toml_parser()
        self.assertEqual((result.returncode, result.stdout),
                         (1, "refuses benches-path:crates/late/benches/hot.rs lies under a benches directory\n"),
                         result.stderr)

    def test_this_checkout_s_head_passes_the_research_artifact_scan(self):
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        result = subprocess.run((sys.executable, str(self.SCANNER)), cwd=ROOT,
                                env=env, text=True, capture_output=True)
        self.assertEqual((result.returncode, result.stdout), (0, ""), result.stderr)


class DecisionFold(unittest.TestCase):
    """The fold of the decision entries over disposable Git repositories and over this checkout.

    Each refusing clause of the program has a tree or a head that it alone refuses.
    """

    FOLD = ROOT / "scripts/fold-decisions.py"
    RECORD = "docs/DECISIONS.md"
    HINT = "docs/agents/ci.md states the rule under \"The decision record\"\n"
    # A record as it stands ahead of its first fold: a heading, a paragraph and two bullets written by hand.
    STANDING = ("# Decisions\n\nOne entry a decision.\n\n"
                "- 2026-12-01 10:00. The first standing ruling. Reason: it\n  stood before the fold.\n"
                "- 2026-12-02 11:30, corrected 12:00. The second standing ruling.\n")
    # Each entry as (file name, file text, the bullet the fold writes for it).
    NINE = ("2026-12-04-0900-first-ruling.md",
            "The first ruling of the day stands.\nReason: the morning asked for it.\n",
            "- 2026-12-04 09:00. The first ruling of the day stands.\n  Reason: the morning asked for it.\n")
    TEN = ("2026-12-04-1000-second-ruling.md", "The second ruling stands. Reason: one line.\n",
           "- 2026-12-04 10:00. The second ruling stands. Reason: one line.\n")
    # An entry text of the form, for a case that turns on the file's name or on another file.
    RULING = "A ruling. Reason: one.\n"
    REWORDED = "The first ruling, reworded. Reason: a later thought.\n"
    NAMED = ("an entry file is named YYYY-MM-DD-HHMM-<slug>.md, by the UTC time of its decision and a slug of "
             "lower-case letters, digits and single hyphens")

    @staticmethod
    def fold_line(standing):
        """The record's last line behind a fold over the text standing."""
        return (f"<!-- fold: lines 1 to {standing.count(chr(10))} stand as written (SHA-256 "
                f"{hashlib.sha256(standing.encode()).hexdigest()}). scripts/fold-decisions.py writes every line "
                "after them from the files under docs/decisions/: add an entry as a file there and leave this "
                "file as it is. -->\n")

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-decisions-")
        self.addCleanup(self.temp.cleanup)
        self.repo = Path(self.temp.name) / "repo"
        self.repo.mkdir()
        self.env = {k: v for k, v in os.environ.items() if not k.startswith(("GIT_", "GITHUB_"))}
        self.env.update(
            GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=str(Path(self.temp.name) / "global"),
            GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.com",
            GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.com",
        )
        self.git("init", "-q", "-b", "main")
        self.base = self.commit({self.RECORD: self.STANDING})

    def git(self, *args):
        return subprocess.run(("git", *args), cwd=self.repo, env=self.env, text=True,
                              capture_output=True, check=True).stdout.strip()

    def write(self, name, content):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content if isinstance(content, bytes) else content.encode())

    def entry(self, *entries):
        for name, text, *_ in entries:
            self.write(f"docs/decisions/{name}", text)

    def commit(self, files=None, message="change"):
        for name, content in (files or {}).items():
            self.write(name, content)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)
        return self.git("rev-parse", "HEAD")

    def fold(self, *args, cwd=None):
        return subprocess.run((sys.executable, str(self.FOLD), *args), cwd=cwd or self.repo, env=self.env,
                              text=True, capture_output=True)

    def record(self):
        return (self.repo / self.RECORD).read_bytes().decode()

    def folded(self, *entries, standing=None):
        """The record the fold writes over standing for entries, in the order given."""
        standing = self.STANDING if standing is None else standing
        return standing + "".join(bullet for _, _, bullet in entries) + self.fold_line(standing)

    def refused(self, result, *lines):
        """Assert that result refuses with exactly lines on stdout, in order, and the count and the hint on stderr."""
        self.assertEqual((result.returncode, result.stdout), (1, "".join(f"refuses {line}\n" for line in lines)),
                         result.stderr)
        self.assertEqual(result.stderr, f"fold-decisions: {len(lines)} refused, the first at "
                                        f"{lines[0].partition(': ')[0]}; {self.HINT}")

    def unwritten(self, *lines):
        """Assert that `--check` and `--write` both refuse with lines and that `--write` leaves the record's bytes."""
        before = (self.repo / self.RECORD).read_bytes() if (self.repo / self.RECORD).is_file() else None
        self.refused(self.fold("--check"), *lines)
        self.refused(self.fold("--write"), *lines)
        if before is not None:
            self.assertEqual((self.repo / self.RECORD).read_bytes(), before)

    def written(self, expected, said):
        result = self.fold("--write")
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, f"fold-decisions: {said}\n", ""))
        self.assertEqual(self.record(), expected)

    def test_a_tree_with_no_entry_file_keeps_its_record_byte_for_byte(self):
        self.written(self.STANDING, "the fold leaves docs/DECISIONS.md as it stands, with 0 entry files")
        result = self.fold("--check")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, "fold-decisions: the record is the fold of the tree's 0 entry files\n", ""))

    def test_an_entry_file_is_folded_behind_the_standing_text_ahead_of_the_fold_line(self):
        self.entry(self.NINE)
        # The whole record written out once, so the fold line's form rests on no helper of this class.
        self.written(
            self.STANDING + "- 2026-12-04 09:00. The first ruling of the day stands.\n"
            "  Reason: the morning asked for it.\n"
            "<!-- fold: lines 1 to 7 stand as written (SHA-256 "
            "5e77c547671d891eca8d1468100d8e9b35e5ad637467d360325864f5b9380cb5). scripts/fold-decisions.py writes "
            "every line after them from the files under docs/decisions/: add an entry as a file there and leave "
            "this file as it is. -->\n",
            "wrote docs/DECISIONS.md with 1 entry, 1 of them new")
        self.assertEqual(self.record(), self.folded(self.NINE))
        self.written(self.folded(self.NINE), "the fold leaves docs/DECISIONS.md as it stands, with 1 entry file")

    def test_two_heads_with_one_entry_each_give_one_record_in_time_order_whichever_lands_first(self):
        self.git("checkout", "-q", "-b", "late")
        self.entry(self.TEN)
        self.commit()
        self.git("checkout", "-q", "-b", "early", self.base)
        self.entry(self.NINE)
        self.commit()
        records = {}
        for order in (("late", "early"), ("early", "late")):
            self.git("checkout", "-q", "-B", "landing", self.base)
            for head in order:
                self.git("merge", "-q", "--no-ff", "--no-edit", head)
                self.assertEqual(self.fold("--write").returncode, 0)
                self.assertEqual(self.git("status", "--porcelain"), f"M {self.RECORD}")
                self.commit()
            records[order] = self.record()
        self.assertEqual(records, dict.fromkeys(records, self.folded(self.NINE, self.TEN)))

    def test_entries_stand_by_their_time_and_two_of_one_minute_by_their_slugs(self):
        named = ("2026-12-04-0900-b.md", "2026-12-04-0900-a.md", "2026-12-04-0900-a-10.md", "2026-12-04-0900-a-2.md",
                 "2026-12-04-0859-z.md", "2026-12-03-2359-zz.md", "2027-01-01-0000-a.md")
        for name in named:
            self.entry((name, f"The ruling of {name}.\nReason: its name.\n"))
        self.assertEqual(self.fold("--write").returncode, 0)
        self.assertEqual(
            [line.split(" of ")[1].rstrip(".\n") for line in self.record().splitlines() if "The ruling of" in line],
            ["2026-12-03-2359-zz.md", "2026-12-04-0859-z.md", "2026-12-04-0900-a-10.md", "2026-12-04-0900-a-2.md",
             "2026-12-04-0900-a.md", "2026-12-04-0900-b.md", "2027-01-01-0000-a.md"])

    def test_a_later_fold_puts_an_earlier_entry_ahead_of_the_folded_ones_and_names_the_waiting_one(self):
        self.entry(self.TEN)
        self.written(self.folded(self.TEN), "wrote docs/DECISIONS.md with 1 entry, 1 of them new")
        self.entry(self.NINE)
        result = self.fold("--check")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, "fold-decisions: the record is the fold of the tree's 2 entry files but for "
                             "docs/decisions/2026-12-04-0900-first-ruling.md, which the fold of a landing "
                             "adds\n", ""))
        self.written(self.folded(self.NINE, self.TEN), "wrote docs/DECISIONS.md with 2 entries, 1 of them new")
        result = self.fold("--check")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, "fold-decisions: the record is the fold of the tree's 2 entry files\n", ""))

    def test_a_landing_folds_a_head_s_merge_and_leaves_a_merge_that_takes_main_into_a_head(self):
        left = "the merge takes {} of the main branch into a head, and a head leaves the record to its landing: " \
               "nothing is written"
        self.git("checkout", "-q", "-b", "head")
        self.entry(self.NINE)
        self.commit({"notes.txt": "the head's line\n"})
        self.git("checkout", "-q", "main")
        moved = self.commit({"elsewhere.txt": "main moves\n"})
        self.git("update-ref", "refs/remotes/origin/main", moved)
        # The landing's merge: the head goes into the main branch, and the commit merged in is none of main's.
        self.git("checkout", "-q", "-b", "landing", moved)
        self.git("merge", "-q", "--no-ff", "--no-edit", "head")
        result = self.fold("--landing")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, "fold-decisions: wrote docs/DECISIONS.md with 1 entry, 1 of them new\n", ""))
        self.assertEqual(self.record(), self.folded(self.NINE))
        self.git("checkout", "-q", "--", self.RECORD)
        # The head's own merge of main, committed: the record stays as main holds it.
        self.git("checkout", "-q", "head")
        self.git("merge", "-q", "--no-edit", "main")
        result = self.fold("--landing")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, f"fold-decisions: {left.format(moved[:12])}\n", ""))
        self.assertEqual(self.record(), self.STANDING)
        # `--write` asks for no merge's kind: it folds the same tree.
        self.assertEqual(self.fold("--write").returncode, 0)
        self.assertEqual(self.record(), self.folded(self.NINE))
        self.git("checkout", "-q", "--", self.RECORD)
        # The head's merge of a later main that stops on a conflict in another file.
        self.git("checkout", "-q", "main")
        later = self.commit({"notes.txt": "main's line\n"})
        self.git("update-ref", "refs/remotes/origin/main", later)
        self.git("checkout", "-q", "head")
        stopped = subprocess.run(("git", "merge", "-q", "--no-edit", "main"), cwd=self.repo, env=self.env,
                                 capture_output=True)
        self.assertEqual((stopped.returncode, self.git("rev-parse", "MERGE_HEAD")), (1, later))
        result = self.fold("--landing")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, f"fold-decisions: {left.format(later[:12])}\n", ""))
        self.assertEqual(self.record(), self.STANDING)
        # A clone with no `origin/main` has no main branch to tell the two merges apart by: the merge is folded.
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        self.assertEqual(self.fold("--landing").returncode, 0)
        self.assertEqual(self.record(), self.folded(self.NINE))

    def test_a_landing_on_a_head_that_is_no_merge_folds_as_a_write_does(self):
        self.git("update-ref", "refs/remotes/origin/main", self.base)
        self.entry(self.NINE)
        self.commit()
        result = self.fold("--landing")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, "fold-decisions: wrote docs/DECISIONS.md with 1 entry, 1 of them new\n", ""))
        self.assertEqual(self.record(), self.folded(self.NINE))

    def test_an_entry_file_with_no_time_in_its_name_is_refused(self):
        refused = ("one-file-an-entry.md", "2026-12-04-one-file-an-entry.md", "2026-12-04-09-00-a.md",
                   "2026-12-04T0900Z-a.md", "README.md", "2026-12-04-0900.md", "2026-12-04-0900-.md",
                   "2026-12-04-0900-Upper.md", "2026-12-04-0900-a--b.md", "2026-12-04-0900-a_b.md",
                   "2026-12-04-0900-a.txt", "x2026-12-04-0900-a.md")
        for name in refused:
            with self.subTest(name=name):
                self.entry((name, self.RULING))
                self.unwritten(f"docs/decisions/{name}: {self.NAMED}")
                (self.repo / "docs/decisions" / name).unlink()
        self.entry(("2026-12-04-0000-a.md", self.RULING), ("2026-12-04-2359-a1-b2.md", self.RULING))
        self.assertEqual(self.fold("--check").returncode, 0)

    def test_a_name_whose_digits_are_no_time_of_the_calendar_is_refused(self):
        for name in ("2026-02-30-0900-a.md", "2026-13-01-0900-a.md", "2026-12-04-2400-a.md", "2026-12-04-0960-a.md"):
            with self.subTest(name=name):
                self.entry((name, self.RULING))
                self.unwritten(f"docs/decisions/{name}: the digits of the name are no time of the calendar")
                (self.repo / "docs/decisions" / name).unlink()
        self.entry(("2028-02-29-0900-a.md", self.RULING))
        self.assertEqual(self.fold("--check").returncode, 0)

    def test_an_entry_that_is_no_regular_file_is_refused(self):
        name = self.NINE[0]
        self.write("elsewhere.md", self.NINE[1])
        (self.repo / "docs/decisions").mkdir()
        (self.repo / "docs/decisions" / name).symlink_to("../../elsewhere.md")
        self.unwritten(f"docs/decisions/{name}: an entry is a regular file, and this is none")
        (self.repo / "docs/decisions" / name).unlink()
        self.write(f"docs/decisions/{name}/inner.md", self.NINE[1])
        self.unwritten(f"docs/decisions/{name}: an entry is a regular file, and this is none")

    def test_an_entry_directory_that_is_a_link_is_refused(self):
        self.write(f"elsewhere/{self.NINE[0]}", self.NINE[1])
        (self.repo / "docs/decisions").symlink_to("../elsewhere")
        self.unwritten("docs/decisions: the entry files stand in a directory of the tree, and this is none")

    def test_a_record_that_is_a_link_is_refused_and_nothing_is_written_through_it(self):
        self.entry(self.NINE)
        self.write("elsewhere.md", self.STANDING)
        (self.repo / self.RECORD).unlink()
        (self.repo / self.RECORD).symlink_to("../elsewhere.md")
        self.unwritten("docs/DECISIONS.md: the record is a regular file, and this is none")
        self.assertEqual((self.repo / "elsewhere.md").read_text(), self.STANDING)

    def test_entry_files_with_no_record_are_refused_and_a_tree_with_neither_passes(self):
        (self.repo / self.RECORD).unlink()
        result = self.fold("--check")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, "fold-decisions: the tree holds no record and no entry file\n", ""))
        self.entry(self.NINE)
        self.unwritten("docs/DECISIONS.md: the tree holds entry files and no record")
        self.assertFalse((self.repo / self.RECORD).exists())

    def test_an_entry_text_that_is_no_paragraph_of_utf_8_is_refused(self):
        name = self.NINE[0]
        texts = (
            (b"A ruling in Latin-1: caf\xe9. Reason: one.\n", "the text is no UTF-8"),
            (b"", "the text is empty or ends with no newline"),
            (b"A ruling with no newline at its end. Reason: one.", "the text is empty or ends with no newline"),
            (b"A ruling. Reason: one.\n\nA second paragraph.\n", "line 2 is blank, and an entry is one paragraph"),
            (b"A ruling.\n \t\nReason: one.\n", "line 2 is blank, and an entry is one paragraph"),
            (b"A ruling. Reason: one.\n\n", "line 2 is blank, and an entry is one paragraph"),
            (b"\nA ruling. Reason: one.\n", "line 1 is blank, and an entry is one paragraph"),
        )
        for text, why in texts:
            with self.subTest(text=text):
                self.entry((name, text))
                self.unwritten(f"docs/decisions/{name}: {why}")
        self.entry((name, "Ein Beschlu\u00df, in UTF-8.\n   Reason: a line that opens with spaces stays a line.\n"))
        self.written(self.STANDING + "- 2026-12-04 09:00. Ein Beschlu\u00df, in UTF-8.\n"
                     "     Reason: a line that opens with spaces stays a line.\n" + self.fold_line(self.STANDING),
                     "wrote docs/DECISIONS.md with 1 entry, 1 of them new")

    def test_an_entry_text_with_a_time_or_with_no_decision_or_no_reason_is_refused(self):
        name = self.NINE[0]
        no_reason = ("the text holds no `Reason:` as a word of its own, and an entry is the decision, then `Reason:` "
                     "and the reason")
        timed = "line 1 opens with a time, and the fold writes the time of the file's name"
        texts = (
            ("A ruling.\n", no_reason),
            ("A ruling. reason: the word in lower case.\n", no_reason),
            ("A ruling.\nThe reason: it follows no mark.\n", no_reason),
            ("A ruling uses NoReason: variants.\n", no_reason),
            ("A ruling names the mark `Reason:` and gives none.\n", no_reason),
            ("A ruling. Reason:its reason stands with no blank behind the mark.\n", no_reason),
            ("Reason: a reason with no decision ahead of it.\n", "no decision stands ahead of `Reason:`"),
            ("   Reason: a reason behind spaces alone.\n", "no decision stands ahead of `Reason:`"),
            ("A ruling. Reason:\n", "no reason stands behind `Reason:`"),
            ("A ruling.\nReason: \t\n", "no reason stands behind `Reason:`"),
            ("2026-12-04 09:00. A ruling. Reason: the name states the time.\n", timed),
            (" 2026-12-04 09:00 A ruling. Reason: the time stands behind a space.\n", timed),
            ("- 2026-12-04 09:00. A ruling. Reason: copied from the record.\n", timed),
            (" -  2026-12-04 09:00. A ruling. Reason: the bullet mark stands among blanks.\n", timed),
        )
        for text, why in texts:
            with self.subTest(text=text):
                self.entry((name, text))
                self.unwritten(f"docs/decisions/{name}: {why}")
        # A time that opens a later line, or that stands inside the first, is the entry's own text, and so is a
        # `Reason:` inside another word ahead of the mark.
        self.entry((name, "The entry of 2026-12-03 21:30, which held no `Reason:`, is withdrawn.\nReason:\n"
                    "2026-12-04 08:00 showed it wrong.\n"))
        self.written(self.STANDING + "- 2026-12-04 09:00. The entry of 2026-12-03 21:30, which held no `Reason:`, is "
                     "withdrawn.\n  Reason:\n"
                     "  2026-12-04 08:00 showed it wrong.\n" + self.fold_line(self.STANDING),
                     "wrote docs/DECISIONS.md with 1 entry, 1 of them new")

    def test_every_refused_file_is_named_in_one_run(self):
        self.entry(("no-time.md", self.RULING), ("2026-12-04-0900-a.md", self.RULING + "\nTwo paragraphs.\n"),
                   ("2026-02-30-0900-a.md", "A ruling.\n"))
        self.unwritten("docs/decisions/2026-02-30-0900-a.md: the digits of the name are no time of the calendar",
                       "docs/decisions/2026-12-04-0900-a.md: line 2 is blank, and an entry is one paragraph",
                       f"docs/decisions/no-time.md: {self.NAMED}")

    def test_a_record_that_ends_with_no_newline_is_refused(self):
        self.write(self.RECORD, self.STANDING.rstrip("\n"))
        self.entry(self.NINE)
        self.unwritten("docs/DECISIONS.md: the record is empty or ends with no newline")
        self.write(self.RECORD, "")
        self.unwritten("docs/DECISIONS.md: the record is empty or ends with no newline")

    def test_a_folded_entry_that_no_file_gives_in_its_place_is_refused(self):
        self.entry(self.NINE, self.TEN)
        self.assertEqual(self.fold("--write").returncode, 0)
        whole, line = self.folded(self.NINE, self.TEN), self.fold_line(self.STANDING)
        by_hand = "- 2026-12-04 09:30. A ruling written into the record by hand.\n"
        why = ("no entry file gives the entry that opens here at this place, `{}`: an entry file changed after its "
               "landing, or the entry was written, moved or repeated by hand")
        cases = {
            "a file changed after its fold": (whole, (self.NINE[0], self.REWORDED), 8,
                                              "- 2026-12-04 09:00. The first ruling of the day stands."),
            "a bullet written by hand": (self.STANDING + self.NINE[2] + by_hand + self.TEN[2] + line, None, 10,
                                         by_hand.rstrip("\n")),
            "two bullets in the other order": (self.STANDING + self.TEN[2] + self.NINE[2] + line, None, 9,
                                               "- 2026-12-04 09:00. The first ruling of the day stands."),
            "a bullet twice": (self.STANDING + self.NINE[2] + self.NINE[2] + self.TEN[2] + line, None, 10,
                               "- 2026-12-04 09:00. The first ruling of the day stands."),
            "a line that opens no entry": (self.STANDING + "By hand.\n" + self.NINE[2] + self.TEN[2] + line, None, 8,
                                           "By hand."),
            "a first line behind two spaces": (self.STANDING + "  By hand.\n" + self.NINE[2] + self.TEN[2] + line,
                                               None, 8, "  By hand."),
        }
        for case, (record, changed, at, opens) in cases.items():
            with self.subTest(case=case):
                self.write(self.RECORD, record)
                self.entry(changed or self.NINE)
                self.unwritten(f"docs/DECISIONS.md:{at}: " + why.format(opens))
        self.write(self.RECORD, whole)
        self.entry(self.NINE)
        self.assertEqual(self.fold("--check").returncode, 0)

    def test_text_behind_the_fold_line_is_refused(self):
        self.entry(self.NINE)
        self.write(self.RECORD, self.folded(self.NINE) + "- 2026-12-04 09:30. A ruling appended by hand.\n")
        self.unwritten("docs/DECISIONS.md:11: text stands behind the fold line of line 10: the fold alone writes the "
                       "record, and an entry is a file under docs/decisions/")

    def test_a_record_that_lost_its_fold_line_is_refused_and_no_entry_is_written_twice(self):
        self.entry(self.NINE, self.TEN)
        for case, record in {"the first entry": self.STANDING + self.NINE[2],
                             "a later entry": self.STANDING + "- 2026-12-04 09:59. By hand.\n" + self.TEN[2],
                             "an entry at the record's start": self.TEN[2] + self.STANDING}.items():
            with self.subTest(case=case):
                self.write(self.RECORD, record)
                name = self.NINE[0] if case == "the first entry" else self.TEN[0]
                self.unwritten(f"docs/DECISIONS.md: the record holds the bullet of docs/decisions/{name} and no fold "
                               "line: a hand wrote the entry into the record or removed the fold line")

    def test_standing_text_that_differs_from_what_the_fold_line_pins_is_refused(self):
        self.entry(self.NINE)
        whole, line = self.folded(self.NINE), self.fold_line(self.STANDING)
        why = ("docs/DECISIONS.md:{}: the fold line is not the one the fold writes over the lines it counts: the "
               "standing text or the fold line was changed by hand")
        cases = {
            "a standing line reworded": (whole.replace("The second standing ruling.", "The second ruling."), 10),
            "a standing line removed": (whole.replace("- 2026-12-02 11:30, corrected 12:00. The second standing "
                                                      "ruling.\n", ""), 9),
            "a count that takes the folded entry in": (whole.replace("lines 1 to 7 ", "lines 1 to 9 "), 10),
            "a count that leaves a standing line out": (whole.replace("lines 1 to 7 ", "lines 1 to 6 "), 10),
            "a count past the record's end": (whole.replace("lines 1 to 7 ", "lines 1 to 70 "), 10),
            "words behind the digest changed": (whole.replace("leave this file as it is", "edit away"), 10),
            "no count": (whole.replace("lines 1 to 7 ", "the lines above "), 10),
        }
        for case, (record, at) in cases.items():
            with self.subTest(case=case):
                self.assertNotEqual(record, whole)
                self.write(self.RECORD, record)
                self.unwritten(why.format(at))
        self.write(self.RECORD, self.STANDING + line)
        (self.repo / "docs/decisions" / self.NINE[0]).unlink()
        self.written(self.STANDING + line, "the fold leaves docs/DECISIONS.md as it stands, with 0 entry files")

    def test_a_head_that_adds_entry_files_and_leaves_the_record_passes(self):
        self.git("checkout", "-q", "-b", "head")
        self.entry(self.NINE, self.TEN)
        head = self.commit()
        result = self.fold("--base", self.base, "--head", head)
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, f"fold-decisions: {head[:12]} adds 2 entry files to the 0 of its base and leaves the record "
                             "as it is\n", ""))
        # The main branch gains an entry in its record behind the head's start: the head is held against the commit
        # it left the main branch at, and what main gained since is no change of the head's.
        self.git("checkout", "-q", "main")
        moved = self.commit({self.RECORD: self.STANDING + "- 2026-12-03 09:00. A ruling main gained since.\n"})
        result = self.fold("--base", moved, "--head", head)
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, f"fold-decisions: {head[:12]} adds 2 entry files to the 0 of its base and leaves the record "
                             "as it is\n", ""))
        self.git("checkout", "-q", "--detach", head)
        # The work tree is no part of the reading: the commits are judged with a file of no entry's name beside them.
        self.entry(("no-time.md", self.RULING))
        self.assertEqual(self.fold("--base", self.base).returncode, 0)
        self.refused(self.fold("--check"), f"docs/decisions/no-time.md: {self.NAMED}")
        (self.repo / "docs/decisions/no-time.md").unlink()
        # A head that left the main branch behind a fold: the record holds both bullets in both commits.
        self.assertEqual(self.fold("--write").returncode, 0)
        landed = self.commit()
        self.entry(("2026-12-04-0930-third-ruling.md", "A third ruling. Reason: one.\n"))
        head = self.commit()
        result = self.fold("--base", landed, "--head", head)
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, f"fold-decisions: {head[:12]} adds 1 entry file to the 2 of its base and leaves the record "
                             "as it is\n", ""))

    def test_a_head_that_edits_the_record_by_hand_is_named(self):
        cure = ("a head adds its entry as a file docs/decisions/YYYY-MM-DD-HHMM-<slug>.md and leaves the record as "
                "main holds it")
        cases = {
            "a bullet appended": (self.STANDING + "- 2026-12-04 09:30. A ruling appended by hand.\n",
                                  f"the head changes the record at line 8; {cure}"),
            "a standing line reworded": (self.STANDING.replace("One entry", "An entry"),
                                         f"the head changes the record at line 3; {cure}"),
            "the last line removed": (self.STANDING.rsplit("- ", 1)[0],
                                      f"the head changes the record at line 7; {cure}"),
            "the record removed": (None, f"the head removes the record; {cure}"),
            "the record made executable": (self.STANDING, f"the head changes the record's mode; {cure}"),
        }
        for case, (record, why) in cases.items():
            with self.subTest(case=case):
                self.git("checkout", "-q", "--detach", self.base)
                if record is None:
                    self.git("rm", "-q", self.RECORD)
                elif record == self.STANDING:
                    (self.repo / self.RECORD).chmod(0o755)
                head = self.commit({} if record is None else {self.RECORD: record})
                self.refused(self.fold("--base", self.base, "--head", head), f"docs/DECISIONS.md: {why}")

    def test_an_entry_file_changed_after_its_landing_is_refused(self):
        self.entry(self.NINE, self.TEN)
        landed = self.commit()
        cure = ("a landed entry file stays as it landed, also where a head reverts the change that brought it; a "
                "correction or a withdrawal is a new entry file that names the entry")
        name = f"docs/decisions/{self.NINE[0]}"
        cases = {
            "its text reworded": (lambda: self.entry((self.NINE[0], self.REWORDED)),
                                  [f"{name}: the file changed after its landing; {cure}"]),
            "the file made executable": (lambda: (self.repo / name).chmod(0o755),
                                         [f"{name}: the file changed after its landing; {cure}"]),
            "the file removed": (lambda: (self.repo / name).unlink(),
                                 [f"{name}: the file left the tree after its landing; {cure}"]),
            "the file under a later time": (
                lambda: (self.repo / name).rename(self.repo / "docs/decisions/2026-12-04-0930-first-ruling.md"),
                [f"{name}: the file left the tree after its landing; {cure}"]),
        }
        for case, (change, lines) in cases.items():
            with self.subTest(case=case):
                self.git("checkout", "-q", "--detach", landed)
                change()
                self.refused(self.fold("--base", landed, "--head", self.commit()), *lines)
        # A revert of the commit that brought the two files takes them out, and is refused for each.
        self.git("checkout", "-q", "--detach", landed)
        self.git("revert", "--no-edit", landed)
        self.refused(self.fold("--base", landed), f"{name}: the file left the tree after its landing; {cure}",
                     f"docs/decisions/{self.TEN[0]}: the file left the tree after its landing; {cure}")
        self.git("checkout", "-q", "--detach", landed)
        self.entry(("2026-12-04-1100-first-ruling-corrected.md", "The ruling of 09:00 is corrected. Reason: one.\n"))
        self.assertEqual(self.fold("--base", landed, "--head", self.commit()).returncode, 0)

    def test_a_head_s_own_entry_files_are_held_to_the_form(self):
        self.entry(("no-time.md", self.RULING), ("2026-12-04-0900-a.md", self.RULING + "\nTwo paragraphs.\n"))
        head = self.commit()
        self.refused(self.fold("--base", self.base, "--head", head),
                     "docs/decisions/2026-12-04-0900-a.md: line 2 is blank, and an entry is one paragraph",
                     f"docs/decisions/no-time.md: {self.NAMED}")
        self.git("rm", "-q", "-r", "docs/decisions")
        self.write(f"elsewhere/{self.NINE[0]}", self.NINE[1])
        (self.repo / "docs/decisions").mkdir()
        (self.repo / "docs/decisions" / self.NINE[0]).symlink_to(f"../../elsewhere/{self.NINE[0]}")
        self.refused(self.fold("--base", self.base, "--head", self.commit()),
                     f"docs/decisions/{self.NINE[0]}: an entry is a regular file, and this is none")
        shutil.rmtree(self.repo / "docs/decisions")
        (self.repo / "docs/decisions").symlink_to("../elsewhere")
        self.refused(self.fold("--base", self.base, "--head", self.commit()),
                     "docs/decisions: the entry files stand in a directory of the tree, and this is none")

    def test_a_base_or_a_head_that_names_no_commit_gives_no_verdict(self):
        for args in (("--base", "no-such-commit"), ("--base", self.base, "--head", "no-such-commit")):
            result = self.fold(*args)
            self.assertEqual((result.returncode, result.stdout), (2, ""), result.stderr)
            self.assertIn("fold-decisions: git rev-parse", result.stderr)
        # A base that shares no history with the head has no commit the head left it at.
        self.git("checkout", "-q", "--orphan", "apart")
        apart = self.commit({self.RECORD: self.STANDING}, message="a root of another history")
        result = self.fold("--base", apart, "--head", self.base)
        self.assertEqual((result.returncode, result.stdout), (2, ""), result.stderr)
        self.assertIn("fold-decisions: git merge-base", result.stderr)
        # A branch with no commit gives `--joined` no commit to read.
        self.git("checkout", "-q", "--orphan", "unborn")
        result = self.fold("--joined")
        self.assertEqual((result.returncode, result.stdout), (2, ""), result.stderr)
        self.assertIn("fold-decisions: git rev-parse", result.stderr)

    def test_a_run_names_one_mode_and_a_head_only_beside_a_base(self):
        self.entry(self.NINE)
        for args in ((), ("--write", "--check"), ("--landing", "--write"), ("--check", "--base", self.base),
                     ("--joined", "--check"), ("--joined", "--head", "HEAD"),
                     ("--head", "HEAD"), ("--write", "--head", "HEAD")):
            with self.subTest(args=args):
                result = self.fold(*args)
                self.assertEqual((result.returncode, result.stdout), (2, ""), result.stderr)
                self.assertIn("name one of --write, --landing, --check, --joined and --base BASE; --head goes with "
                              "--base", result.stderr)
                self.assertEqual(self.record(), self.STANDING)

    def test_the_fold_reads_the_whole_tree_from_a_directory_inside_it(self):
        self.entry(self.NINE)
        (self.repo / "docs/inner").mkdir()
        result = self.fold("--write", cwd=self.repo / "docs/inner")
        self.assertEqual((result.returncode, result.stderr), (0, ""))
        self.assertEqual(self.record(), self.folded(self.NINE))

    # What the fold says of a merge commit: the merge, the commit it merges in, its first parent and where that
    # parent stands.
    MERGES = "{} merges {} into {}, {}, so it is held as "
    ON_LINE = "a commit of origin/main's first-parent line"
    STACKED = "a merge commit whose first parents reach origin/main's first-parent line through merge commits alone"
    NO_MAIN = "in a clone with no origin/main"
    OFF_LINE = ("a commit that neither stands on origin/main's first-parent line nor reaches it through merge "
                "commits alone")
    UNFOLDED = ("a landing runs `scripts/fold-decisions.py --landing` on each of its merges and commits the record "
                "with the merge, a head merges another head on top of a commit of its own, and where the main branch "
                "moved forward to a head's merge with no merge commit of a landing, the fold of the next landing "
                "writes the file")

    def lands(self, merge, side, first=None, where=ON_LINE):
        """What the fold says of merge, a landing's merge of side into first; first is the base where left out."""
        return self.MERGES.format(merge[:12], side[:12], (first or self.base)[:12], where) + "a landing's merge"

    def heads(self, merge, side, first):
        """What the fold says of merge, a head's merge of side into its own commit first."""
        return (self.MERGES.format(merge[:12], side[:12], first[:12], self.OFF_LINE)
                + "a head's merge and its entry files may wait for a landing")

    def joined(self, *entries):
        """Merge a head that adds entries into the main branch, unfolded; return (the merge, the head's commit)."""
        self.git("update-ref", "refs/remotes/origin/main", self.base)
        self.git("checkout", "-q", "-b", "head")
        self.entry(*entries)
        head = self.commit()
        self.git("checkout", "-q", "--detach", self.base)
        self.git("merge", "-q", "--no-ff", "--no-edit", "head")
        return self.git("rev-parse", "HEAD"), head

    def waits(self, held, *entries):
        """The lines `--joined` refuses a landing's merge with, one for each of entries; held is what it says of it."""
        return [f"docs/decisions/{name}: the record gives this file no bullet, and {held}; {self.UNFOLDED}"
                for name, *_ in entries]

    def test_a_landing_s_merge_is_refused_for_each_entry_file_that_waits_and_passes_behind_its_fold(self):
        merge, head = self.joined(self.NINE, self.TEN)
        self.refused(self.fold("--joined"), *self.waits(self.lands(merge, head), self.NINE, self.TEN))
        # The commit is read and never the work tree: the fold that stands uncommitted folds nothing of the commit.
        self.assertEqual(self.fold("--landing").returncode, 0)
        self.assertEqual(self.fold("--check").stdout, "fold-decisions: the record is the fold of the tree's 2 entry "
                                                      "files\n")
        self.refused(self.fold("--joined"), *self.waits(self.lands(merge, head), self.NINE, self.TEN))
        # A record that is the fold of a part of the files, as a second merge with no fold of its own leaves it.
        self.write(self.RECORD, self.folded(self.NINE))
        self.git("commit", "-q", "-a", "--amend", "--no-edit")
        merge = self.git("rev-parse", "HEAD")
        self.refused(self.fold("--joined"), *self.waits(self.lands(merge, head), self.TEN))
        self.assertEqual(self.fold("--landing").returncode, 0)
        self.git("commit", "-q", "-a", "--amend", "--no-edit")
        merge = self.git("rev-parse", "HEAD")
        passed = f"fold-decisions: {self.lands(merge, head)}: the record is the fold of the tree's 2 entry files\n"
        result = self.fold("--joined")
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, passed, ""))
        # An entry file that stands in the work tree and in no commit waits there, and the commit holds none of it.
        self.entry(("2026-12-04-0930-third-ruling.md", self.RULING))
        self.assertIn("but for docs/decisions/2026-12-04-0930-third-ruling.md", self.fold("--check").stdout)
        result = self.fold("--joined")
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, passed, ""))

    def test_a_merge_in_a_clone_with_no_origin_main_is_held_as_a_landing_s_merge(self):
        merge, head = self.joined(self.NINE)
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        self.refused(self.fold("--joined"), *self.waits(self.lands(merge, head, where=self.NO_MAIN), self.NINE))

    def test_a_landing_s_merge_is_held_as_one_where_origin_main_names_it_and_where_landings_stack(self):
        merge, head = self.joined(self.NINE)
        refusal = self.waits(self.lands(merge, head), self.NINE)
        self.refused(self.fold("--joined"), *refusal)
        # The run on the main branch's tip behind the landing: `origin/main` names the merge and so holds each
        # commit of it, the side it merged in as well.
        self.git("update-ref", "refs/remotes/origin/main", merge)
        self.refused(self.fold("--joined"), *refusal)
        # The main branch moved on by a commit and by a further landing; the commit at `HEAD` is held the same.
        self.git("checkout", "-q", "-b", "later", merge)
        later = self.commit({"elsewhere.txt": "main moves\n"})
        self.git("checkout", "-q", "-b", "second", self.base)
        self.entry(self.TEN)
        second = self.commit()
        self.git("checkout", "-q", "--detach", later)
        self.git("merge", "-q", "--no-ff", "--no-edit", "second")
        stacked = self.git("rev-parse", "HEAD")
        self.git("update-ref", "refs/remotes/origin/main", stacked)
        self.git("checkout", "-q", "--detach", merge)
        self.refused(self.fold("--joined"), *refusal)
        # A landing's second merge stands on its first, which `origin/main` does not name yet.
        self.git("update-ref", "refs/remotes/origin/main", self.base)
        self.git("checkout", "-q", "--detach", merge)
        self.git("merge", "-q", "--no-ff", "--no-edit", "second")
        both = self.git("rev-parse", "HEAD")
        self.refused(self.fold("--joined"),
                     *self.waits(self.lands(both, second, merge, self.STACKED), self.NINE, self.TEN))
        # A merge on a commit that is no merge and that `origin/main` does not name stands on a head's commit.
        self.git("checkout", "-q", "--detach", later)
        self.git("merge", "-q", "--no-ff", "--no-edit", "second")
        apart = self.git("rev-parse", "HEAD")
        result = self.fold("--joined")
        self.assertEqual((result.returncode, result.stderr), (0, ""), result.stdout)
        self.assertIn(f"fold-decisions: {self.heads(apart, second, later)}: ", result.stdout)

    def test_a_commit_that_is_no_landing_s_merge_passes_with_the_entry_files_that_wait(self):
        waiting = (": the record is the fold of the tree's 1 entry file but for "
                   f"docs/decisions/{self.NINE[0]}, which the fold of a landing adds\n")
        self.git("update-ref", "refs/remotes/origin/main", self.base)
        self.git("checkout", "-q", "-b", "head")
        self.entry(self.NINE)
        head = self.commit()
        result = self.fold("--joined")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, f"fold-decisions: {head[:12]} is no merge commit, so its entry files may wait for a "
                             f"landing{waiting}", ""))
        # The head's own merge of main: it stands on the head's commit.
        self.git("checkout", "-q", "main")
        moved = self.commit({"elsewhere.txt": "main moves\n"})
        self.git("update-ref", "refs/remotes/origin/main", moved)
        self.git("checkout", "-q", "head")
        self.git("merge", "-q", "--no-edit", "main")
        merge = self.git("rev-parse", "HEAD")
        passed = (0, f"fold-decisions: {self.heads(merge, moved, head)}{waiting}", "")
        result = self.fold("--joined")
        self.assertEqual((result.returncode, result.stdout, result.stderr), passed)
        # The same merge where `origin/main` names an older commit than the one merged in.
        self.git("update-ref", "refs/remotes/origin/main", self.base)
        result = self.fold("--joined")
        self.assertEqual((result.returncode, result.stdout, result.stderr), passed)
        # The same merge behind the head's landing: `origin/main` holds the head's commit, and its first-parent
        # line, the commits it named, does not.
        self.git("checkout", "-q", "--detach", moved)
        self.git("merge", "-q", "--no-ff", "--no-edit", merge)
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.git("checkout", "-q", "--detach", merge)
        result = self.fold("--joined")
        self.assertEqual((result.returncode, result.stdout, result.stderr), passed)
        # A landing that moves the main branch forward to the head's merge makes no merge commit, so `origin/main`
        # names the head's merge and its first-parent line runs through the head's commit. The parents mirror those
        # of a landing's merge, and the commit that passed the gate is held as one, where `--landing` writes nothing.
        self.git("update-ref", "refs/remotes/origin/main", merge)
        self.refused(self.fold("--joined"), *self.waits(self.lands(merge, moved, head), self.NINE))
        result = self.fold("--landing")
        self.assertEqual((result.returncode, result.stderr), (0, ""), result.stdout)
        self.assertIn("nothing is written", result.stdout)
        # A landing's merge on top of that tip, while `origin/main` names the commit ahead of it: the walk ends at
        # the head's commit, and the merge passes as a head's with its file waiting.
        self.git("update-ref", "refs/remotes/origin/main", moved)
        self.git("checkout", "-q", "-b", "next", self.base)
        self.entry(self.TEN)
        later = self.commit()
        self.git("checkout", "-q", "--detach", merge)
        self.git("merge", "-q", "--no-ff", "--no-edit", later)
        result = self.fold("--joined")
        self.assertEqual((result.returncode, result.stderr), (0, ""), result.stdout)
        above = self.git("rev-parse", "HEAD")
        self.assertIn(f"fold-decisions: {self.heads(above, later, merge)}: ", result.stdout)
        # Once `origin/main` names the tip, the merge on top of it stands on the line and is held as a landing's.
        self.git("update-ref", "refs/remotes/origin/main", merge)
        self.refused(self.fold("--joined"), *self.waits(self.lands(above, later, merge), self.NINE, self.TEN))
        self.git("update-ref", "refs/remotes/origin/main", self.base)
        # A head that merges another head, as a stacked head takes the head under it: neither side is a commit
        # of `origin/main`, and both heads' entry files wait.
        self.git("checkout", "-q", "-b", "child", self.base)
        self.entry(self.TEN)
        child = self.commit()
        self.git("merge", "-q", "--no-edit", head)
        merge = self.git("rev-parse", "HEAD")
        result = self.fold("--joined")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, f"fold-decisions: {self.heads(merge, head, child)}: the record is the fold of the "
                             f"tree's 2 entry files but for docs/decisions/{self.NINE[0]}, "
                             f"docs/decisions/{self.TEN[0]}, which the fold of a landing adds\n", ""))
        # A head with no commit of its own that merges another head with `--no-ff` has a landing's shape.
        self.git("checkout", "-q", "--detach", self.base)
        self.git("merge", "-q", "--no-ff", "--no-edit", head)
        merge = self.git("rev-parse", "HEAD")
        self.refused(self.fold("--joined"), *self.waits(self.lands(merge, head), self.NINE))
        # A commit whose tree holds neither a record nor an entry file.
        self.git("rm", "-q", "-r", self.RECORD, "docs/decisions")
        bare = self.commit()
        result = self.fold("--joined")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, f"fold-decisions: {bare[:12]} is no merge commit, so its entry files may wait for a "
                             "landing: the tree holds no record and no entry file\n", ""))

    def test_a_joined_commit_is_refused_for_what_a_check_of_its_tree_refuses(self):
        self.joined(self.NINE)
        self.write(self.RECORD, self.folded(self.NINE).replace("lines 1 to 7 ", "lines 1 to 6 "))
        self.git("commit", "-q", "-a", "--amend", "--no-edit")
        stale = ("docs/DECISIONS.md:10: the fold line is not the one the fold writes over the lines it counts: the "
                 "standing text or the fold line was changed by hand")
        self.refused(self.fold("--joined"), stale)
        # A commit that is no merge is held to the same refusals.
        self.git("checkout", "-q", "--detach", "head")
        self.commit({self.RECORD: self.folded(self.NINE).replace("lines 1 to 7 ", "lines 1 to 6 ")})
        self.refused(self.fold("--joined"), stale)
        self.git("checkout", "-q", "--detach", "head")
        self.commit({"docs/decisions/no-time.md": self.RULING})
        self.refused(self.fold("--joined"), f"docs/decisions/no-time.md: {self.NAMED}")

    def checkout_tree(self):
        """Copy this checkout's record and entry files into the repository; return the record's standing text."""
        record = (ROOT / self.RECORD).read_bytes().decode()
        self.write(self.RECORD, record)
        for path in sorted((ROOT / "docs/decisions").iterdir()):
            self.write(f"docs/decisions/{path.name}", path.read_bytes())
        last = re.fullmatch(r"<!-- fold: lines 1 to (\d+) .*\n", record.splitlines(keepends=True)[-1])
        return "".join(record.splitlines(keepends=True)[:int(last.group(1))]) if last else record

    def test_this_checkout_s_record_is_the_fold_of_its_entry_files_or_waits_for_some(self):
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        result = subprocess.run((sys.executable, str(self.FOLD), "--check"), cwd=ROOT, env=env, text=True,
                                capture_output=True)
        self.assertEqual((result.returncode, result.stderr), (0, ""), result.stdout)

    def test_this_checkout_s_head_holds_every_entry_file_s_bullet_where_it_is_a_landing_s_merge(self):
        """Outside a `pull_request` run the checkout's head may be the merge that a landing's gate checks out.

        The verdict goes to the run's log, so a pass says how the head was held.
        """
        if os.environ.get("GITHUB_EVENT_NAME") == "pull_request":
            self.skipTest("the checkout is a pull request's test merge, which is held as a head")
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        result = subprocess.run((sys.executable, str(self.FOLD), "--joined"), cwd=ROOT, env=env, text=True,
                                capture_output=True)
        self.assertEqual((result.returncode, result.stderr), (0, ""), result.stdout)
        print(f"\n{result.stdout}", end="", file=sys.stderr)

    def test_the_fold_keeps_every_byte_of_this_checkout_s_standing_text(self):
        standing = self.checkout_tree()
        self.assertEqual(self.fold("--write").returncode, 0)
        self.assertTrue(self.record().startswith(standing))
        self.assertEqual(sum(line.startswith("- ") for line in self.record()[len(standing):].splitlines()),
                         len(list((ROOT / "docs/decisions").iterdir())))
        shutil.rmtree(self.repo / "docs/decisions")
        self.write(self.RECORD, standing)
        self.written(standing, "the fold leaves docs/DECISIONS.md as it stands, with 0 entry files")

    def test_a_pull_request_s_test_merge_adds_entry_files_and_leaves_the_record(self):
        """In a `pull_request` run the checkout is the test merge, whose first parent is the base it merged into."""
        if os.environ.get("GITHUB_EVENT_NAME") != "pull_request":
            self.skipTest("no pull request's test merge is checked out")
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        result = subprocess.run((sys.executable, str(self.FOLD), "--base", "HEAD^1", "--head", "HEAD"), cwd=ROOT,
                                env=env, text=True, capture_output=True)
        self.assertEqual((result.returncode, result.stderr), (0, ""), result.stdout)

    def checkout_cases(self, event=None):
        """Run the cases that read this checkout in a child interpreter whose checkout is the repository.

        The child runs a copy of this script beside a copy of the fold, both under the repository's `scripts/`
        and in no commit of it. event is the child's `GITHUB_EVENT_NAME`; with none the child has no such name.
        """
        cases = (DecisionFold.test_this_checkout_s_record_is_the_fold_of_its_entry_files_or_waits_for_some,
                 DecisionFold.test_this_checkout_s_head_holds_every_entry_file_s_bullet_where_it_is_a_landing_s_merge,
                 DecisionFold.test_a_pull_request_s_test_merge_adds_entry_files_and_leaves_the_record)
        (self.repo / "scripts").mkdir(exist_ok=True)
        for script in (Path(__file__).resolve(), self.FOLD):
            shutil.copy(script, self.repo / "scripts" / script.name)
        return subprocess.run(
            (sys.executable, str(self.repo / "scripts" / Path(__file__).name), *(case.__qualname__ for case in cases)),
            env={**self.env, **({"GITHUB_EVENT_NAME": event} if event else {})}, capture_output=True, text=True)

    def test_the_checkout_s_cases_refuse_a_landing_s_merge_whose_entry_file_waits_and_pass_it_as_a_test_merge(self):
        # One commit is both: the merge of a head's entry file into the main branch with the record as the main
        # branch held it. A landing commits its fold with that merge, and a pull request's test merge waits for it.
        merge, head = self.joined(self.NINE)
        result = self.checkout_cases()
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(f"refuses docs/decisions/{self.NINE[0]}: the record gives this file no bullet, and "
                      f"{self.lands(merge, head)};", result.stderr)
        # A run that names itself a pull request's skips the one case that holds a landing's merge.
        result = self.checkout_cases("pull_request")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("\nOK (skipped=1)\n", result.stderr)
        self.assertNotIn("fold-decisions:", result.stderr)
        # The landing's fold, committed with the merge: the gate's run passes it and says what it held, and a
        # run that names itself a pull request's refuses the commit as a head that changes the record.
        self.assertEqual(self.fold("--landing").returncode, 0)
        self.git("commit", "-q", "-a", "--amend", "--no-edit")
        merge = self.git("rev-parse", "HEAD")
        self.assertEqual(self.record(), self.folded(self.NINE))
        result = self.checkout_cases()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"\nfold-decisions: {self.lands(merge, head)}: the record is the fold of the tree's 1 entry "
                      "file\n", result.stderr)
        self.assertIn("\nOK (skipped=1)\n", result.stderr)
        result = self.checkout_cases("pull_request")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("refuses docs/DECISIONS.md: the head changes the record at line 8; a head adds its entry as a "
                      "file", result.stderr)


# The list of subjects in the small trees of `ArtifactMap` and `SubjectLists`.
SUBJECTS = "verification/kani/subjects.json"
# The source directory of the crate in the small tree of `SubjectLists`.
HARNESS_SOURCE = "crates/a/src/"
# The source directory of the crate in its second small tree, `WALKED`.
WALKED_SOURCE = "crates/w/src/"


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
        # An entry with `listed_in` passes where each pattern matches a tracked file that an entry of `maps` takes.
        subjects = {SUBJECTS: "{}\n"}

        def listed(text):
            text["maps"][1].update(listed_in=[SUBJECTS])
            text["maps"].append({"kind": "subjects", "files": [SUBJECTS]})

        self.assertEqual(self.faults(listed, **subjects), [])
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
            "the key rust_imports, which the reader refuses": (
                lambda text: text["maps"][1].update(rust_imports=True), {},
                ('maps entry "harness"', "no key outside")),
            "listed_in that is no list": (
                lambda text: text["maps"][1].update(listed_in=SUBJECTS), subjects,
                ('maps entry "harness"', "under `listed_in` a list of patterns")),
            "listed_in with no pattern": (
                lambda text: text["maps"][1].update(listed_in=[]), subjects,
                ('maps entry "harness"', "under `listed_in` a list of patterns")),
            "a pattern of listed_in that is no text": (
                lambda text: text["maps"][1].update(listed_in=[1]), subjects,
                ('maps entry "harness"', "under `listed_in` a list of patterns")),
            "a list that left the tree": (
                lambda text: (listed(text), text["maps"][1]["listed_in"].append("verification/loom/subjects.json")),
                subjects,
                ('maps entry "harness"', '"verification/loom/subjects.json" of `listed_in` matches no tracked file')),
            "a list that no entry of maps matches": (
                lambda text: text["maps"][1].update(listed_in=[SUBJECTS]), subjects,
                ('maps entry "harness"', f"`listed_in` takes {SUBJECTS}, which no entry of `maps` matches")),
            "a key outside an entry's": (
                lambda text: text["records"][0].update(judges=["case list"]), {}, ('records entry "record"',)),
            "an entry with no pattern": (
                lambda text: text["records"][0].update(files=[]), {}, ('records entry "record"',)),
            "a map that is no JSON": (None, {ARTIFACT_MAP: "{"}, (ARTIFACT_MAP,)),
            "a judge with no entry of tools": (None, judge, ("scripts/judge-herd.py", "`tools`")),
            "the decision fold with no entry of tools": (
                None, {"scripts/fold-decisions.py": "pass\n"}, ("scripts/fold-decisions.py", "`tools`")),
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


class SubjectLists(unittest.TestCase):
    """`scripts/subject-lists.py` makes each list of an entry with `listed_in` from the files that the entry
    matches and their imports, and its check refuses a list that differs."""
    MAP = {"maps": [
        {"kind": "subjects", "files": [SUBJECTS]},
        {"kind": "harness", "files": ["**/*.rs"], "holds": "#\\[proof\\]", "listed_in": [SUBJECTS]},
        {"kind": "note", "files": ["crates/a/src/*.txt"], "holds": "#\\[proof\\]", "listed_in": [SUBJECTS]}]}
    # Each file with a `#[proof]` line is a harness. The other files are the modules that the imports reach or
    # must not reach.
    TREE = {
        "build.rs": "#[proof]\nfn f() {}\n",
        "crates/a/tests/it.rs": "use crate::tes::a::src::ring;\n#[proof]\nfn f() {}\n",
        HARNESS_SOURCE + "bare.rs": "use child::item;\n#[proof]\nfn f() {}\n",
        HARNESS_SOURCE + "lib.rs": "use crate::ring;\nmod verification;\n#[proof]\nfn g() {}\n",
        HARNESS_SOURCE + "plain.rs": "use crate::deep;\n#[proof]\nfn f() {}\n// mod verification\n",
        HARNESS_SOURCE + "notes.txt": "use crate::ring;\n#[proof]\n",
        HARNESS_SOURCE + "ring.rs": (
            "use crate::elsewhere::Unread;\npub fn push() {}\nmod verification {\n    use super::push;\n"
            "    use super::super::outside::Shared;\n    use super::elsewhere::Unread;\n"
            "    use crate::net::frame::Frame;\n    #[proof]\n"
            "    fn holds() { crate::deep::leaf::check(); }\n}\n"),
        HARNESS_SOURCE + "ring_kani.rs": (
            "use crate::{net as wire, deep::leaf};\nuse crate::outside::Thing;\n"
            "use super::ring::{self, Ring as R};\nmod verification {}\n#[proof]\nfn f() {}\n"),
        HARNESS_SOURCE + "deep/leaf_kani.rs": (
            "use super::leaf::check;\nuse crate::net::frame;\nuse crate::tests::fixture;\nmod proofs {\n"
            "    use super::super::other::thing;\n    #[proof]\n"
            "    fn f() { crate::deep::leaf_kani::helper(); super::super::super::leaf_kani::below::f(); }\n}\n"),
        HARNESS_SOURCE + "net/frame/wire.rs": (
            "mod verification {\n    use crate::net::frame::Frame;\n    #[proof]\n    fn f() {}\n}\n"),
        # A crate's root file with a block: `lib.rs` of a second crate and `main.rs` of the first.
        "crates/b/src/lib.rs": (
            "mod verification {\n    use super::part::Thing;\n    use super::part::shared::Thing as Shared;\n"
            "    // super::super::spare::f, as the reader counts\n    #[proof]\n    fn f() {}\n}\n"),
        "crates/b/src/spare.rs": "pub fn f() {}\n",
        HARNESS_SOURCE + "main.rs": (
            "mod verification {\n    use super::outside::Thing;\n    #[proof]\n    fn f() {}\n}\n"),
        # A block with a closing brace in each kind of comment and literal ahead of its import, and an import
        # behind the block's end.
        HARNESS_SOURCE + "quoted.rs": (
            'mod verification {\n    const END: &str = "}\\"";\n    // a brace } in a comment\n'
            "    const ENDS: [char; 3] = ['\\'','}', '{'];\n    const RAW: &str = r#\"\"}\"#;\n"
            "    /* } */ use crate::deep::leaf::check;\n    #[proof]\n    fn f() {}\n}\n"
            "use crate::elsewhere::Unread;\n"),
        # A module with a keyword's name, which a path writes as a raw identifier.
        HARNESS_SOURCE + "raw.rs": (
            "use crate::r#type::Thing;\n#[proof]\nfn f() { super::r#match::go(); crate::r#type::go(); }\n"),
        HARNESS_SOURCE + "type.rs": 'pub fn f() {}\n#[path = "owed.rs"]\nmod lent;\n',
        HARNESS_SOURCE + "match.rs": "pub fn f() {}\n",
        HARNESS_SOURCE + "r.rs": "pub fn f() {}\n",
        # A file whose only words `mod verification` stand in a longer name and in a comment.
        HARNESS_SOURCE + "helped.rs": (
            "use crate::outside::Thing;\nmod verification_helpers {\n    use crate::elsewhere::Unread;\n}\n"
            "// mod verification { crate::tests::fixture }\n#[proof]\nfn f() {}\n"),
        # The words of the block's declaration in a longer name, in a comment and in a string ahead of it.
        HARNESS_SOURCE + "named.rs": (
            "mod verification_helpers {\n    use crate::elsewhere::Unread;\n}\n"
            "// mod verification { use crate::tests::fixture; }\n"
            'const WORDS: &str = "mod verification { crate::outside::Thing }";\n'
            "mod verification {\n    use crate::deep::leaf::check;\n    #[proof]\n    fn f() {}\n}\n"),
        # A crate's root file with no block, read whole, whose harness stands two modules deep.
        "crates/c/src/lib.rs": (
            "mod proofs {\n    mod inner {\n        use super::super::ring::Ring;\n        #[proof]\n"
            "        fn f() {}\n    }\n}\n"),
        "crates/c/src/ring.rs": "pub fn f() {}\n",
        HARNESS_SOURCE + "deep/worded.rs": (
            "// The harness and the ring use one layout.\nuse super::{leaf::check};\n"
            "// Both use the other.\n    pub(crate) use super::{other};\n#[proof]\nfn f() {}\n"),
        # A group with a brace, a comma and a semicolon in its comments, one of them nested in another.
        HARNESS_SOURCE + "grouped.rs": (
            "use crate::{deep /* } */, outside};\nuse crate::{\n"
            "    elsewhere, // a brace } and a semicolon ; in a line comment\n"
            "    net /* a comma, in /* a nested */ comment, */ as wire,\n};\n#[proof]\nfn f() {}\n"),
        # A block with a semicolon and a brace in the comments between its name and its brace, and a
        # declaration with a brace in the comment ahead of its semicolon.
        HARNESS_SOURCE + "between.rs": (
            "use crate::elsewhere::Unread;\nmod verification /* ; */ // {\n{\n"
            "    use crate::deep::leaf::check;\n    #[proof]\n    fn f() {}\n}\n"),
        HARNESS_SOURCE + "declared.rs": "use crate::deep;\nmod verification /* { */;\n#[proof]\nfn f() {}\n",
        # A block with a brace behind an escaped quote in a string, a lifetime ahead of its import and a
        # character literal behind it, and a brace in a byte string and in a raw byte string that holds a
        # quote.
        HARNESS_SOURCE + "lifetime.rs": (
            "mod verification {\n    const QUOTE: &str = \"\\\" }\";\n"
            "    fn held<'a>(text: &'a str) -> &'a str { text }\n"
            "    use crate::deep::leaf::check;\n    const TICK: char = 'x';\n    const BYTES: &[u8] = b\"}\";\n"
            "    const RAW: &[u8] = br#\"}\" {\"#;\n    #[proof]\n    fn f() {}\n}\nuse crate::elsewhere::Unread;\n"),
        # A block comment that the file's end cuts, with a declaration in it.
        HARNESS_SOURCE + "open.rs": "use crate::deep;\n#[proof]\nfn f() {}\n/* use crate::{elsewhere};",
        # A path in a comment and one in a string.
        HARNESS_SOURCE + "written.rs": (
            "// The harness reads crate::outside::Thing.\n"
            'const WORDS: &str = "super::elsewhere::Unread";\n#[proof]\nfn f() {}\n'),
        # A path with comments between its segments.
        HARNESS_SOURCE + "cut.rs": "#[proof]\nfn f() { crate::deep /* a */ :: /* b */ leaf::check(); }\n",
        # Files that a `mod` item names by a `path` attribute. `moved.rs` is the module `elsewhere::model`,
        # and the files that it declares by name stand beside it, one module below. `elsewhere.rs` also
        # holds the words of an item in a comment, a value in a comment inside an attribute, an item and a
        # block that no build compiles, and a test module in a file of another name.
        HARNESS_SOURCE + "elsewhere.rs": (
            'pub fn f() {}\n// #[path = "decoy.rs"] mod model;\n#[cfg(test)]\n'
            '#[path /* = "decoy.rs" */ = "moved.rs"]\nmod model;\n'
            '#[cfg(any())]\n#[path = "decoy.rs"]\nmod unbuilt;\n'
            '#[cfg(false)]\nmod off {\n    #[path = "../../inline/kept.rs"]\n    mod held;\n}\n'
            '#[cfg(test)]\n#[path = "checks.rs"]\nmod tests;\n'),
        HARNESS_SOURCE + "moved.rs": (
            "use super::{Unread};\nuse super::super::outside::Thing;\nuse super::deep::leaf::check;\n"
            "mod child;\nmod kin;\nmod r#loop;\n"
            '#[path = "far.rs"]\nmod far;\n#[path = "far_tests.rs"]\nmod far_cases;\n'
            '#[path = "moved.rs"]\nmod again;\n#[proof]\nfn f() {}\n'),
        # `child.rs`, which `moved.rs` declares by name, names a file by a value of its own.
        HARNESS_SOURCE + "child.rs": (
            "use super::super::outside::Thing;\nmod grand;\n"
            '#[path = "sent.rs"]\nmod sent;\n#[proof]\nfn f() {}\n'),
        HARNESS_SOURCE + "sent.rs": "use super::super::grand::f;\n#[proof]\nfn g() {}\n",
        HARNESS_SOURCE + "child/grand.rs": "use super::super::super::outside::Thing;\n#[proof]\nfn f() {}\n",
        HARNESS_SOURCE + "kin/mod.rs": "mod leaf;\npub fn f() {}\n",
        HARNESS_SOURCE + "kin/leaf.rs": "use super::super::super::outside::Thing;\n#[proof]\nfn f() {}\n",
        HARNESS_SOURCE + "far.rs": "use super::super::outside::Thing;\n#[proof]\nfn f() {}\n",
        # An item in an inline block of a file that is no `mod.rs`, its one attribute with a comment ahead of
        # the value, and an item in a block of a `mod.rs`, which also holds an item with one file for each of
        # two targets and a block with a value of its own.
        HARNESS_SOURCE + "deep.rs": (
            'pub fn f() {}\nmod inline {\n    #[path /* the file */ = "kept.rs"]\n    mod held;\n}\n'),
        HARNESS_SOURCE + "net/mod.rs": (
            "use super::outside::Thing;\n#[proof]\nfn f() {}\n"
            'mod inline {\n    #[path = "kept.rs"]\n    mod held;\n}\n'
            '#[cfg_attr(unix, path = "unix.rs")]\n#[cfg_attr(windows, path = "windows.rs")]\npub mod platform;\n'
            '#[path = "../deep"]\nmod borrowed {\n    mod lent;\n}\n'),
        HARNESS_SOURCE + "reaches.rs": (
            "#[proof]\nfn f() {\n    crate::deep::inline::held::f();\n    crate::net::inline::held::f();\n"
            "    crate::net::platform::f();\n    crate::net::borrowed::lent::f();\n    crate::r#type::lent::f();\n"
            "    crate::decoy::f();\n    crate::inline::kept::f();\n    crate::moved::f();\n"
            "    crate::child::sent::f();\n}\n"),
        HARNESS_SOURCE + "below.rs": (
            "#[proof]\nfn f() {\n    crate::elsewhere::model::f();\n    crate::elsewhere::tests::f();\n}\n"),
        # A harness outside `src/` that an item of the crate names, and a file of the first crate that an
        # item of the second names.
        HARNESS_SOURCE + "outside.rs": 'pub fn f() {}\n#[path = "../shared/model.rs"]\nmod model;\n',
        "crates/a/shared/model.rs": "use super::below::Thing;\n#[proof]\nfn f() {}\n",
        "crates/b/src/part.rs": 'pub fn f() {}\n#[path = "../../a/src/type.rs"]\nmod shared;\n',
        # A third crate, whose `host.rs` names each of its files by a `path` value. Two values are raw strings,
        # one plain and one with a mark, one item stands under a `cfg_attr` that holds the words of a
        # condition that no build meets, and one item names two files, one of them a harness. `twice.rs` is
        # named by a value of `host.rs` and by its name in `lib.rs`, and names a file by a value of its own;
        # `pool/mod.rs` is named by a value alone and declares `pool/fish.rs` by name. `lib.rs` also names
        # `aside.rs` by a value and declares `pool/fish.rs` in a block with a value. Three items have their
        # one value inside a `cfg_attr`, with a file at the item's default place too: `sync` in the root
        # file, `deep` in `pool/mod.rs`, which a value names, and the block `shelf` of `host.rs`. The default
        # file of `deep` declares a file by name, and `extra.rs` stands at the default place of the item
        # that names `aside.rs` by a plain value.
        "crates/d/src/lib.rs": (
            'mod host;\nmod twice;\n#[path = "aside.rs"]\nmod extra;\n'
            '#[path = "pool"]\nmod pond {\n    mod fish;\n}\n'
            '#[cfg_attr(loom, path = "sync_loom.rs")]\nmod sync;\n#[path = "cafe.rs"]\nmod caf\u00e9;\n'),
        "crates/d/src/host.rs": (
            'pub fn f() {}\n#[path = r"plain_raw.rs"]\nmod alias;\n#[path = r#"marked_raw.rs"#]\nmod marked;\n'
            '#[cfg_attr(any(), cfg(any()))]\n#[path = "kept_under.rs"]\nmod kept;\n'
            '#[cfg_attr(kani, path = "twin_kani.rs")]\n#[cfg_attr(not(kani), path = "twin.rs")]\nmod twin;\n'
            '#[path = "twice.rs"]\nmod again;\n#[path = "pool/mod.rs"]\nmod lake;\n'
            '#[cfg_attr(loom, path = "alt")]\nmod shelf {\n    mod item;\n}\n'),
        "crates/d/src/twice.rs": 'use super::spare::f;\n#[path = "lent.rs"]\nmod lent;\n#[proof]\nfn g() {}\n',
        "crates/d/src/pool/mod.rs": (
            'mod fish;\npub fn f() {}\n#[cfg_attr(loom, path = "deep_loom.rs")]\nmod deep;\n'),
        **{"crates/d/src/" + name: "pub fn f() {}\n" for name in (
            "alt/item.rs", "aside.rs", "extra.rs", "host/shelf/item.rs", "lent.rs", "pool/deep/kid.rs",
            "pool/deep_loom.rs", "pool/fish.rs", "spare.rs", "sync.rs", "sync_loom.rs")},
        "crates/d/src/pool/deep.rs": "mod kid;\npub fn f() {}\n",
        "crates/d/src/twin_kani.rs": "use crate::host::twin::Thing;\n#[proof]\nfn f() {}\n",
        "crates/d/src/twin.rs": "pub struct Thing;\n",
        "crates/d/src/kept_under.rs": "use super::f;\n#[proof]\nfn g() {}\n",
        # A qualified path with a segment outside ASCII, and a module whose name is the ASCII start of it.
        # The root file names the first module's file by a value, since rustc loads no file by such a name.
        "crates/d/src/reads.rs": (
            "#[proof]\nfn f() {\n    crate::caf\u00e9::check();\n    crate::twice::f();\n"
            "    crate::twice::lent::f();\n    crate::pool::fish::f();\n    crate::aside::f();\n"
            "    crate::sync::f();\n    crate::host::lake::deep::f();\n    crate::host::shelf::item::f();\n"
            "    crate::extra::f();\n}\n"),
        "crates/d/src/names.rs": "#[proof]\nfn f() {\n    crate::pool::deep::f();\n}\n",
        "crates/d/src/cafe.rs": "pub fn check() {}\n",
        "crates/d/src/caf.rs": "pub fn check() {}\n",
        "crates/d/src/plain_raw.rs": "use super::f;\n#[proof]\nfn g() {}\n",
        "crates/d/src/marked_raw.rs": "use super::f;\n#[proof]\nfn g() {}\n",
        **{HARNESS_SOURCE + name: "pub fn f() {}\n" for name in (
            "bare/child.rs", "checks.rs", "decoy.rs", "deep/inline/kept.rs", "deep/leaf.rs", "deep/lent.rs",
            "deep/other.rs", "deep/leaf_kani/below.rs", "far_tests.rs", "grand.rs", "inline/kept.rs", "loop.rs",
            "net/frame.rs", "net/frame/layout.md", "net/frame/tests.rs", "net/frame/wire_tests.rs",
            "net/frame/wire_tests/case.rs", "net/inline/kept.rs", "net/unix.rs", "net/windows.rs", "outside/below.rs",
            "owed.rs", "tests.rs")},
    }
    LIST = {
        # A file at the top is written `./name`, since the reader counts a string that holds a `/`.
        "./build.rs": [],
        # A file under no `src/` has no subject, whatever module its text names.
        "crates/a/tests/it.rs": [],
        # A path that starts at neither `crate` nor `super` is not read.
        HARNESS_SOURCE + "bare.rs": [],
        # A file with no block is read whole, though the words stand in it with no brace behind them, and so
        # is one that declares the module in a file of its own.
        HARNESS_SOURCE + "plain.rs": [HARNESS_SOURCE + "deep.rs"],
        HARNESS_SOURCE + "lib.rs": [HARNESS_SOURCE + "ring.rs"],
        # The module of a `mod.rs` is its directory, so its `super` is the directory's parent.
        HARNESS_SOURCE + "net/mod.rs": [HARNESS_SOURCE + "outside.rs"],
        # A file that is no Rust file has no subject, and a second entry's files stand in the list it shares.
        HARNESS_SOURCE + "notes.txt": [],
        # The block alone is read, and one `super` in it is the file's own module, so `elsewhere.rs` is no
        # subject by either path. Two `super` in the block reach the crate's root. `Frame` is one name behind
        # the two segments `net::frame`, so the Rust files below that module are subjects but for its test
        # modules. `deep/leaf.rs` comes from a qualified path in a body, as the longest prefix that is a module,
        # and `push` resolves to the file itself.
        HARNESS_SOURCE + "ring.rs": [HARNESS_SOURCE + name for name in (
            "deep/leaf.rs", "net/frame.rs", "net/frame/wire.rs", "outside.rs")],
        # A `*_kani.rs` file is read whole though it holds a block. An alias is dropped, a tree gives each of
        # its paths, and one name behind the single segment `outside` takes no file below it.
        HARNESS_SOURCE + "ring_kani.rs": [HARNESS_SOURCE + name for name in (
            "deep/leaf.rs", "net/mod.rs", "outside.rs", "ring.rs")],
        # `super::leaf` is read from the file's module and `super::super::other` from a module inside the
        # file. `net::frame` names the module itself, so no file below it follows, the top module `tests` is a
        # subject, and a path into the file's own module takes no file below it. A run of `super` longer than
        # the file's module path names nothing.
        HARNESS_SOURCE + "deep/leaf_kani.rs": [HARNESS_SOURCE + name for name in (
            "deep/leaf.rs", "deep/other.rs", "net/frame.rs", "tests.rs")],
        # The files below `net/frame` hold the harness itself, which is no subject of its own.
        HARNESS_SOURCE + "net/frame/wire.rs": [HARNESS_SOURCE + "net/frame.rs"],
        # A crate's root file is the root module, not a module `lib` or `main`, so one `super` in its block
        # is the crate's root. Two `super` in the block, which stand in a comment alone, keep the count of the
        # map's reader from a module `lib`, and name a module of the root too. `part::shared` is the file of
        # the first crate that the second crate's item names, and the file that this one names in turn
        # stands below it.
        "crates/b/src/lib.rs": [HARNESS_SOURCE + "owed.rs", HARNESS_SOURCE + "type.rs", "crates/b/src/part.rs",
                                "crates/b/src/spare.rs"],
        HARNESS_SOURCE + "main.rs": [HARNESS_SOURCE + "outside.rs"],
        # A brace in a comment, a string, a raw string or a character literal ends no block, so the import
        # behind them is read, and the block still ends at its own brace, ahead of `elsewhere`: the opening
        # brace in a character literal, one more than the closing ones, does not carry the block past it.
        HARNESS_SOURCE + "quoted.rs": [HARNESS_SOURCE + "deep/leaf.rs"],
        # The raw identifier `r#type` names the module `type`, whose file is `type.rs`, in a declaration and
        # in a qualified path. `crate::r#type::go()` is no path into a module `r`, so `r.rs` is no subject.
        HARNESS_SOURCE + "raw.rs": [HARNESS_SOURCE + "match.rs", HARNESS_SOURCE + "type.rs"],
        # A file with no block of that very name is read whole: it gives the paths of its top, of the module
        # with the longer name and of the comment.
        HARNESS_SOURCE + "helped.rs": [HARNESS_SOURCE + name for name in ("elsewhere.rs", "outside.rs", "tests.rs")],
        # The block is the module named `verification` and no other: a module whose name starts with the
        # word, and the words in a comment or a string, are no block, so their paths stay outside the row.
        HARNESS_SOURCE + "named.rs": [HARNESS_SOURCE + "deep/leaf.rs"],
        # A root file read whole keeps the count of the map's reader, which takes the file for a module `lib`
        # one below the root: two `super` from a module two deep in it name a module of the root.
        "crates/c/src/lib.rs": ["crates/c/src/ring.rs"],
        # The word `use` in a comment takes no declaration with it, plain or `pub(crate)`: each tree behind
        # such a comment gives its path.
        HARNESS_SOURCE + "deep/worded.rs": [HARNESS_SOURCE + "deep/leaf.rs", HARNESS_SOURCE + "deep/other.rs"],
        # A brace, a comma and a semicolon in a comment split no group and end no declaration, and a block
        # comment ends where its nested comments have ended.
        HARNESS_SOURCE + "grouped.rs": [HARNESS_SOURCE + name for name in (
            "deep.rs", "elsewhere.rs", "net/mod.rs", "outside.rs")],
        # A semicolon in a comment makes a block no declaration, so the block alone is read; a brace in a
        # comment makes a declaration no block, so the file is read whole.
        HARNESS_SOURCE + "between.rs": [HARNESS_SOURCE + "deep/leaf.rs"],
        HARNESS_SOURCE + "declared.rs": [HARNESS_SOURCE + "deep.rs"],
        # A path is read past the comments between its segments, so it names its own module and not the
        # module of the part ahead of the first comment.
        HARNESS_SOURCE + "cut.rs": [HARNESS_SOURCE + "deep/leaf.rs"],
        # An escaped quote ends no string. A quote that no second quote closes belongs to a lifetime, so
        # the code behind it is read, and a raw byte string ends at its own mark, so the block ends at its
        # brace, ahead of `elsewhere`.
        HARNESS_SOURCE + "lifetime.rs": [HARNESS_SOURCE + "deep/leaf.rs"],
        # A comment that the file's end cuts is a comment to that end, so its declaration is not read.
        HARNESS_SOURCE + "open.rs": [HARNESS_SOURCE + "deep.rs"],
        # A qualified path counts in a comment and in a string.
        HARNESS_SOURCE + "written.rs": [HARNESS_SOURCE + "elsewhere.rs", HARNESS_SOURCE + "outside.rs"],
        # A file that a `path` attribute names is the module of the item and not the module of its name, so
        # one `super` of `moved.rs` is `elsewhere.rs` and `super::deep` names no module of the root. The words
        # of an item in a comment, and a value in a comment inside the attribute, name no file, and the item
        # by which `moved.rs` names itself gives it no second module.
        HARNESS_SOURCE + "moved.rs": [HARNESS_SOURCE + "elsewhere.rs", HARNESS_SOURCE + "outside.rs"],
        # A file that `moved.rs` declares by name stands in its directory, one module below it, and so does
        # one that it names by a value. A file that such a file declares stands below that file's stem, and
        # one that a `mod.rs` declares beside the `mod.rs`.
        HARNESS_SOURCE + "child.rs": [HARNESS_SOURCE + "elsewhere.rs", HARNESS_SOURCE + "moved.rs"],
        HARNESS_SOURCE + "child/grand.rs": [HARNESS_SOURCE + "elsewhere.rs", HARNESS_SOURCE + "moved.rs"],
        HARNESS_SOURCE + "kin/leaf.rs": [HARNESS_SOURCE + "elsewhere.rs", HARNESS_SOURCE + "moved.rs"],
        HARNESS_SOURCE + "far.rs": [HARNESS_SOURCE + "elsewhere.rs", HARNESS_SOURCE + "moved.rs"],
        # `child.rs` is the module `elsewhere::model::child` alone, so the file that it names by a value is
        # the module `elsewhere::model::child::sent` and no module `child::sent`: two `super` of `sent.rs`
        # name `moved.rs` and not the root, where `grand.rs` stands.
        HARNESS_SOURCE + "sent.rs": [HARNESS_SOURCE + "child/grand.rs", HARNESS_SOURCE + "moved.rs"],
        # A module path leads to the file that its item names: below the stem of `deep.rs` and the block
        # for an item in the block of that file, below the directory and the block for one of a `mod.rs`,
        # each file of an item that names two, and, in a block with a value of its own, the directory that
        # the value names. `type.rs` is a module of its own crate too, though the second crate names it. An
        # item that no build compiles, alone or in such a block, names no file, so `decoy.rs` and
        # `inline/kept.rs` are the modules of their names; `moved.rs` is not the module of its name, and
        # the crate has no module `child::sent`.
        HARNESS_SOURCE + "reaches.rs": [HARNESS_SOURCE + name for name in (
            "decoy.rs", "deep/inline/kept.rs", "deep/lent.rs", "inline/kept.rs", "net/inline/kept.rs",
            "net/unix.rs", "net/windows.rs", "owed.rs")],
        # The files below a module whose item is imported are the files that its items name, in turn, with a
        # raw identifier as the file of its word. A test module is no subject by the module of its item,
        # `elsewhere::tests` in `checks.rs`, nor by the module of its name, `far_tests.rs`.
        HARNESS_SOURCE + "below.rs": [HARNESS_SOURCE + name for name in (
            "child.rs", "child/grand.rs", "far.rs", "kin/leaf.rs", "kin/mod.rs", "loop.rs", "moved.rs", "sent.rs")],
        # A file under no `src/` is a module of the crate whose item names it, and its imports resolve there.
        "crates/a/shared/model.rs": [HARNESS_SOURCE + "outside/below.rs"],
        # A `path` value written as a raw string, plain or with a mark, names its file as a string does, so
        # the `super` of each of the two files is `host.rs`.
        "crates/d/src/plain_raw.rs": ["crates/d/src/host.rs"],
        "crates/d/src/marked_raw.rs": ["crates/d/src/host.rs"],
        # `cfg(any())` inside a `cfg_attr` is no attribute of the item, so the item names its file.
        "crates/d/src/kept_under.rs": ["crates/d/src/host.rs"],
        # A segment of a qualified path is an identifier as Rust takes one, so a letter outside ASCII ends
        # no path: the module is the one of the whole word and not `caf`. `twice.rs` is the module `twice`
        # too, and the file that it names by a value stands below that module as well. `pool/mod.rs` is the
        # module `host::lake` alone, which no item declares by its name, so `pool/fish.rs` is no module
        # `pool::fish` though an item without a value declares it there, and though the root file declares
        # it in a block with a value, as `pond::fish`. An item with a value in the root file gives
        # `aside.rs` no module of its name: it is the module `extra`, and `extra.rs`, at the default place
        # of that item with a plain value, is not. An item whose one value stands inside a `cfg_attr` names
        # the file of that value and the file at its default place, since a build that does not meet the
        # condition takes the second: `sync` is both files, and so is `host::lake::deep`, whose default file
        # is that module. The file that the default file declares by name stands below its stem, as below a
        # file that no value names. A block with such a value is both directories.
        "crates/d/src/reads.rs": ["crates/d/src/" + name for name in (
            "alt/item.rs", "aside.rs", "cafe.rs", "host/shelf/item.rs", "lent.rs", "pool/deep.rs",
            "pool/deep/kid.rs", "pool/deep_loom.rs", "sync.rs", "sync_loom.rs", "twice.rs")],
        # The default file of an item in a file that a value names is the module of that item and not the
        # module of its own name: the crate has no module `pool::deep`.
        "crates/d/src/names.rs": [],
        # A file that a value names and that an item without a value declares by its name is both modules:
        # one `super` of `twice.rs` is `host.rs` from `host::again` and the root from `twice`.
        "crates/d/src/twice.rs": ["crates/d/src/host.rs", "crates/d/src/spare.rs"],
        # A module of two files, one of them the harness: the harness is no subject of its own, and the
        # other file of the module is one.
        "crates/d/src/twin_kani.rs": ["crates/d/src/twin.rs"],
    }

    # A second small tree, one crate whose root file holds each shape of a `mod` item that the shared walk of
    # `scripts/verify-receipts.py` reads as rustc does. Each harness has a `#[proof]` line and names one shape.
    WALKED = {
        # A name with a combining mark beside the module of the letters ahead of the mark, the item in a
        # `macro_rules!` arm of a file that a value names, the item in a fn body, the block and the file that
        # open with an inner attribute no build meets, and the two items and the two blocks of one name under
        # two conditions, one of each with a value.
        WALKED_SOURCE + "lib.rs": (
            '#[path = "marked.rs"]\nmod cafe\u0301;\nmod cafe;\nmod macros;\nmod held;\n'
            'mod off {\n    #![cfg(any())]\n    #[path = "../first.rs"]\n    mod a;\n'
            '    #[path = "../second.rs"]\n    mod b;\n}\nmod gone;\n'
            '#[cfg(kani)]\n#[path = "clock_stub.rs"]\nmod clock;\n#[cfg(not(kani))]\nmod clock;\n'
            '#[cfg(kani)]\n#[path = "alt"]\nmod shelf {\n    mod item;\n}\n'
            '#[cfg(not(kani))]\nmod shelf {\n    mod item;\n}\nmod host;\nmod twice;\nmod joined;\n'
            'mod lost;\nmod far;\nmod cut;\n'),
        # A file with no value of its own that includes one with an item that has a value.
        WALKED_SOURCE + "joined.rs": 'pub fn f() {}\ninclude!("parts.inc");\n',
        WALKED_SOURCE + "parts.inc": '#[path = "sent.rs"]\nmod sent;\n',
        # A file that includes one which the tree lacks, under a condition, ahead of an item with a value.
        WALKED_SOURCE + "lost.rs": (
            '#[cfg(feature = "made")]\ninclude!("made.rs");\n#[path = "found.rs"]\nmod kept;\n'),
        # A file that includes one under a condition that no build meets. The included file holds an item with
        # a value.
        WALKED_SOURCE + "cut.rs": '#[cfg(false)]\ninclude!("parts.inc");\npub fn f() {}\n',
        # A file that includes one of another directory, which holds an item with a value and a block around
        # one. `sent.rs` stands in both directories.
        WALKED_SOURCE + "far.rs": 'include!("inc/parts.rs");\n',
        WALKED_SOURCE + "inc/parts.rs": (
            '#[path = "sent.rs"]\nmod sent;\nmod near {\n    #[path = "item.rs"]\n    mod item;\n}\n'),
        # `twice.rs` is named by a value of `host.rs` and by its name in the root file. In its block it names
        # one file twice, by a value and by the file's own name, and that file names one more the same way,
        # at a place that only its module by name leads to.
        WALKED_SOURCE + "host.rs": '#[path = "twice.rs"]\nmod again;\n',
        WALKED_SOURCE + "twice.rs": 'mod inner {\n    #[path = "y.rs"]\n    mod named;\n    mod y;\n}\n',
        WALKED_SOURCE + "twice/inner/y.rs": (
            'pub fn f() {}\nmod deep {\n    #[path = "w.rs"]\n    mod named;\n    mod w;\n}\n'),
        WALKED_SOURCE + "twice/inner/y/deep/w.rs": "pub fn f() {}\n",
        WALKED_SOURCE + "macros.rs": '#[path = "named.rs"]\nmod named;\n',
        WALKED_SOURCE + "named.rs": (
            "macro_rules! unused {\n    () => {\n        mod ghost;\n    };\n}\n"
            "pub mod ghost {\n    pub fn f() {}\n}\n"),
        WALKED_SOURCE + "held.rs": (
            'fn f() {\n    #[path = "child.rs"]\n    mod child;\n}\npub mod child {\n    pub struct Thing;\n}\n'),
        WALKED_SOURCE + "gone.rs": (
            '//! A module that no build compiles.\n#![cfg(false)]\n#[path = "third.rs"]\nmod c;\n'
            '#[path = "fourth.rs"]\nmod d;\n'),
        **{WALKED_SOURCE + name: "pub fn f() {}\n" for name in (
            "alt/item.rs", "cafe.rs", "child.rs", "clock.rs", "clock_stub.rs", "first.rs", "found.rs", "fourth.rs",
            "ghost.rs", "inc/near/item.rs", "inc/sent.rs", "marked.rs", "second.rs", "sent.rs", "shelf/item.rs",
            "third.rs")},
        WALKED_SOURCE + "marks.rs": (
            "use crate::cafe\u0301::f;\n#[proof]\nfn g() {\n    crate::cafe\u0301::f();\n}\n"),
        WALKED_SOURCE + "arms.rs": "#[proof]\nfn f() {\n    crate::macros::named::ghost::f();\n}\n",
        WALKED_SOURCE + "bodies.rs": "#[proof]\nfn f() {\n    let _ = crate::held::child::Thing;\n}\n",
        WALKED_SOURCE + "gated.rs": (
            "#[proof]\nfn f() {\n    crate::off::a::f();\n    crate::off::b::f();\n    crate::gone::c::f();\n"
            "    crate::gone::d::f();\n}\n"),
        WALKED_SOURCE + "clocks.rs": "use crate::clock::now;\n#[proof]\nfn f() {\n    crate::shelf::item::f();\n}\n",
        WALKED_SOURCE + "joins.rs": "#[proof]\nfn f() {\n    crate::joined::sent::f();\n}\n",
        WALKED_SOURCE + "losses.rs": "#[proof]\nfn f() {\n    crate::lost::kept::f();\n}\n",
        WALKED_SOURCE + "cuts.rs": "#[proof]\nfn f() {\n    crate::cut::sent::f();\n}\n",
        WALKED_SOURCE + "fars.rs": (
            "#[proof]\nfn f() {\n    crate::far::sent::f();\n    crate::far::near::item::f();\n}\n"),
        WALKED_SOURCE + "prose.rs": (
            "// The harness reads crate::host\u2019s items and crate::held\u2014each of them.\n"
            "// It cites \u201ccrate::joined\u201d, the pair crate::macros\u2014crate::gone and crate::cafe\u0301 "
            "by its mark.\n"
            "#[proof]\nfn f() {}\n"),
        WALKED_SOURCE + "turns.rs": (
            "use crate::twice::inner::y;\n#[proof]\nfn f() {\n    crate::twice::inner::y::deep::w::f();\n}\n"),
    }
    WALKED_LIST = {
        # A combining mark is a character of a name, and rustc compares names in NFC: the path names the
        # module of the whole word, which the item with the value declares, and not the module `cafe`.
        WALKED_SOURCE + "marks.rs": [WALKED_SOURCE + "marked.rs"],
        # The words of an item in a `macro_rules!` arm declare no module, so `ghost.rs` is no module below
        # `named.rs`, and the path leads to the inline module of that file.
        WALKED_SOURCE + "arms.rs": [WALKED_SOURCE + "named.rs"],
        # A module that a fn body holds is one that no path names, so `child.rs` is no module `held::child`.
        WALKED_SOURCE + "bodies.rs": [WALKED_SOURCE + "held.rs"],
        # A block and a file that open with an inner attribute no build meets declare nothing: neither the
        # first item behind the attribute nor a later one names its file. `gone.rs` is the module of its name.
        WALKED_SOURCE + "gated.rs": [WALKED_SOURCE + "gone.rs"],
        # Two items of one name, one with a value: a build takes either, so the module is both files, and
        # the same holds for the items in two blocks of one name.
        WALKED_SOURCE + "clocks.rs": [WALKED_SOURCE + name for name in (
            "alt/item.rs", "clock.rs", "clock_stub.rs", "shelf/item.rs")],
        # An item of a file that another includes is an item of the file that includes it: `sent.rs` is the
        # module `joined::sent`, by the value in `parts.inc`.
        WALKED_SOURCE + "joins.rs": [WALKED_SOURCE + "sent.rs"],
        # An `include!` of a file that cannot be read adds no item and takes none: no build compiles the call
        # where the file is absent, and the item beside it still names its file by its value.
        WALKED_SOURCE + "losses.rs": [WALKED_SOURCE + "found.rs"],
        # An `include!` under `#[cfg(false)]` is a call of no build, so the item of its file is none of the
        # file that holds the call: `sent.rs` is no module `cut::sent`, and the path ends at `cut.rs`.
        WALKED_SOURCE + "cuts.rs": [WALKED_SOURCE + "cut.rs"],
        # An included file owns its directory, as rustc reads it: a value of its item is relative to that
        # directory and not to the one of the file that includes it, and the directory of its block stands
        # there too.
        WALKED_SOURCE + "fars.rs": [WALKED_SOURCE + "inc/near/item.rs", WALKED_SOURCE + "inc/sent.rs"],
        # A path written in a comment ends where its characters stop being a name, at the mark of prose
        # behind it, though that mark stands outside ASCII. Such a mark is no character of a name ahead of a
        # path either: a path starts behind a quotation mark, and a dash between two paths leaves two. A
        # combining mark continues a name in a comment as in code, so the last path names the module of the
        # whole word.
        WALKED_SOURCE + "prose.rs": [WALKED_SOURCE + name for name in (
            "gone.rs", "held.rs", "host.rs", "joined.rs", "macros.rs", "marked.rs")],
        # The chain from the module `twice` reaches `y.rs` by the value first, as `twice::inner::named`. The
        # item beside it declares the file by its name, so it is `twice::inner::y` as well. From that module
        # alone its block reaches `w.rs`, by a value and by the file's name in turn: a file that a chain
        # reaches is weighed for the module of its name however late the chain reaches it.
        WALKED_SOURCE + "turns.rs": [WALKED_SOURCE + "twice/inner/y.rs", WALKED_SOURCE + "twice/inner/y/deep/w.rs"],
    }

    def checkout(self, stack, change=None, **files):
        """Return a checkout of `TREE` and files under the map after change, with the list of `LIST` unless
        files names another, removed with the exit stack."""
        text = json.loads(json.dumps(self.MAP))
        if change:
            change(text)
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        root = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="kestrike-subject-lists-")))
        subprocess.run(("git", "init", "-q", str(root)), check=True, capture_output=True, env=env)
        tree = {**self.TREE, ARTIFACT_MAP: json.dumps(text), SUBJECTS: subject_lists().rendered(self.LIST), **files}
        for name, content in tree.items():
            if content is not None:
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                (root / name).write_text(content, encoding="utf-8")
        subprocess.run(("git", "-C", str(root), "add", "-A"), check=True, capture_output=True, env=env)
        return root

    def faults(self, change=None, **files):
        with contextlib.ExitStack() as stack:
            return subject_lists().faults(self.checkout(stack, change, **files))

    def test_each_list_of_the_map_is_what_its_files_and_their_imports_give(self):
        # CI runs this file on every pull request, so a list that a change to a harness leaves stale fails there.
        lists = subject_lists()
        self.assertEqual(lists.faults(ROOT), [])
        # The check reads the lists that the map's entries name: here the two that the map's reader takes, each
        # with a subject, so the pass above is no pass over an empty set.
        made = lists.lists(ROOT)
        self.assertEqual(sorted(made), [SUBJECTS, "verification/loom/subjects.json"])
        for path, rows in made.items():
            with self.subTest(list=path):
                self.assertTrue(any(rows.values()), rows)
        # `workers.rs` declares the model `kept_model.rs` by a `path` attribute, so the model's `super` is
        # that file.
        self.assertIn("crates/kept-threads/src/workers.rs",
                      made["verification/loom/subjects.json"]["crates/kept-threads/src/kept_model.rs"])

    def test_a_small_tree_gets_the_subjects_that_the_rule_names_and_a_list_that_differs_is_refused(self):
        lists = subject_lists()
        # The program gives each harness the subjects that the rule names and no other file.
        with contextlib.ExitStack() as stack:
            self.assertEqual(lists.lists(self.checkout(stack)), {SUBJECTS: self.LIST})
        self.assertEqual(self.faults(), [])
        # A caller's Git variables, as a hook sets them, and its colour setting stay out of the program's
        # commands, and an entry that matches no file gives a list of no row.
        with mock.patch.dict(os.environ, {"GIT_DIR": str(ROOT / ".git"), "GIT_WORK_TREE": str(ROOT)}):
            self.assertEqual(self.faults(), [])
        with contextlib.ExitStack() as stack:
            root = self.checkout(stack)
            subprocess.run(("git", "-C", str(root), "config", "color.ui", "always"), check=True,
                           env={k: v for k, v in os.environ.items() if not k.startswith("GIT_")})
            self.assertEqual(lists.faults(root), [])

        def unmatched(text):
            for entry in text["maps"][1:]:
                entry.update(holds="#\\[lemma\\]")

        self.assertEqual(self.faults(unmatched, **{SUBJECTS: "{}\n"}), [])
        ring, source = HARNESS_SOURCE + "ring.rs", HARNESS_SOURCE

        def edited(change):
            rows = json.loads(json.dumps(self.LIST))
            change(rows)
            return lists.rendered(rows)

        controls = {
            "an absent list": ({SUBJECTS: None}, "the list cannot be read (No such file or directory)"),
            "a list that is no JSON": ({SUBJECTS: "{"}, "it is no JSON ("),
            "a list that is no object": ({SUBJECTS: "[]\n"}, "it is no JSON object"),
            "a harness that the list lacks": (
                {SUBJECTS: edited(lambda rows: rows.pop(ring))}, f"it lacks {ring}, which its entry"),
            "a file that is no harness": (
                {SUBJECTS: edited(lambda rows: rows.update({source + "deep.rs": []}))},
                f"it holds {source}deep.rs, which its entry of the map does not match"),
            "a subject that the list lacks": (
                {SUBJECTS: edited(lambda rows: rows[ring].remove(source + "outside.rs"))},
                f"under {ring} it and what `write` gives differ in {source}outside.rs"),
            "a subject that no import reaches": (
                {SUBJECTS: edited(lambda rows: rows[ring].append(source + "tests.rs"))},
                f"under {ring} it and what `write` gives differ in {source}tests.rs"),
            "subjects out of order": (
                {SUBJECTS: edited(lambda rows: rows[ring].reverse())}, f"the value of {ring} is no sorted array"),
            "a value that is no array": (
                {SUBJECTS: edited(lambda rows: rows.update({ring: ring}))}, f"the value of {ring} is no sorted array"),
            "the same object in another layout": (
                {SUBJECTS: json.dumps(self.LIST, sort_keys=True) + "\n"},
                "its text is not in the form that `write` gives"),
            "a harness with a new import": (
                {source + "lib.rs": "use crate::deep;\n#[proof]\n"},
                f"under {source}lib.rs it and what `write` gives differ in {source}deep.rs"),
            "a new harness": (
                {source + "deep/other.rs": "#[proof]\n"}, f"it lacks {source}deep/other.rs, which its entry"),
            # A change that touches no harness: a file below a module whose item a harness imports.
            "a new file below a module whose item is imported": (
                {source + "net/frame/extra.rs": "pub fn f() {}\n"},
                f"under {source}net/frame/wire.rs it and what `write` gives differ in {source}net/frame/extra.rs"),
            "a harness that lost its proof": (
                {source + "lib.rs": "use crate::ring;\n"}, f"it holds {source}lib.rs, which its entry"),
        }
        for name, (files, part) in controls.items():
            with self.subTest(control=name):
                found = self.faults(**files)
                self.assertEqual(len(found), 1, found)
                self.assertIn(f"{SUBJECTS}: {part}", found[0])
                self.assertIn("run `python3 scripts/subject-lists.py write` and commit the list", found[0])
        # The program writes one list an entry at one path, and refuses a map it cannot read.
        for name, listed_in in (("two lists for one entry", [SUBJECTS, "verification/loom/subjects.json"]),
                                ("a pattern", ["verification/*/subjects.json"]), ("a text of one letter", "l"),
                                ("a path that is no text", [1]), ("a path above the checkout", ["../subjects.json"]),
                                ("a path that passes above a directory", ["verification/../../subjects.json"]),
                                ("a path from the root of the host", ["/subjects.json"])):
            with self.subTest(control=name), self.assertRaises(lists.Refused) as refused:
                self.faults(lambda text: text["maps"][1].update(listed_in=listed_in))
            self.assertIn(f'the `listed_in` of the entry "harness" is {json.dumps(listed_in)}', str(refused.exception))
        for name, content in (("an absent map", None), ("a map that is no JSON", "{"), ("no list maps", "{}"),
                              ("an entry that is no object", '{"maps": [1]}')):
            with self.subTest(control=name), self.assertRaises(lists.Refused) as refused:
                self.faults(**{ARTIFACT_MAP: content})
            self.assertIn(f"{ARTIFACT_MAP}: ", str(refused.exception))

    def test_a_row_follows_each_mod_item_as_the_shared_walk_reads_it(self):
        lists = subject_lists()
        with contextlib.ExitStack() as stack:
            stack.enter_context(mock.patch.object(SubjectLists, "TREE", self.WALKED))
            stack.enter_context(mock.patch.object(SubjectLists, "LIST", self.WALKED_LIST))
            root = self.checkout(stack)
            made = lists.lists(root)[SUBJECTS]
            # A second call in one process reads the checkout anew: with the value of `macros.rs` changed, the
            # path of `arms.rs` leads to the file that the value now names.
            (root / WALKED_SOURCE / "macros.rs").write_text('#[path = "ghost.rs"]\nmod named;\n', encoding="utf-8")
            self.assertEqual(lists.lists(root)[SUBJECTS][WALKED_SOURCE + "arms.rs"], [WALKED_SOURCE + "ghost.rs"])
        self.assertEqual(sorted(made), sorted(self.WALKED_LIST))
        for harness, subjects in self.WALKED_LIST.items():
            with self.subTest(harness=harness):
                self.assertEqual(made[harness], subjects)

    def test_the_program_ends_with_2_where_the_script_it_loads_cannot_be_loaded(self):
        # The program takes its code view and its walk from `scripts/verify-receipts.py` beside it. A copy with
        # no such script, and one beside a script that fails on load, reads no code: each form ends with 2 and
        # names the script, where an uncaught fault would end with 1, the status of a list that differs. A script
        # that ends its own load, with a message or with a status, ends the program the same way: its exit with a
        # message would be status 1 as well.
        for name, beside in (("no script", None), ("a script that fails on load", "raise ValueError('broken')\n"),
                             ("a script that exits on load", "import sys\nsys.exit('broken')\n"),
                             ("a script that exits with a status on load", "raise SystemExit(7)\n")):
            for form in ("check", "write"):
                with self.subTest(control=name, form=form), tempfile.TemporaryDirectory(prefix="kestrike-lists-") as top:
                    scripts = Path(top, "scripts")
                    scripts.mkdir()
                    shutil.copy(ROOT / "scripts/subject-lists.py", scripts)
                    if beside:
                        (scripts / "verify-receipts.py").write_text(beside, encoding="utf-8")
                    done = subprocess.run((sys.executable, str(scripts / "subject-lists.py"), form),
                                          capture_output=True, text=True)
                    self.assertEqual(done.returncode, 2, done.stderr)
                    self.assertIn("subject-lists: scripts/verify-receipts.py cannot be loaded: ", done.stderr)
                    self.assertNotIn("Traceback", done.stderr)

    def test_the_program_ends_with_2_where_the_lexer_of_the_script_it_loads_cannot_be_loaded(self):
        # `scripts/verify-receipts.py` loads its lexer, `scripts/judge-rc11.py`, at its first code view, which the
        # program asks for only when it reads a harness. In a checkout whose script loads and whose map matches
        # harnesses, a lexer that is absent, that fails on load, that ends its own load or that holds no
        # `rust_lexemes` ends each form with 2 and one line that names the lexer. With the lexer in place the
        # same checkout passes, so the status is the lexer's.
        beside = ("subject-lists.py", "verify-receipts.py", "test-inventory.json", "rust-lane.sh")
        for name, lexer in (("the lexer", True), ("no lexer", None),
                            ("a lexer that fails on load", "raise ValueError('broken')\n"),
                            ("a lexer that exits on load", "import sys\nsys.exit('broken')\n"),
                            ("a lexer that exits with a status on load", "raise SystemExit(7)\n"),
                            ("a lexer with no rust_lexemes", "")):
            for form in ("check", "write"):
                with self.subTest(control=name, form=form), contextlib.ExitStack() as stack:
                    scripts = self.checkout(stack) / "scripts"
                    scripts.mkdir()
                    for script in beside:
                        shutil.copy(ROOT / "scripts" / script, scripts)
                    if lexer is True:
                        shutil.copy(ROOT / "scripts/judge-rc11.py", scripts)
                    elif lexer is not None:
                        (scripts / "judge-rc11.py").write_text(lexer, encoding="utf-8")
                    done = subprocess.run((sys.executable, str(scripts / "subject-lists.py"), form),
                                          capture_output=True, text=True)
                    if lexer is True:
                        self.assertEqual(done.returncode, 0, done.stderr)
                        continue
                    self.assertEqual(done.returncode, 2, done.stderr)
                    self.assertIn("subject-lists: scripts/judge-rc11.py, the lexer of scripts/verify-receipts.py, "
                                  "cannot be loaded: ", done.stderr)
                    self.assertNotIn("Traceback", done.stderr)

    def test_a_list_path_that_is_a_link_or_leads_out_of_the_checkout_is_refused(self):
        # `write` writes at the list's path, so neither form follows a link there, and neither leaves the checkout
        # through a linked directory. The file outside keeps its text.
        lists = subject_lists()
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        inside = "verification/kani/held.json"
        for name, linked, target in (("a link to a file outside the checkout", SUBJECTS, None),
                                     ("a link to a file of the checkout", SUBJECTS, inside),
                                     ("a directory that is a link out of the checkout", "verification/kani", None)):
            with self.subTest(control=name), contextlib.ExitStack() as stack:
                root = self.checkout(stack, **{SUBJECTS: None, inside: "{}\n"})
                outside = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="kestrike-outside-")))
                (outside / "subjects.json").write_text("kept\n", encoding="utf-8")
                if linked != SUBJECTS:
                    (root / inside).unlink()
                    (root / linked).rmdir()
                    (root / linked).symlink_to(outside, target_is_directory=True)
                else:
                    (root / linked).symlink_to(root / target if target else outside / "subjects.json")
                subprocess.run(("git", "-C", str(root), "add", "-A"), check=True, capture_output=True, env=env)
                with self.assertRaises(lists.Refused) as refused:
                    lists.faults(root)
                self.assertIn(f'the `listed_in` of the entry "harness" is {json.dumps([SUBJECTS])}',
                              str(refused.exception))
                stack.enter_context(mock.patch.object(lists, "ROOT", root))
                stack.enter_context(contextlib.redirect_stdout(io.StringIO()))
                err = stack.enter_context(contextlib.redirect_stderr(io.StringIO()))
                self.assertEqual(lists.main(["write"]), 2)
                self.assertIn("a symbolic link", err.getvalue())
                self.assertEqual((outside / "subjects.json").read_text(encoding="utf-8"), "kept\n")
                self.assertEqual((root / inside).read_text(encoding="utf-8") if target else "{}\n", "{}\n")

    def test_write_gives_each_list_and_check_then_passes(self):
        lists = subject_lists()
        with contextlib.ExitStack() as stack:
            root = self.checkout(stack, **{SUBJECTS: None})
            stack.enter_context(mock.patch.object(lists, "ROOT", root))
            out = stack.enter_context(contextlib.redirect_stdout(io.StringIO()))
            err = stack.enter_context(contextlib.redirect_stderr(io.StringIO()))
            self.assertEqual(lists.main(["check"]), 1)
            self.assertIn(f"{SUBJECTS}: the list cannot be read", out.getvalue())
            self.assertEqual(lists.main(["write"]), 0)
            self.assertEqual((root / SUBJECTS).read_text(encoding="utf-8"), lists.rendered(self.LIST))
            self.assertIn(f"subject-lists: wrote {SUBJECTS}: 42 files, 46 subjects\n", out.getvalue())
            self.assertEqual(lists.main(["check"]), 0)
            # A call with another argument and a map that the program cannot read end with 2 and write no list.
            self.assertEqual(lists.main([]), 2)
            self.assertIn("subject-lists.py write", err.getvalue())
            (root / ARTIFACT_MAP).write_text("{", encoding="utf-8")
            (root / SUBJECTS).unlink()
            self.assertEqual(lists.main(["write"]), 2)
            self.assertIn(f"subject-lists: {ARTIFACT_MAP}: ", err.getvalue())
            self.assertFalse((root / SUBJECTS).exists())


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
