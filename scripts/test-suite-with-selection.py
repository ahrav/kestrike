#!/usr/bin/env python3
"""Exercise suite-with-selection.py with a stand-in Cargo, a stand-in `uname` and the real selection judge.

Each case runs the script as a caller does, in a directory of its own, with two stand-in programs ahead of the
real ones on `PATH` and a `TMPDIR` of its own. The stand-in `uname` prints `aarch64`, so the judge is asked for an
aarch64 build on any host. The stand-in Cargo reads a plan: what the suite prints on each stream and how it ends,
and the same for the two listings. It prints as Cargo does, the target headers on standard error and the rest on
standard output, and records each call: its arguments, its target directory and the file its two streams are. A
plan may give a text to the stand-in's child, a process that writes it on the standard error it inherits, as the
child of a test does.

The plan of a passing run is derived from an inventory as the judge loads it: every declared target with its
required controls less those of the modules the inventory declares unbuilt for aarch64, a case of each required
module and the target's registered ignores. The judge is the committed `select-tests.py`, so a case that ends 0
holds a run the judge credits, and a refusal carries the judge's own line. The inventory is the committed one,
but for the case on `--arch`: the committed inventory declares no module unbuilt, so that case runs a copy of
the script and of the judge beside an inventory that declares one.
"""

import array
import fcntl
import importlib.util
import json
import os
import select
import shutil
import signal
import subprocess
import sys
import tempfile
import termios
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts/suite-with-selection.py"
SPEC = importlib.util.spec_from_file_location("select_tests", ROOT / "scripts/select-tests.py")
assert SPEC is not None and SPEC.loader is not None
select_tests = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(select_tests)
try:
    INVENTORY = select_tests.load_inventory(select_tests.INVENTORY)
except select_tests.Refusal as error:
    raise SystemExit(f"test-suite-with-selection: unreadable inventory, registry or catalog: {error}") from error

ARCH = "aarch64"
# The library target whose controls the cases plant a skip and a failure among.
LIBRARY = "kestrike"
# The `fcntl` command that reads a pipe's size, F_GETPIPE_SZ, which the module names from Python 3.10 on.
PIPE_SIZE = getattr(fcntl, "F_GETPIPE_SZ", 1032)
# The seconds a case waits for an event before it reads the wait as a hang. A case's judgment rests on the event:
# the limit ends a wait that would not end, on a host however loaded.
LIMIT = 120
# The seconds a stand-in suite that waits for a stop signal would run on, longer than a case waits for anything.
# It ends itself sooner once the script that started it is gone.
LONG = 5 * LIMIT
CLOSING = "suite-with-selection: exit {}: the suite ended {}, the listing {}, the ignored listing {}, the selection judge {}\n"

# The stand-in Cargo's child: it writes each text it reads a line of on the standard error it inherits, in one
# `write`, and answers on its standard output once the write has returned.
STAND_IN_CHILD = """import json, os, sys
while True:
    line = sys.stdin.readline()
    if not line:
        break
    os.write(2, json.loads(line).encode())
    os.write(1, b"+")
"""

STAND_IN_CARGO = f"""#!{sys.executable}
import json, os, signal, subprocess, sys, time
plan = json.load(open(os.environ["STAND_IN_PLAN"]))
step = "ignored" if "--ignored" in sys.argv else "list" if "--list" in sys.argv else "suite"
with open(os.environ["STAND_IN_CALLS"], "a") as calls:
    calls.write(json.dumps({{"step": step, "argv": sys.argv[1:], "pid": os.getpid(),
                            "target": os.environ.get("CARGO_TARGET_DIR"),
                            "streams": [os.readlink(f"/proc/self/fd/{{fd}}") for fd in (1, 2)]}}) + "\\n")
# A step that waits ends 98 once the script that started it is gone, so no case has a process to end by its number.
parent = os.getppid()
signals = []
if plan[step].get("trap"):
    # Each stop signal is recorded with its time, and the step's sleep ends the step 0 half a second after the first.
    def trapped(number, _frame):
        signals.append(time.monotonic())
        with open(os.environ["STAND_IN_CALLS"], "a") as calls:
            calls.write(json.dumps({{"step": "signal", "number": number}}) + "\\n")
    for number in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(number, trapped)
chunks = plan[step]["chunks"]
child = None
for number, (stream, text, *times) in enumerate(chunks):
    if stream == "child":
        # The step goes on once the child has answered, so the child's write stands in the file ahead of the
        # step's next one. A child that ends unanswered ends the step 96.
        if child is None:
            child = subprocess.Popen([sys.executable, "-c", {STAND_IN_CHILD!r}], stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE)
        child.stdin.write(json.dumps(text).encode() + b"\\n")
        child.stdin.flush()
        if child.stdout.read(1) != b"+":
            sys.exit(96)
        continue
    out = sys.stderr if stream == "err" else sys.stdout
    for _ in range(times[0] if times else 1):
        out.write(text)
    out.flush()
    if number == 0 and plan[step].get("release"):
        # The step holds here until the test makes the file, and ends 97 where that takes longer than a hang's limit.
        end = time.monotonic() + {LIMIT}
        while not os.path.exists(plan[step]["release"]):
            if time.monotonic() > end:
                sys.exit(97)
            if os.getppid() != parent:
                sys.exit(98)
            time.sleep(0.01)
    if number == plan[step].get("sleep_behind", 0) and plan[step].get("sleep"):
        end = time.monotonic() + plan[step]["sleep"]
        while time.monotonic() < end:
            time.sleep(0.05)
            if signals and time.monotonic() >= signals[0] + 0.5:
                sys.exit(0)
            if os.getppid() != parent:
                sys.exit(98)
if child is not None:
    child.stdin.close()
    child.wait()
if plan[step].get("signal"):
    os.kill(os.getpid(), plan[step]["signal"])
sys.exit(plan[step]["exit"])
"""


