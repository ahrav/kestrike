#!/usr/bin/env python3
import contextlib
import importlib.util
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import textwrap
import tempfile
import time
import unittest
import uuid
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WORKFLOW = ROOT / ".github/workflows/agent-checks.yml"
# The hardware job waits for a provisioned host, so it runs from its own workflow and holds back only itself.
HARDWARE_WORKFLOW = ROOT / ".github/workflows/hardware.yml"


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


# A lane whose cases run in a job other than the one that judges and credits them: the Quint shards run the cases
# and the `quint` job joins their evidence.
RUNNERS = {"quint": "quint-shard"}
# The seconds a case gives an event it waits for and then judges: the end of a stopped step, a process's leaving.
# The figure bounds a hang. No case passes or fails by how long the event took within it.
HANG = 120

STUB_CARGO = r"""#!/usr/bin/env bash
[ -z "${STUB_ENV_DUMP:-}" ] || env > "$STUB_ENV_DUMP"

if [ -n "${STUB_ENV:-}" ]; then
  if [ -n "${CARGO_ENCODED_RUSTFLAGS+set}" ]; then
    echo "encoded=[$CARGO_ENCODED_RUSTFLAGS] $*"
  else
    echo "encoded unset $*"
  fi >> "$STUB_ENV"
fi
case " $* " in
  *" config get "*) echo "${STUB_CARGO_CONFIG:-{\}}"; exit 0 ;;
  *" tree "*) echo "loom v$LOOM"; exit 0 ;;
  *" fuzz --version "*) echo "cargo-fuzz $CARGO_FUZZ"; exit 0 ;;
  *" miri setup "*) exit 0 ;;
  *" miri --version "*) echo "miri 0.1.0 (stub)"; exit 0 ;;
  *" --no-run --message-format=json-render-diagnostics "*) [ -z "${STUB_BUILD:-}" ] || { cat "$STUB_BUILD"; exit 0; } ;;
  *" -Zbuild-std "*" --no-run ") [ -z "${STUB_RUN:-}" ] || exit 0 ;;
  *" --list --ignored "*) [ -z "${STUB_IGNORED:-}" ] || { cat "$STUB_IGNORED"; exit 0; } ;;
  *" --list "*) [ -z "${STUB_LIST:-}" ] || { cat "$STUB_LIST"; exit 0; } ;;
  *) [ -z "${STUB_RUN:-}" ] || { cat "$STUB_RUN"; exit "${STUB_RUN_EXIT:-0}"; } ;;
esac
[ -z "${STUB_EXIT:-}" ] || exit "$STUB_EXIT"
trap 'echo "$$" >> "$STUB_PIDS.stopped"; sleep 1; exit 143' TERM
echo "$$" >> "$STUB_PIDS"
while :; do sleep 0.1; done
"""




def workflow_jobs(text):
    """Map each workflow job to its YAML body."""
    jobs, name = {}, None
    for line in text.partition("\njobs:\n")[2].splitlines():
        found = re.match(r"^  ([\w-]+):$", line)
        if found:
            name = found.group(1)
            jobs[name] = []
        elif name:
            jobs[name].append(line)
    return {name: "\n".join(body) for name, body in jobs.items()}


PROFILE_CHOICE = re.compile(r"_PROFILE: >-\n\s+\$\{\{ github\.event_name == '(\w+)' && '(\w+)' \|\| '(\w+)' \}\}")


def gate_lanes(text, event, loom_modules):
    """The lanes whose evidence the rust-gate selects on `event`, keyed (job, module) as the aggregate keys them.

    A lane is a selected job with a credit step, or the barrier job, whose scan report stands in for its receipt.
    A Loom lane is one per module, and a GenMC, Kani or TLC lane carries the profile its job's environment picks
    for `event`.
    """
    jobs = workflow_jobs(text)
    lanes = set()
    for job in load("verify_receipts", ROOT / "scripts/verify-receipts.py").selected_jobs(event):
        body = jobs[job]
        if job != "barriers" and f"verify-receipts.py credit --job {job}" not in body:
            continue
        if job == "loom":
            lanes |= {("loom", module) for module in loom_modules}
        elif "_PROFILE: >-" in body:
            when, chosen, otherwise = matched(PROFILE_CHOICE, body).groups()
            lanes.add((job, chosen if event == when else otherwise))
        else:
            lanes.add((job, None))
    return lanes


def tracked(marker):
    """Live processes whose environment carries RUNNER_TRACKING_ID=marker. A process that leaves between two of the
    reads of it is not listed."""
    needle = f"RUNNER_TRACKING_ID={marker}\0".encode()
    found = []
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            if needle not in (entry / "environ").read_bytes():
                continue
            stat = (entry / "stat").read_text()
            listed = (entry / "cmdline").read_bytes()
        except OSError:
            continue
        if stat[stat.rindex(")") + 2] == "Z":
            continue
        found.append((int(entry.name), listed.replace(b"\0", b" ").decode().strip()))
    return found


def matched(pattern, text, flags=0, message=None):
    """Return the first match of `pattern` in `text`; a text the pattern misses fails the test here."""
    match = re.search(pattern, text, flags)
    if match is None:
        raise AssertionError(message or f"{pattern!r} matched nothing")
    return match


def plant_lock(path, text):
    """Create `path` holding `text` where no name stands there and return the new file's stat. Where a file or a link
    stands at the name, a link to a missing target included, write nothing and return None. The create is exclusive,
    so a file another process puts at the name is never opened, and the stat is of the file this call created."""
    try:
        descriptor = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
    except FileExistsError:
        return None
    with os.fdopen(descriptor, "w") as file:
        file.write(text)
        file.flush()
        return os.fstat(descriptor)