def header(target):
    """The line Cargo prints on standard error ahead of a target's listing or run."""
    if target.startswith(select_tests.DOC_PREFIX):
        return f"   Doc-tests {target[len(select_tests.DOC_PREFIX):]}\n"
    return f"     Running unittests src/lib.rs (target/debug/deps/{target}-0123abcd)\n"


def workspace(inventory=INVENTORY):
    """Each target that `inventory` declares with its runnable and ignored test names, as an aarch64 build that
    the judge credits lists them."""
    targets = {}
    for crate in inventory["ordinary"].values():
        for target in crate["targets"]:
            required = crate.get("required", {}).get(target, {"modules": [], "tests": []})
            unbuilt = tuple(module + "::" for module in required.get("unbuilt", {}).get(ARCH, []))
            runnable = [name for name in required["tests"] if not name.startswith(unbuilt)]
            runnable += [f"{module}::a_case" for module in required["modules"]
                         if not (module + "::").startswith(unbuilt)
                         and not any(name.startswith(module + "::") for name in runnable)]
            targets[target] = (runnable or ["a_case"], list(crate["ignored"].get(target, [])))
    return targets


def listing(targets, ignored_alone=False):
    """The chunks of `cargo test --workspace -- --list`, or of the same with `--ignored`, over `targets`."""
    chunks = []
    for target, (runnable, ignored) in targets.items():
        names = ignored if ignored_alone else runnable + ignored
        chunks += [["err", header(target)],
                   ["out", "".join(f"{name}: test\n" for name in names) + f"\n{len(names)} tests, 0 benchmarks\n\n"]]
    return chunks


def suite(targets, failed=()):
    """The chunks of the suite's run over `targets`, the names in `failed` failing."""
    chunks = []
    for target, (runnable, ignored) in targets.items():
        lost = [name for name in runnable if name in failed]
        lines = [f"test {name} ... {'FAILED' if name in lost else 'ok'}\n" for name in runnable]
        lines += [f"test {name} ... ignored, needs its host\n" for name in ignored]
        chunks += [["err", header(target)],
                   ["out", f"\nrunning {len(runnable) + len(ignored)} tests\n{''.join(lines)}\n"
                           f"test result: {'FAILED' if lost else 'ok'}. {len(runnable) - len(lost)} passed; {len(lost)} failed; "
                           f"{len(ignored)} ignored; 0 measured; 0 filtered out; finished in 0.00s\n\n"]]
    return chunks


def plan(targets=None, failed=(), status=0):
    """The stand-in Cargo's plan for a workspace of `targets`: both listings and a suite that ends `status`."""
    targets = workspace() if targets is None else targets
    return {"suite": {"chunks": suite(targets, failed), "exit": status},
            "list": {"chunks": listing(targets), "exit": 0},
            "ignored": {"chunks": listing(targets, ignored_alone=True), "exit": 0}}


def printed(step):
    """What a step of a plan prints, both streams in the order it writes them."""
    return "".join(text * (times[0] if times else 1) for _, text, *times in step["chunks"])


def written_into(planned, name, pieces):
    """`planned` with the passing outcome line of `name` in the suite's run replaced by `pieces`, each a write of
    the suite (`out`) or of its child (`child`), in that order, and the text around the line as it was."""
    line = f"test {name} ... ok\n"
    chunks = planned["suite"]["chunks"]
    at = next(index for index, (stream, text, *_) in enumerate(chunks) if stream == "out" and line in text)
    ahead, behind = chunks[at][1].split(line, 1)
    chunks[at:at + 1] = [["out", ahead], *pieces, ["out", behind]]
    return planned