class LaneCancellation(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-lane-")
        self.addCleanup(self.temp.cleanup)
        self.dir = Path(self.temp.name)
        self.marker = f"lane-test-{uuid.uuid4()}"
        self.addCleanup(self.kill_tracked)
        stub = self.dir / "bin"
        stub.mkdir()
        (stub / "cargo").write_text(STUB_CARGO)
        (stub / "cargo").chmod(0o755)
        (stub / "rustc").write_text(
            '#!/usr/bin/env bash\ncase " $* " in\n'
            '  *" --print sysroot "*) echo "${STUB_SYSROOT:-/stub-sysroot}" ;;\n'
            '  *" -vV "*) echo "rustc ${1#+} (stub)"; echo "LLVM version: 22.1.8" ;;\n'
            '  *) echo "rustc ${1#+} (stub)" ;;\nesac\n')
        (stub / "rustc").chmod(0o755)
        self.pids = self.dir / "pids"
        self.env = dict(
            os.environ,
            PATH=f"{stub}:{os.environ['PATH']}",
            STABLE="1.99.0",
            NIGHTLY="nightly-2026-07-27",
            CARGO_FUZZ="0.13.2",
            LOOM="0.7.2",
            HERDTOOLS7="7.58",
            LLVM="22.1.8",
            SPDK_COMMIT="spdk-commit",
            SPDK_VERSION="25.5.1",
            DPDK_COMMIT="dpdk-commit",
            DPDK_VERSION="25.03.0",
            SPDK_PKG_CONFIG_PATH=str(self.dir / "pkgconfig"),
            KESTRIKE_HARDWARE_PLATFORM="x86_64-nitro-ebs",
            EVIDENCE=str(self.dir / "evidence"),
            GITHUB_STEP_SUMMARY=str(self.dir / "summary.md"),
            RUNNER_TRACKING_ID=self.marker,
            STUB_PIDS=str(self.pids),
        )
        self.env.pop("WEAKEN_BUILD_RECORD", None)

    def quint_lane(self, run, *argv, evidence=None):
        """Run `rust-lane.sh quint` with `argv` under an environment that names `run`, a host run, a GitHub run or
        none, with a home directory that holds no Quint tools and a `curl` that records its call and fails, so a
        lane that reaches the tool install stops at its first fetch. `evidence` names another `EVIDENCE` than this
        case's own."""
        fixture = load("test_judge_quint", ROOT / "scripts/test-judge-quint.py")
        curl = self.dir / "bin/curl"
        curl.write_text(f'#!/usr/bin/env bash\ntouch "{self.dir / "fetched"}"\nexit 22\n')
        curl.chmod(0o755)
        env = {**{key: value for key, value in self.env.items() if key not in fixture.RUN_VARIABLES}, **run,
               "HOME": str(self.dir / "home")}
        if evidence is not None:
            env["EVIDENCE"] = str(evidence)
        return subprocess.run(["bash", "scripts/rust-lane.sh", "quint", *argv], cwd=ROOT, env=env, capture_output=True,
                              text=True, timeout=900)

    def test_a_quint_shard_under_no_one_run_ends_with_the_judges_line_ahead_of_the_tools(self):
        """A shard's evidence joins under its run's name. A shard started with no run variable set, or with a run of
        each kind, ends with the judge's line before the lane fetches a tool; one started under a host run prints
        the directory its evidence joins as and goes on to the tools."""
        evidence = Path(self.env["EVIDENCE"])
        refused = "::error::python3 scripts/judge-quint.py artifact --shard 0 refused: judge-quint: "
        shard = self.quint_lane({}, "0")
        self.assertEqual(shard.returncode, 1, shard.stdout + shard.stderr)
        self.assertIn(refused + "Quint shards require a GitHub run and attempt in GITHUB_RUN_ID and GITHUB_RUN_ATTEMPT, or a "
                      "host run's name in QUINT_HOST_RUN, which `python3 scripts/judge-quint.py host-run` mints\n", shard.stdout)
        name = "host-20261204T112307Z-9f2c61ab"
        shard = self.quint_lane({"QUINT_HOST_RUN": name, "GITHUB_RUN_ID": "42"}, "0")
        self.assertEqual(shard.returncode, 1, shard.stdout + shard.stderr)
        self.assertIn(refused + "Quint shards name one run: QUINT_HOST_RUN is set beside GITHUB_RUN_ID\n", shard.stdout)
        self.assertFalse((self.dir / "fetched").exists() or (evidence / "fetch.txt").exists())
        shard = self.quint_lane({"QUINT_HOST_RUN": name}, "1")
        self.assertEqual(shard.returncode, 1, shard.stdout + shard.stderr)
        self.assertIn(f"Quint shard 1's evidence joins as shards/quint-shard-1-{name}\n", shard.stdout)
        self.assertNotIn("refused", shard.stdout)
        self.assertTrue((self.dir / "fetched").exists())

    def test_the_quint_join_step_judges_both_shards_of_a_host_run_into_the_lanes_receipt(self):
        """`rust-lane.sh quint join` runs no case and fetches no tool: it judges the two shard directories under
        `EVIDENCE/shards` as the run the environment names and writes the lane's receipt and exit record. A join
        short of a shard is the lane's refusal with the judge's reason, and a directory without `shards/` is no
        join."""
        fixture = load("test_judge_quint", ROOT / "scripts/test-judge-quint.py")
        judge, run = fixture.judge_quint, fixture.HOST_RUN
        evidence = Path(self.env["EVIDENCE"])
        revision = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
        shards = {index: evidence / "shards" / fixture.shard_directory(index, run) for index in judge.SHARDS}
        (evidence / "shards").mkdir(parents=True)
        for index, shard in shards.items():
            fixture.shard_artifact(self.dir / str(index), shard, index, list(judge.shard_cases(fixture.CASES, index)), run, revision)
        join = self.quint_lane(run, "join")
        self.assertEqual(join.returncode, 0, join.stdout + join.stderr)
        self.assertEqual((evidence / "exit.txt").read_text(), "0\n")
        receipt = json.loads((evidence / "receipt.json").read_text())
        self.assertEqual((receipt["host"], receipt["revision"], set(receipt["ci"].values())), (run, revision, {None}))
        declared = json.loads((ROOT / "verification/quint/expected.json").read_text())
        self.assertEqual(receipt["executed"], sorted(set(declared["tests"]) - set(declared.get("blocked", {}))))
        self.assertEqual(sorted(json.loads((evidence / "quint-shards.json").read_text())), [shard.name for shard in shards.values()])
        self.assertFalse((self.dir / "fetched").exists())
        shutil.rmtree(shards[1])
        join = self.quint_lane(run, "join")
        self.assertEqual(join.returncode, 1, join.stdout + join.stderr)
        self.assertIn("::error::the Quint judgment refused: Quint needs precisely this attempt's shard artifacts: "
                      f"{[shard.name for shard in shards.values()]}\n", join.stdout)
        self.assertEqual((evidence / "exit.txt").read_text(), "3\n")
        self.assertEqual(json.loads((evidence / "receipt.json").read_text())["executions"], 0)
        shutil.rmtree(evidence / "shards")
        (evidence / "exit.txt").unlink()
        join = self.quint_lane(run, "join")
        self.assertEqual(join.returncode, 1, join.stdout + join.stderr)
        self.assertIn(f"::error::the Quint join needs both shards' evidence under {evidence}/shards\n", join.stdout)
        self.assertFalse((evidence / "exit.txt").exists())

    def test_the_quint_join_credits_behind_a_linked_directory_and_refuses_an_evidence_directory_that_is_a_link(self):
        """A join credits where the path of `EVIDENCE` passes through a symbolic link, as a temporary directory's
        can: the lane keeps `EVIDENCE` as it is named, and the judge builds each case's command from the shard's
        records, which hold the producer's physical path. An `EVIDENCE` that is itself a link is another matter:
        the judge's writer refuses it and writes no report, so the lane ends with a line of its own ahead of the
        judge and leaves the directory behind the link without an exit record."""
        fixture = load("test_judge_quint", ROOT / "scripts/test-judge-quint.py")
        judge, run = fixture.judge_quint, fixture.HOST_RUN
        revision = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
        (self.dir / "real").mkdir()
        (self.dir / "link").symlink_to("real")
        evidence, named = self.dir / "real/join", self.dir / "link/join"
        (evidence / "shards").mkdir(parents=True)
        for index in judge.SHARDS:
            fixture.shard_artifact(self.dir / "link" / str(index), named / "shards" / fixture.shard_directory(index, run), index,
                                   list(judge.shard_cases(fixture.CASES, index)), run, revision)
        join = self.quint_lane(run, "join", evidence=named)
        self.assertEqual(join.returncode, 0, join.stdout + join.stderr)
        self.assertEqual((evidence / "exit.txt").read_text(), "0\n")
        receipt = json.loads((evidence / "receipt.json").read_text())
        self.assertEqual((receipt["host"], receipt["revision"]), (run, revision))
        self.assertIs(json.loads((evidence / "report.json").read_text())["credited"], True)
        behind = self.dir / "real/behind"
        (behind / "shards").mkdir(parents=True)
        link = self.dir / "real/a-link"
        link.symlink_to("behind")
        join = self.quint_lane(run, "join", evidence=link)
        self.assertEqual(join.returncode, 1, join.stdout + join.stderr)
        self.assertEqual((join.stdout, join.stderr),
                         (f"::error::the Quint join reads EVIDENCE as it is named, and {link} is a symbolic link\n", ""))
        self.assertFalse((behind / "exit.txt").exists() or (behind / "report.json").exists())

    def test_the_judge_holds_a_host_shards_start_to_the_lanes_runner_deadline(self):
        """The join holds a host shard's start to the minutes the lane gives a shard's runner, which the judge
        states as a constant of its own: the two are one number."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        deadlines = re.findall(r"\n  deadline (\d+)m ", script.split("\nquint() {", 1)[1].split("\n}\n", 1)[0])
        judge = load("judge_quint", ROOT / "scripts/judge-quint.py")
        self.assertEqual(deadlines, [str(judge.SHARD_DEADLINE_MINUTES)])

    def test_a_process_that_leaves_between_two_reads_of_it_is_not_listed(self):
        """`tracked` reads three files of a process under /proc, and a process can leave between two of the reads, as
        the `sleep` of a stub command's loop does ten times a second: the read of its `cmdline` then fails. Such a
        process is not live, and the list goes on without it. The process here is a `sleep` that carries the marker
        and is listed once it has started; its `cmdline` then reads as the file of a process that has left."""
        marked = subprocess.Popen(["sleep", str(10 * HANG)], env=self.env)
        self.addCleanup(marked.wait)
        self.addCleanup(marked.kill)
        limit = time.monotonic() + HANG
        while [pid for pid, _ in tracked(self.marker)] != [marked.pid]:
            self.assertLess(time.monotonic(), limit, "the marked process was never listed")
            time.sleep(0.01)
        read = Path.read_bytes

        def left(path):
            if path == Path(f"/proc/{marked.pid}/cmdline"):
                raise FileNotFoundError(str(path))
            return read(path)

        self.addCleanup(setattr, Path, "read_bytes", read)
        Path.read_bytes = left
        self.assertEqual(tracked(self.marker), [])

    def kill_tracked(self):
        for pid, _ in tracked(self.marker):
            with contextlib.suppress(ProcessLookupError):
                os.kill(pid, signal.SIGKILL)

    def test_the_aggregate_requires_exactly_the_lanes_and_profiles_the_workflow_selects(self):
        verify = load("verify_receipts", ROOT / "scripts/verify-receipts.py")
        select = verify.load_select_tests()
        inventory = select.load_inventory(select.INVENTORY)
        text = WORKFLOW.read_text()
        for event in sorted(verify.EVENT_HEAVY):
            with self.subTest(event=event):
                self.assertEqual(set(verify.lane_domains(event, inventory)), gate_lanes(text, event, inventory["loom"]))

    LOCK_REASON = "Cargo.lock changed during the lane; a command resolved the workspace without --locked"

    def checker_lane(self, lane, python, herd7=None, **env):
        """Runs `lane` from a fresh directory that holds a regular Cargo.lock and links to the checkout's
        `scripts`, `verification` and `quint`, under a stand-in `python3` whose case arms come first in `python` and
        which hands every other call to this interpreter, and a stand-in `herd7` of body `herd7` where one is given.
        LOCK_FILE names the directory's Cargo.lock for the stand-ins."""
        stub = self.dir / "lock-bin"
        stub.mkdir()
        (stub / "python3").write_text(f'#!/usr/bin/env bash\ncase "$1 $2" in\n{python}esac\nexec {sys.executable} "$@"\n')
        (stub / "python3").chmod(0o755)
        root = self.dir / "root"
        root.mkdir(mode=0o700)
        for name in ("scripts", "verification", "quint"):
            (root / name).symlink_to(ROOT / name)
        (root / "Cargo.lock").write_text("# tracked\n")
        ran = subprocess.run(["bash", str(ROOT / "scripts/rust-lane.sh"), *lane], cwd=root, capture_output=True,
                             text=True, timeout=120, check=False,
                             env=dict(self.env, PATH=f"{stub}:{self.env['PATH']}", LOCK_FILE=str(root / "Cargo.lock"),
                                      STUB_EVIDENCE=str(self.dir / "evidence"), **env))
        return ran, root

    def test_a_quint_shard_whose_lock_changed_ends_ahead_of_its_exit_record(self):
        """A Quint shard whose stand-in runner appends to the starting directory's Cargo.lock and exits 0 ends with
        the lock's reason in failure.txt, and the shard holds no quint.exit."""
        expected = json.loads((ROOT / "verification/quint/expected.json").read_text())
        digests = [expected[tool]["sha256"][:12] for tool in ("java", "node", "apalache", "quint")]
        home = self.dir / "home"
        quint = home / ".cache/kestrike-quint" / "-".join([*digests, expected["quint"]["install"][:12]])
        quint = quint / "npm/node_modules/.bin/quint"
        quint.parent.mkdir(parents=True)
        quint.write_text("#!/usr/bin/env bash\nexit 0\n")
        quint.chmod(0o755)
        # The stand-in answers each of the judge's commands the shard runs, `artifact` among them, so the case
        # reads no run from the environment of the process that starts it.
        python = ('  "scripts/judge-quint.py artifact") echo quint-shard-1-42-1; exit 0 ;;\n'
                  '  "scripts/judge-quint.py shard") echo one-case; exit 0 ;;\n'
                  '  "scripts/judge-quint.py identity") exit 0 ;;\n'
                  '  *"/quint/check.py --quint") printf "# resolved\\n" >> "$LOCK_FILE"; exit 0 ;;\n')
        step, root = self.checker_lane(["quint", "1"], python, HOME=str(home), RUSTUP_HOME=os.path.abspath(os.environ.get("RUSTUP_HOME") or Path.home() / ".rustup"), CARGO_HOME=os.path.abspath(os.environ.get("CARGO_HOME") or Path.home() / ".cargo"))
        self.assertIn("# resolved\n", (root / "Cargo.lock").read_text(), "the stand-in runner wrote the lock")
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((self.dir / "evidence" / "failure.txt").read_text(), f"{self.LOCK_REASON}\n")
        self.assertTrue((self.dir / "evidence" / "quint.argv").exists(), "the shard reached its runner")
        self.assertFalse((self.dir / "evidence" / "quint.exit").exists())

    def test_the_quint_step_budget_holds_a_cold_tool_install_and_the_run(self):
        """The Quint step's `timeout` holds every deadline the lane may spend in sequence: one fetch per declared
        archive, the `npm ci` and the run, with the margin the Kani, Miri and workspace steps keep. The run deadline
        outlasts the longest deadline a case declares, so a slow case stops at its own deadline, which names it."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        install = script.split("\nquint_install() {", 1)[1].split("\n}\n", 1)[0]
        archives = re.findall(r'\("\w+", "[\w.]+"\)', install)
        fetch = [int(m) for m in re.findall(r"step fetch deadline (\d+)m ", install)]
        npm = [int(m) for m in re.findall(r"step npm deadline (\d+)m ", install)]
        run = [int(m) for m in re.findall(r"\n  deadline (\d+)m ", script.split("\nquint() {", 1)[1].split("\n}\n", 1)[0])]
        self.assertEqual((len(archives), len(fetch), len(npm), len(run)), (4, 1, 1, 1), (archives, fetch, npm, run))
        nested = [*fetch * len(archives), *npm, *run]
        budgets = [int(m) for m in re.findall(r"--kill-after=\d+s (\d+)m", workflow_jobs(WORKFLOW.read_text())[RUNNERS["quint"]])]
        self.assertGreaterEqual(budgets[1] - sum(nested), 5, (budgets, nested))
        check = load("judge_quint", ROOT / "scripts/judge-quint.py").runner()
        self.assertGreater(run[0] * 60, max(case.deadline or check.CASE_SECONDS for case in check.cases()))

    def test_a_lock_file_is_planted_only_where_no_name_stands(self):
        """`plant_lock` creates the file where the name is free and returns the stat of what it wrote, the fields the
        cleanup of `kani_batches` compares. Where a file stands at the name its bytes stay, and where a link to a
        missing target stands the target stays absent; each returns None, so the cleanup removes nothing."""
        lock, text = self.dir / "Cargo.lock", "planted\n"
        planted, now = plant_lock(lock, text), lock.stat()
        self.assertEqual((lock.read_text(), lock.is_symlink()), (text, False))
        self.assertEqual((planted.st_ino, planted.st_mtime_ns, planted.st_size), (now.st_ino, now.st_mtime_ns, now.st_size))
        lock.write_text("another writer's\n")
        self.assertEqual((plant_lock(lock, text), lock.read_text()), (None, "another writer's\n"))
        lock.unlink()
        target = self.dir / "missing"
        lock.symlink_to(target)
        self.assertEqual((plant_lock(lock, text), target.exists(), lock.is_symlink()), (None, False, True))

class EventPolicy(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.jobs = workflow_jobs(WORKFLOW.read_text()) | workflow_jobs(HARDWARE_WORKFLOW.read_text())
        cls.verify = load("verify_receipts", ROOT / "scripts/verify-receipts.py")
        cls.FAST, cls.HEAVY, cls.PENDING = set(cls.verify.FAST_JOBS), set(cls.verify.HEAVY_JOBS), set(cls.verify.PENDING_JOBS)

    def statuses(self, event):
        selected = self.verify.selected_jobs(event)
        return {name: {"result": "success" if name in selected else "skipped"}
                for name in self.FAST | self.HEAVY | self.PENDING}

    def test_the_event_matrix_selects_fast_jobs_always_and_heavy_jobs_on_schedule_and_dispatch(self):
        for event, job, result in (
            ("pull_request", "workspace", "success"), ("pull_request", "comment-policy", "success"),
            ("pull_request", "loom", "skipped"), ("push", "barriers", "skipped"), ("push", "kani", "skipped"),
            ("schedule", "rc11", "success"), ("schedule", "loom", "success"), ("workflow_dispatch", "fuzz", "success"),
        ):
            with self.subTest(event=event, job=job):
                self.assertEqual(self.statuses(event)[job]["result"], result)

    def test_gate_uses_all_named_dependencies_and_preserves_quarantine_exclusion(self):
        gate = self.jobs["rust-gate"]
        dependencies = matched(r"needs: \[([^\]]+)\]", gate).group(1).split(", ")
        self.assertEqual(set(dependencies), self.FAST | self.HEAVY | self.PENDING)
        self.assertEqual(len(dependencies), len(self.FAST | self.HEAVY | self.PENDING))
        self.assertNotIn("quarantine", dependencies)
        self.assertEqual(re.findall(r"(?m)^    if: (.+)$", gate), ["always() && (github.event_name != 'pull_request' || !cancelled())"])
        self.assertIn("RESULTS: ${{ toJSON(needs) }}", gate)
        self.assertIn("EVENT_ACTION: ${{ github.event.action }}", gate)
        self.assertIn('--event "$GITHUB_EVENT_NAME"\n          --action "$EVENT_ACTION"', gate)

    def test_the_gate_refuses_a_fork_before_reading_the_checkout(self):
        """A fork pull request checks nothing out, so the gate fails before any step reads the workspace, and the
        step that runs verify-receipts.py from the checkout carries the same-repository guard."""
        gate = self.jobs["rust-gate"]
        refusal = gate.index("github.event.pull_request.head.repo.full_name != github.repository")
        checkout = gate.index("uses: actions/checkout@")
        self.assertLess(refusal, checkout, "the fork refusal precedes the checkout")
        self.assertIn("run: exit 1", gate[refusal:checkout])
        start = gate.index("- name: Every selected Rust lane succeeded")
        step = gate[start:gate.index("- name:", start + 1)]
        self.assertIn("github.event.pull_request.head.repo.full_name == github.repository", step)
        self.assertIn("python3 scripts/verify-receipts.py gate", step)

    def test_fast_dependencies_precede_heavy_lanes(self):
        dependencies = {
            "comment-policy": [], "lane-script": [], "rust-format": [],
            "rc11": ["[comment-policy, lane-script, rust-format]"],
            "preflight": [], "workspace": ["preflight"],
            "campaigns": ["[preflight, workspace]"], "search": ["[preflight, workspace]"], "fuzz-smoke": ["preflight"],
        }
        for name, expected in dependencies.items():
            with self.subTest(lane=name):
                self.assertEqual(re.findall(r"(?m)^    needs: (.+)$", self.jobs[name]), expected)
        condition = "if: >-\n      github.event_name == 'schedule' ||\n      github.event_name == 'workflow_dispatch'"
        for name in self.HEAVY | {"quarantine", "fis-controller"}:
            with self.subTest(lane=name):
                self.assertIn(condition, self.jobs[RUNNERS.get(name, name)])
        self.assertIn("needs: workspace", self.jobs["fis-controller"])
        # A pending job keeps the schedule and dispatch condition behind a `false &&`; enabling it replaces the
        # `if:` with the heavy jobs' condition above (the `false &&` and its parentheses go) beside its move from
        # PENDING_JOBS to HEAVY_JOBS.
        pending = "if: >-\n      false &&\n      (github.event_name == 'schedule' ||\n      github.event_name == 'workflow_dispatch')"
        for name in self.PENDING:
            with self.subTest(lane=name):
                if name == "barriers":
                    self.assertIn("if: >-\n      false && (github.event_name != 'pull_request' ||", self.jobs[name])
                    self.assertIn("needs: [comment-policy, lane-script, rust-format]", self.jobs[name])
                else:
                    self.assertIn(pending, self.jobs[name])
                    self.assertIn("needs: [preflight, workspace]", self.jobs[name])
                self.assertNotIn(name, self.verify.selected_jobs("schedule"))
        triggers = HARDWARE_WORKFLOW.read_text().partition("\npermissions:")[0]
        # A key beside `types` filters the completed runs out before the gate reads one: a `branches` key withholds
        # the run of a dispatched branch it does not name. The block under `on:` is compared whole.
        self.assertEqual(triggers.partition("\non:\n")[2],
                         "  workflow_run:\n    workflows: [agent-checks]\n    types: [completed]\n",
                         "the hardware workflow starts from a completed agent-checks run and from no other event")
        self.assertNotIn("pull_request", triggers)
        gate = self.jobs["gate"]
        self.assertIn("(github.event.workflow_run.event == 'schedule' ||\n      github.event.workflow_run.event == 'workflow_dispatch') &&\n"
                      "      github.event.workflow_run.conclusion != 'cancelled'",
                      gate, "a nightly or manual run admits the lane; a pull request, a push or a cancelled run never does")
        self.assertIn("RUN_ATTEMPT: ${{ github.event.workflow_run.run_attempt }}", gate)
        # The gate's admission rule runs against synthetic job lists. A re-run of a failed workspace leaves preflight
        # at the earlier attempt, and workspace needs preflight, so the workspace alone names the attempt.
        script = textwrap.dedent(gate.split("python3 - <<'PY'\n", 1)[1].split("\n          PY\n", 1)[0])
        # FIS admission uses the fis-controller attempt because the controller suite depends on the workspace: a
        # successful fis-controller re-run admits the FIS campaign, and hardware admission uses the workspace attempt.
        # Hardware and FIS admission require comment-policy success, which may come from an earlier attempt.
        policy = {"comment-policy": ("success", 1)}
        for jobs, attempt, admitted in (
            ({**policy, "preflight": ("success", 1), "workspace": ("success", 1), "fis-controller": ("success", 1)}, 1, "true true"),
            ({**policy, "preflight": ("success", 1), "workspace": ("success", 2), "fis-controller": ("success", 2)}, 2, "true true"),
            ({**policy, "preflight": ("success", 1), "workspace": ("success", 1), "fis-controller": ("success", 2)}, 2, "false true"),
            ({**policy, "preflight": ("success", 1), "workspace": ("success", 1), "fis-controller": ("failure", 1)}, 1, "true false"),
            ({**policy, "preflight": ("success", 1), "workspace": ("success", 1)}, 1, "true false"),
            ({**policy, "preflight": ("success", 1), "workspace": ("success", 1), "fis-controller": ("success", 1)}, 2, "false false"),
            ({**policy, "preflight": ("success", 1), "workspace": ("failure", 1), "fis-controller": ("success", 1)}, 1, "false false"),
            ({**policy, "preflight": ("failure", 1), "workspace": ("skipped", 1)}, 1, "false false"),
            ({**policy, "preflight": ("success", 1)}, 1, "false false"),
            ({"comment-policy": ("failure", 1), "preflight": ("success", 1), "workspace": ("success", 1),
              "fis-controller": ("success", 1)}, 1, "false false"),
            ({"preflight": ("success", 1), "workspace": ("success", 1), "fis-controller": ("success", 1)}, 1, "false false"),
            ({}, 1, "false false"),
        ):
            with self.subTest(jobs=jobs, attempt=attempt), tempfile.TemporaryDirectory() as directory:
                (Path(directory) / "jobs.json").write_text(json.dumps({"jobs": [
                    {"name": name, "conclusion": conclusion, "run_attempt": ran} for name, (conclusion, ran) in jobs.items()]}))
                done = subprocess.run([sys.executable, "-c", script], cwd=directory, text=True, capture_output=True,
                                      env=dict(os.environ, RUN_ATTEMPT=str(attempt)))
                self.assertEqual((done.returncode, done.stdout.strip()), (0, admitted), done.stderr)
        self.assertIn("    needs: gate\n    if: needs.gate.outputs.admitted == 'true'\n", self.jobs["hardware"])
        self.assertIn("ref: ${{ github.event.workflow_run.head_sha }}", self.jobs["hardware"],
                      "the lane checks out the revision the admitted run judged")
        # The FIS job runs on its own registration once the run's controller suite passed in the completed attempt;
        # the campaign's custody check guards the host it lands on, so the job waits on the gate alone.
        self.assertIn("    needs: gate\n", self.jobs["fis"])
        self.assertIn("    if: needs.gate.outputs.fis-admitted == 'true'\n", self.jobs["fis"])
        self.assertIn("fis-admitted: ${{ steps.jobs.outputs.fis-admitted }}", gate)
        self.assertNotIn("needs.hardware", self.jobs["fis"], "a hardware host offline elsewhere holds back no FIS result")
        self.assertIn("ref: ${{ github.event.workflow_run.head_sha }}", self.jobs["fis"],
                      "the campaign checks out the revision the admitted run judged")
        self.assertIn('re.search(r"(?m)^  fis\\) ", lane) is not None and re.search(r"(?m)^  fis:$", text) is None',
                      self.jobs["fis"], "a revision from before the fis lane has nothing to run")
        self.assertEqual(self.jobs["fis"].count("if: steps.revision.outputs.split == 'true'"), 2)
        self.assertIn("if: always() && steps.revision.outputs.split == 'true'", self.jobs["fis"])
        for name in self.HEAVY:
            with self.subTest(lane=name):
                self.assertRegex(self.jobs[RUNNERS.get(name, name)], r"needs: (?:workspace|\[preflight, workspace\])")
        self.assertIn("needs: preflight", self.jobs["quarantine"])
        self.assertNotIn("needs: [preflight, workspace]", self.jobs["hardware"], "the gate job carries the ordering")
        hardware = load("hardware_lane", ROOT / "scripts/hardware-lane.py")
        manifest = json.loads((ROOT / "scripts/hardware-profiles.json").read_text())
        grace = max(case["grace"] for profile in manifest["profiles"].values()
                    for role in profile["roles"].values() for case in role["cases"])
        kill_after, budget = map(int, matched(r"--kill-after=(\d+)s (\d+)m\s+bash scripts/rust-lane\.sh hardware",
                                                self.jobs["hardware"]).groups())
        self.assertGreaterEqual(kill_after, grace + hardware.STOP_SECONDS + hardware.CONTROLLER_SECONDS + 20,
                                "timeout's kill-after outlasts the longest close path: the grace, the stop window, "
                                "the controller window and stop_group's two waits")
        self.assertLessEqual(budget + kill_after / 60, int(matched(r"timeout-minutes: (\d+)", self.jobs["hardware"])[1]))
        self.assertIn("needs: [preflight, workspace]", self.jobs["loom"])
        self.assertIn("fromJSON(needs.preflight.outputs.loom-modules)", self.jobs["loom"])
        self.assertIn("      max-parallel: 2\n", self.jobs["loom"])
        for name in ("genmc", "kani"):
            self.assertIn("github.event_name == 'schedule' && 'scheduled' || 'pr'", self.jobs[name])

    def test_nightly_verus_preserves_proof_deadlines_and_evidence(self):
        body = self.jobs["verus"]
        self.assertIn("needs: workspace", body)
        self.assertIn("timeout-minutes: 60", body)
        self.assertEqual(re.findall(r"scripts/rust-lane\.sh ([\w-]+)", body), ["toolchains", "verus", "summary"])
        self.assertEqual(re.findall(r"--kill-after=(\d+)s (\d+)m", body), [("60", "10"), ("60", "40")])
        self.assertIn("python3 scripts/verify-receipts.py credit --job verus", body)
        self.assertIn("--receipt evidence/receipt.json --evidence evidence", body)
        self.assertEqual(body.count("if: always()"), 3)
        self.assertIn("evidence-verus-${{ github.run_id", body)
        self.assertIn("if-no-files-found: error", body)
        self.assertNotIn("continue-on-error", body)


if __name__ == "__main__":
    unittest.main()