class SuiteWithSelection(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-suite-with-selection-")
        self.addCleanup(self.temp.cleanup)
        self.dir = Path(self.temp.name).resolve()
        for name in ("bin", "tmp", "caller"):
            (self.dir / name).mkdir()
        for name, text in (("cargo", STAND_IN_CARGO), ("uname", f"#!/bin/sh\necho {ARCH}\n")):
            (self.dir / "bin" / name).write_text(text)
            (self.dir / "bin" / name).chmod(0o755)
        self.calls = self.dir / "calls"
        self.env = dict(os.environ, PATH=f"{self.dir / 'bin'}:{os.environ['PATH']}", TMPDIR=str(self.dir / "tmp"),
                        STAND_IN_PLAN=str(self.dir / "plan.json"), STAND_IN_CALLS=str(self.calls),
                        CARGO_TARGET_DIR="the-callers-target")

    def start(self, planned, *arguments, stderr=subprocess.PIPE, script=SCRIPT):
        """Start the script, or its copy `script`, over the stand-in Cargo's plan `planned`, its two streams two
        pipes, or one pipe where `stderr` is `subprocess.STDOUT`."""
        (self.dir / "plan.json").write_text(json.dumps(planned))
        started = subprocess.Popen([sys.executable, str(script), *arguments], cwd=self.dir / "caller", env=self.env,
                                   stdout=subprocess.PIPE, stderr=stderr, text=True)
        self.addCleanup(started.wait)
        self.addCleanup(started.kill)
        return started

    def until(self, event, what):
        """Wait until `event()` holds and return what it returned, looking every hundredth of a second. The case
        fails with `what` where the event has not come in `LIMIT` seconds."""
        limit = time.monotonic() + LIMIT
        while True:
            seen = event()
            if seen:
                return seen
            if time.monotonic() > limit:
                self.fail(f"{what} in {LIMIT} seconds")
            time.sleep(0.01)

    def first_line(self, started):
        """The first line the script prints on standard output, once it stands there."""
        self.until(lambda: select.select([started.stdout], [], [], 0)[0], "the script printed nothing")
        return started.stdout.readline()

    def suite(self):
        """The stand-in suite's call, once the suite has recorded it. A case sends the process number it reads
        there signal 0 alone: a stand-in suite that waits ends itself once the script is gone, and each case
        ends the script, its own child, at its end."""
        lines = self.until(lambda: self.calls.exists() and self.calls.read_text().splitlines(), "no suite started")
        return json.loads(lines[0])

    def gone(self, pid):
        """Whether the process `pid` has ended: no process has the number, or the one that has it waits to be
        reaped, state `Z` in `/proc/PID/stat`."""
        try:
            os.kill(pid, 0)
            return Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0] == "Z"
        except (ProcessLookupError, FileNotFoundError):
            return True

    def ends(self, started, what):
        """Wait for the script to end, and fail the case where it has not `LIMIT` seconds behind `what`."""
        try:
            started.wait(timeout=LIMIT)
        except subprocess.TimeoutExpired:
            self.fail(f"the script did not end in {LIMIT} seconds of {what}")

    def position(self, pid, path):
        """The position of the process `pid` on the file `path` in its descriptor opened for reading alone, from
        `/proc/PID/fdinfo`, or None where it has no such descriptor."""
        for fd in os.listdir(f"/proc/{pid}/fd"):
            try:
                if os.readlink(f"/proc/{pid}/fd/{fd}") != path:
                    continue
                fields = dict(line.split(":", 1) for line in Path(f"/proc/{pid}/fdinfo/{fd}").read_text().splitlines())
            except OSError:
                continue
            if int(fields["flags"], 8) & os.O_ACCMODE == os.O_RDONLY:
                return int(fields["pos"])
        return None

    def peak(self, pid):
        """The peak resident memory of the process `pid` in bytes, `VmHWM` of `/proc/PID/status`."""
        fields = dict(line.split(":", 1) for line in Path(f"/proc/{pid}/status").read_text().splitlines())
        return int(fields["VmHWM"].split()[0]) * 1024

    def ended(self, started):
        """The script's exit status, what it printed on each stream and the stand-in Cargo's calls, after checking that
        each call's two streams were one file of its own in the script's directory under `TMPDIR`, and that nothing
        stands under `TMPDIR` now."""
        try:
            out, err = started.communicate(timeout=LIMIT)
        except subprocess.TimeoutExpired:
            self.fail(f"the script did not end in {LIMIT} seconds")
        calls = [json.loads(line) for line in self.calls.read_text().splitlines()]
        commands = [call for call in calls if call["step"] != "signal"]
        files = [call["streams"][0] for call in commands]
        for call in commands:
            self.assertEqual(call["streams"][0], call["streams"][1], call["step"])
            self.assertEqual(Path(call["streams"][0]).parent.parent, self.dir / "tmp", call["step"])
        self.assertEqual(len(set(files)), len(files), files)
        self.assertEqual(len({Path(file).parent for file in files}), 1, files)
        self.assertEqual(list((self.dir / "tmp").iterdir()), [], "the script's files are gone")
        return started.returncode, out, err, calls

    def judged(self, planned, *arguments):
        return self.ended(self.start(planned, *arguments))

    def report(self, planned, out):
        """The judge's report, which stands on standard output as one line behind the suite's whole text."""
        text = printed(planned["suite"])
        self.assertEqual(out[:len(text)], text)
        self.assertEqual(out.count("\n", len(text)), 1, out[len(text):][:200])
        return json.loads(out[len(text):])

    def control(self):
        """A required control of the library that an aarch64 build runs."""
        return workspace()[LIBRARY][0][0]

    def test_a_suite_that_ran_every_required_test_ends_0_behind_its_text_and_the_judge_s_report(self):
        """The script ends 0 where the suite passed and the judge credits its run. Standard output holds what the
        suite printed on both streams, in its order, and then the judge's report. The suite gets the caller's
        arguments behind `--no-fail-fast`; each listing gets those ahead of `--`, so that it reads the same build,
        and none behind it, so that a filter on the run is no filter on the listing. The three calls keep the
        caller's target directory."""
        planned = plan()
        code, out, err, calls = self.judged(planned, "--locked", "--", "--test-threads=4")
        self.assertEqual(code, 0, err)
        report = self.report(planned, out)
        self.assertEqual((report["credited"], report["cfg"]), (True, "ordinary"))
        controls = report["targets"][LIBRARY]["witnesses"]["controls"]
        self.assertIn(self.control(), controls)
        self.assertEqual(report["targets"][LIBRARY]["executed"], len(workspace()[LIBRARY][0]))
        lines = err.splitlines(keepends=True)
        self.assertEqual(lines[-1], CLOSING.format(0, 0, 0, 0, 0))
        self.assertEqual([line for line in lines[:-1] if not line.startswith("select-tests: policy gap: ")], [])
        self.assertEqual([(call["step"], call["argv"], call["target"]) for call in calls], [
            ("suite", ["test", "--workspace", "--no-fail-fast", "--locked", "--", "--test-threads=4"], "the-callers-target"),
            ("list", ["test", "--workspace", "--locked", "--", "--list"], "the-callers-target"),
            ("ignored", ["test", "--workspace", "--locked", "--", "--list", "--ignored"], "the-callers-target"),
        ])

    def test_the_judge_is_asked_for_the_architecture_that_uname_prints(self):
        """The script passes the judge `--arch` with what `uname -m` prints. The committed inventory declares no
        module unbuilt, so the judge asks the same of it with the flag and without. This case therefore runs a copy
        of the script beside a copy of the judge and of the files the judge loads, with an inventory that declares
        `bind::uptime_tests` unbuilt for aarch64 in the library. The stand-in workspace lacks the controls of that
        module, as an aarch64 build under that declaration does. Where the stand-in `uname` prints `aarch64` the
        judge credits the run. Where it prints `x86_64` the judge refuses the same run for the controls it lacks,
        so the architecture the judge is asked for is the one `uname` prints and no fixed one."""
        module = "bind::uptime_tests"
        tree = self.dir / "tree"
        for name in ("scripts/suite-with-selection.py", "scripts/select-tests.py", "scripts/test-registry.json",
                     "verification/obligations.json"):
            (tree / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ROOT / name, tree / name)
        declared = json.loads((ROOT / "scripts/test-inventory.json").read_text())
        self.assertNotIn("unbuilt", declared["ordinary"]["kestrike"]["required"][LIBRARY])
        declared["ordinary"]["kestrike"]["required"][LIBRARY]["unbuilt"] = {ARCH: [module]}
        (tree / "scripts/test-inventory.json").write_text(json.dumps(declared))
        loaded = select_tests.load_inventory(str(tree / "scripts/test-inventory.json"))
        gated = [name for name in loaded["ordinary"]["kestrike"]["required"][LIBRARY]["tests"]
                 if name.startswith(module + "::")]
        targets = workspace(loaded)
        self.assertTrue(gated and not set(gated) & set(targets[LIBRARY][0]), gated)
        self.assertEqual(set(targets[LIBRARY][0]) | set(gated), set(workspace()[LIBRARY][0]))
        planned = plan(targets)
        code, out, err, _ = self.ended(self.start(planned, script=tree / "scripts/suite-with-selection.py"))
        self.assertEqual(code, 0, err)
        report = self.report(planned, out)
        self.assertTrue(report["credited"])
        controls = report["targets"][LIBRARY]["witnesses"]["controls"]
        self.assertTrue(set(controls) and not set(gated) & set(controls))
        self.assertTrue(err.endswith(CLOSING.format(0, 0, 0, 0, 0)), err[-300:])
        self.calls.unlink()
        (self.dir / "bin/uname").write_text("#!/bin/sh\necho x86_64\n")
        code, out, err, _ = self.ended(self.start(planned, script=tree / "scripts/suite-with-selection.py"))
        self.assertEqual(code, 1, err)
        self.assertEqual(self.report(planned, out)["reason"], f"{LIBRARY} omits required controls {sorted(gated)}")
        self.assertTrue(err.endswith(CLOSING.format(1, 0, 0, 0, 1)), err[-300:])

    def test_a_child_s_line_on_standard_error_inside_a_passing_outcome_line_leaves_the_run_credited(self):
        """libtest writes a passing case's outcome line in three writes: `test NAME ... `, `ok` and the line break.
        A child of another case that writes on the standard error it inherits writes into the same file, so its
        writes can stand between those three. Here the stand-in suite and its child write the seven pieces of the
        line a landing gate's log holds, each once the one ahead of it has returned: the stand-in flushes each of
        its own, and waits for its child's answer to each of the child's. The file therefore holds the mixed line
        on every run, whatever the scheduler does. The suite passed and ran every test, so the script ends 0 and
        the judge credits the run, for a required control of the library and for a case no witness names. The
        report names the case whose word the judge took from its summary's count."""
        last = list(workspace())[-1]
        for target, name in ((LIBRARY, self.control()), (last, workspace()[last][0][0])):
            with self.subTest(target=target):
                self.calls.unlink(missing_ok=True)
                planned = written_into(plan(), name, [
                    ["child", "campaign dispose"], ["out", f"test {name} ... "], ["child", ": "], ["out", "ok"],
                    ["child", "the record is no JSON of the record domain"], ["child", "\n"], ["out", "\n"]])
                mixed = f"campaign disposetest {name} ... : okthe record is no JSON of the record domain\n\n"
                self.assertIn(mixed, printed(planned["suite"]))
                code, out, err, _ = self.judged(planned)
                self.assertEqual(code, 0, err)
                report = self.report(planned, out)
                self.assertTrue(report["credited"], report["reason"])
                self.assertEqual(report["targets"][target]["executed"], len(workspace()[target][0]))
                self.assertEqual(report["targets"][target]["mixed"], [name])
                self.assertTrue(err.endswith(CLOSING.format(0, 0, 0, 0, 0)), err[-300:])

    def test_a_child_s_line_in_the_place_of_a_case_s_name_ends_with_the_judge_s_refusal(self):
        """The judge counts a mixed line for the case libtest's own write names on it. Here the suite's file holds
        the child's pieces and the word, and no write that names the case: the summary counts a test more than the
        run names, so the suite ends 0, the judge refuses the run as an execution mismatch and the script ends 4."""
        name = self.control()
        planned = written_into(plan(), name, [
            ["child", "campaign dispose"], ["child", ": "], ["out", "ok"],
            ["child", "the record is no JSON of the record domain"], ["child", "\n"], ["out", "\n"]])
        self.assertIn("campaign dispose: okthe record is no JSON of the record domain\n\n", printed(planned["suite"]))
        code, out, err, _ = self.judged(planned)
        self.assertEqual(code, 4, err)
        ran = len(workspace()[LIBRARY][0])
        reason = f"{LIBRARY} reports {ran - 1} executed outcomes for a summary of {ran}"
        self.assertEqual((self.report(planned, out)["credited"], self.report(planned, out)["reason"]), (False, reason))
        self.assertIn(f"select-tests: {reason}\n", err)
        self.assertTrue(err.endswith(CLOSING.format(4, 0, 0, 0, 4)), err[-300:])

    def test_one_skipped_required_test_ends_with_the_judge_s_status_and_line(self):
        """A required control that the build ignores is in both listings and the run reports it ignored, so the suite
        ends 0 and only the judge refuses: the script ends with the judge's status, 1 for an inventory mismatch, its
        report says so behind the suite's text, and standard error holds the judge's line and the closing line."""
        targets, skipped = workspace(), self.control()
        runnable, ignored = targets[LIBRARY]
        targets[LIBRARY] = ([name for name in runnable if name != skipped], ignored + [skipped])
        planned = plan(targets)
        code, out, err, _ = self.judged(planned)
        self.assertEqual(code, 1, err)
        report = self.report(planned, out)
        reason = f"ignored tests without a registry row ['{LIBRARY}: {skipped}']"
        self.assertEqual((report["credited"], report["reason"]), (False, reason))
        self.assertIn(f"select-tests: {reason}\n", err)
        self.assertTrue(err.endswith(CLOSING.format(1, 0, 0, 0, 1)), err[-300:])

    def test_one_failing_test_ends_with_the_suite_s_status(self):
        """Where a test fails, Cargo ends 101 and the judge, told that status, refuses the run as an execution
        mismatch, its status 4. The script ends with the suite's status, and the judge's line names the target."""
        planned = plan(failed=[self.control()], status=101)
        code, out, err, _ = self.judged(planned)
        self.assertEqual(code, 101, err)
        self.assertEqual(self.report(planned, out)["reason"], f"{LIBRARY} failed 1 tests")
        self.assertIn(f"select-tests: {LIBRARY} failed 1 tests\n", err)
        self.assertTrue(err.endswith(CLOSING.format(101, 101, 0, 0, 4)), err[-300:])

    def test_the_judge_is_told_the_suite_s_status(self):
        """A suite whose every line passes and whose status is 101 is refused by the judge for that status alone."""
        planned = plan(status=101)
        code, out, err, _ = self.judged(planned)
        self.assertEqual(code, 101, err)
        self.assertEqual(self.report(planned, out)["reason"], "the run exited 101")
        self.assertTrue(err.endswith(CLOSING.format(101, 101, 0, 0, 4)), err[-300:])

    def test_a_suite_that_a_signal_ended_ends_the_script_with_128_and_the_signal(self):
        """A suite that SIGKILL ended has the status a shell gives it, 137, for the judge and for the script."""
        planned = plan()
        planned["suite"]["signal"] = int(signal.SIGKILL)
        code, out, err, _ = self.judged(planned)
        self.assertEqual(code, 137, err)
        self.assertEqual(self.report(planned, out)["reason"], "the run exited 137")
        self.assertTrue(err.endswith(CLOSING.format(137, 137, 0, 0, 4)), err[-300:])

    def test_a_listing_the_judge_cannot_read_ends_with_the_judge_s_status(self):
        """A listing cut short ahead of its last footer is a tool failure to the judge, its status 2, and the script
        ends with it though the suite passed."""
        planned = plan()
        target = list(workspace())[-1]
        cut = planned["list"]["chunks"][-1]
        cut[1] = cut[1].rsplit("\n", 3)[0]
        self.assertNotIn("benchmarks", cut[1])
        code, out, err, _ = self.judged(planned)
        self.assertEqual(code, 2, err)
        reason = f"--list lacks the test count footer for {target}"
        self.assertEqual((self.report(planned, out)["verdict"], self.report(planned, out)["reason"]), ("tool failure", reason))
        self.assertIn(f"select-tests: {reason}\n", err)
        self.assertTrue(err.endswith(CLOSING.format(2, 0, 0, 0, 2)), err[-300:])

    def test_a_listing_that_ends_nonzero_ends_the_script_with_its_status_behind_its_text(self):
        """A listing command that fails is no listing, whatever it printed: where each listing is whole, so that the
        judge credits the run, and one of the two commands ends nonzero, the script ends with that status and
        standard error holds what the command printed."""
        for step, status, statuses in (("list", 7, (7, 0)), ("ignored", 9, (0, 9))):
            with self.subTest(step=step):
                self.calls.unlink(missing_ok=True)
                planned = plan()
                planned[step]["exit"] = status
                planned[step]["chunks"].append(["err", f"error: the stand-in {step} failed\n"])
                code, out, err, _ = self.judged(planned)
                self.assertEqual(code, status, err)
                self.assertTrue(self.report(planned, out)["credited"])
                self.assertTrue(err.startswith(printed(planned[step])), err[:300])
                self.assertTrue(err.endswith(CLOSING.format(status, 0, *statuses, 0)), err[-300:])

    def test_a_test_filter_ahead_of_the_separator_ends_with_the_judge_s_refusal(self):
        """A test filter that the caller gives ahead of `--` goes to the suite and to both listings, so the listings
        lack the tests it leaves out as the run does. The judge refuses the run all the same: the summary of each
        target counts the tests the filter left out, and the ordinary judgment takes no count but 0. Here the
        filter leaves out one test of the last target, which no listing names and whose summary counts it."""
        planned = plan()
        target = list(workspace())[-1]
        summary = planned["suite"]["chunks"][-1]
        self.assertEqual(summary[1].count("; 0 filtered out;"), 1)
        summary[1] = summary[1].replace("; 0 filtered out;", "; 1 filtered out;")
        code, out, err, calls = self.judged(planned, "a_filter")
        self.assertEqual(code, 4, err)
        reason = f"{target} filtered out 1 tests"
        self.assertEqual((self.report(planned, out)["credited"], self.report(planned, out)["reason"]), (False, reason))
        self.assertIn(f"select-tests: {reason}\n", err)
        self.assertTrue(err.endswith(CLOSING.format(4, 0, 0, 0, 4)), err[-300:])
        self.assertEqual([call["argv"] for call in calls], [
            ["test", "--workspace", "--no-fail-fast", "a_filter"],
            ["test", "--workspace", "a_filter", "--", "--list"],
            ["test", "--workspace", "a_filter", "--", "--list", "--ignored"],
        ])

    def test_the_suite_s_text_is_printed_while_the_suite_runs(self):
        """The caller reads what the suite has printed while the suite still runs: the stand-in suite prints its
        first target's header and waits for a file this case makes once it has read that header from the script.
        A script that printed nothing until the suite ended would leave the stand-in suite to end 97 unreleased."""
        planned = plan()
        planned["suite"]["release"] = str(self.dir / "released")
        started = self.start(planned)
        self.assertEqual(self.first_line(started), planned["suite"]["chunks"][0][1])
        (self.dir / "released").write_text("")
        code, out, err, _ = self.ended(started)
        self.assertEqual(code, 0, err)
        self.assertEqual(self.report(planned, planned["suite"]["chunks"][0][1] + out)["credited"], True)

    def test_a_stop_signal_reaches_the_running_suite_once_and_leaves_no_file(self):
        """On SIGTERM, SIGINT or SIGHUP the script sends the signal once to the Cargo it runs, waits for it, starts
        no listing, removes its files and ends 128 plus the signal. The stand-in suite records each signal it gets
        and ends 0 half a second after one, where it would run ten minutes: it got one, and the process that was it
        is gone when the script ends, so the script waited for it."""
        for signum in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
            with self.subTest(signal=signum.name):
                self.calls.unlink(missing_ok=True)
                planned = plan()
                planned["suite"].update(sleep=LONG, trap=True)
                started = self.start(planned)
                self.assertEqual(self.first_line(started), planned["suite"]["chunks"][0][1])
                suite_pid = self.suite()["pid"]
                started.send_signal(signum)
                self.ends(started, signum.name)
                with self.assertRaises(ProcessLookupError):
                    os.kill(suite_pid, 0)
                code, out, err, calls = self.ended(started)
                self.assertEqual((code, out), (128 + signum, ""), err)
                self.assertEqual(err, f"suite-with-selection: stopped by signal {int(signum)}\n")
                self.assertEqual([(call["step"], call.get("number")) for call in calls], [("suite", None), ("signal", signum)])

    def test_a_stop_signal_reaches_the_suite_while_nobody_reads_what_the_script_prints(self):
        """A caller that has stopped reading leaves the script with a full pipe on standard output, and a stop signal
        then still reaches the suite once and ends the script 128 plus the signal, with no file left. This case
        reads nothing and sends a stop signal once the pipe holds all it can and the script has more of the
        suite's text to write. Each form sends a signal of its own, and the stand-in suite records the one it got:
        the script sends on the signal that came. In the first two forms the stand-in suite prints four times the
        pipe's size at once. In the third it prints the pipe's size, then one line more once the pipe is full, and
        the case sends the signal when the script's position on the suite's file stands behind that line: the
        script has read the line and has a write to start that could move nothing. Where standard error is a pipe
        of its own the script's line stands there; where both streams are the one full pipe the script ends
        without it."""
        for form, stderr, flood, signum in (("two pipes", subprocess.PIPE, True, signal.SIGTERM),
                                            ("one pipe", subprocess.STDOUT, True, signal.SIGINT),
                                            ("a pipe filled to its size", subprocess.PIPE, False, signal.SIGHUP)):
            with self.subTest(form=form):
                self.calls.unlink(missing_ok=True)
                (self.dir / "released").unlink(missing_ok=True)
                ends = os.pipe()
                size = fcntl.fcntl(ends[0], PIPE_SIZE)
                os.close(ends[0])
                os.close(ends[1])
                first = ("the suite prints a line that nobody reads\n" * size)[:(4 if flood else 1) * size]
                more = "one line more\n"
                planned = plan()
                planned["suite"].update(sleep=LONG, trap=True)
                planned["suite"]["chunks"][:0] = [["out", first]] if flood else [["out", first], ["out", more]]
                if not flood:
                    planned["suite"].update(release=str(self.dir / "released"), sleep_behind=1)
                started = self.start(planned, stderr=stderr)
                self.assertEqual(fcntl.fcntl(started.stdout, PIPE_SIZE), size)
                held = array.array("i", [0])
                self.until(lambda: fcntl.ioctl(started.stdout, termios.FIONREAD, held) == 0 and held[0] == size,
                           "the pipe did not fill")
                call = self.suite()
                suite_pid, file = call["pid"], call["streams"][0]
                if not flood:
                    (self.dir / "released").write_text("")
                    self.until(lambda: self.position(started.pid, file) == size + len(more),
                               "the script did not read the released line")
                started.send_signal(signum)
                self.ends(started, f"{signum.name} under a full pipe")
                with self.assertRaises(ProcessLookupError):
                    os.kill(suite_pid, 0)
                code, out, err, calls = self.ended(started)
                self.assertEqual(code, 128 + signum, err)
                self.assertEqual((len(out), out), (size, first[:size]))
                line = f"suite-with-selection: stopped by signal {int(signum)}\n"
                self.assertEqual(err, None if stderr == subprocess.STDOUT else line)
                self.assertEqual([(call["step"], call.get("number")) for call in calls],
                                 [("suite", None), ("signal", signum)])

    def test_a_caller_that_closes_standard_output_does_not_leave_the_suite_running(self):
        """A write to a stream that the caller has closed fails, and the script then ends the suite it runs before
        it ends itself: it sends SIGTERM once, waits, removes its files and ends 1 behind the error's report. This
        case reads the suite's first line, closes its end of standard output and lets the stand-in suite print its
        next chunk, which the script cannot write. The stand-in suite would run ten minutes more; the process that
        was it is gone when the script ends."""
        planned = plan()
        planned["suite"].update(release=str(self.dir / "released"), sleep=LONG, sleep_behind=1, trap=True)
        started = self.start(planned)
        self.assertEqual(self.first_line(started), planned["suite"]["chunks"][0][1])
        suite_pid = self.suite()["pid"]
        started.stdout.close()
        (self.dir / "released").write_text("")
        self.ends(started, "a closed standard output")
        with self.assertRaises(ProcessLookupError):
            os.kill(suite_pid, 0)
        code, _, err, calls = self.ended(started)
        self.assertEqual(code, 1, err)
        self.assertIn("BrokenPipeError", err)
        self.assertEqual([(call["step"], call.get("number")) for call in calls],
                         [("suite", None), ("signal", signal.SIGTERM)])

    def test_a_stand_in_suite_ends_itself_once_the_script_is_gone(self):
        """A stand-in suite that waits for a stop signal ends itself once the script that started it is gone, so no
        case ends a process by a number it read from a file: a case sends such a number signal 0 alone. Here the
        case kills the script, its own child, while the stand-in suite would run ten minutes, and the process that
        was the suite ends within the limit of a wait."""
        planned = plan()
        planned["suite"].update(sleep=LONG, trap=True)
        started = self.start(planned)
        self.assertEqual(self.first_line(started), planned["suite"]["chunks"][0][1])
        suite_pid = self.suite()["pid"]
        self.assertFalse(self.gone(suite_pid))
        started.kill()
        started.communicate()
        self.until(lambda: self.gone(suite_pid), "the stand-in suite did not end behind the script")
        self.assertEqual([call["step"] for call in map(json.loads, self.calls.read_text().splitlines())], ["suite"])

    def test_the_script_holds_a_piece_of_the_suite_s_text_and_not_all_that_is_unread(self):
        """The script reads the suite's file a piece at a time, so its memory does not follow what the suite prints.
        The stand-in suite prints its first line and, once this case has read that line from the script, a burst of
        16 MiB. The case reads nothing until the suite's file holds the burst, then all of it. The script's peak
        resident memory, `VmHWM` of `/proc/PID/status`, has then grown by less than a quarter of the burst. A
        script that read the unread rest of the file whole would have held half the burst or more at once: what
        it had read when the pipe filled, or the rest."""
        block, times = ("the suite prints a burst\n" * 4096)[:1 << 16], 1 << 8
        burst = len(block) * times
        planned = plan()
        first = planned["suite"]["chunks"][0][1]
        planned["suite"]["chunks"].insert(1, ["out", block, times])
        planned["suite"].update(release=str(self.dir / "released"), sleep=LONG, sleep_behind=1, trap=True)
        started = self.start(planned)
        self.assertEqual(self.first_line(started), first)
        file = self.suite()["streams"][0]
        before = self.peak(started.pid)
        (self.dir / "released").write_text("")
        self.until(lambda: os.stat(file).st_size == len(first) + burst, "the suite's file does not hold the burst")
        left = burst
        while left:
            self.until(lambda: select.select([started.stdout], [], [], 0)[0], "the script wrote no more of the burst")
            left -= len(os.read(started.stdout.fileno(), min(left, 1 << 20)))
        grown = self.peak(started.pid) - before
        self.assertLess(grown, burst // 4, f"the script's peak resident memory grew by {grown} bytes")
        started.send_signal(signal.SIGTERM)
        self.ends(started, "SIGTERM")
        code, out, err, _ = self.ended(started)
        self.assertEqual((code, out), (128 + signal.SIGTERM, ""), err)


if __name__ == "__main__":
    unittest.main()
